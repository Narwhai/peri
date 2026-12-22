//! Personal album metadata. SQLite is the source of truth; views and the editor read a
//! snapshot in memory. A rescan merely joins it to the new albums by Peri's own AlbumId.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter};
use serde::{Deserialize, Serialize};

use crate::album::AlbumId;
use crate::query::property::{Kind, Property, Value, list, number, one_line, text};

mod bulk;
mod conversion;
mod schema;
#[cfg(test)]
mod storage_tests;

pub use bulk::{Applied, BulkEdit, BulkTarget, RowChange};
pub use conversion::Target;

/// Persist the same trimmed Unicode lowercase key for migration, assignments and lookup.
pub fn comparison_key(value: &str) -> String {
    value.trim().to_lowercase()
}

/// The immutable part of a definition. Saved views refer to this, not the editable name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Field {
    pub id: i64,
    #[serde(alias = "multiple", deserialize_with = "read_kind")]
    pub kind: Kind,
}

// Saved filters, columns and widths in the first version used a boolean.
fn read_kind<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Kind, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Typed(Kind),
        Multiple(bool),
    }
    Ok(match Saved::deserialize(d)? {
        Saved::Typed(k) => k,
        Saved::Multiple(true) => Kind::List,
        Saved::Multiple(false) => Kind::Text,
    })
}

/// Stable database codes, also used by the picker. Duration is file metadata only.
pub const TYPES: [(&str, &str, Kind); 7] = [
    ("text", "Text", Kind::Text),
    ("list", "List", Kind::List),
    ("number", "Number", Kind::Number),
    ("date", "Date", Kind::Date),
    ("time", "Time", Kind::Time),
    ("datetime", "Date & time", Kind::DateTime),
    ("notes", "Notes", Kind::Notes),
];

impl Field {
    pub fn type_label(self) -> &'static str {
        TYPES.iter().find(|t| t.2 == self.kind).map_or("Unknown", |t| t.1)
    }

    pub fn vocabulary(self) -> bool {
        matches!(self.kind, Kind::Text | Kind::List)
    }

    pub fn normalize(self, input: &str) -> Result<String, Error> {
        if self.kind == Kind::Notes {
            return clean_note(input);
        }
        let v = clean(input, 120)?;
        if self.kind == Kind::List && v.contains('/') {
            return Err("List items cannot contain “/”.".into());
        }
        match self.kind {
            Kind::Text | Kind::List => Ok(v.to_owned()),
            kind => {
                let n = kind.parse_number(v).ok_or_else(|| format!("Enter a valid {} ({}).", self.type_label(), kind.placeholder()))?;
                Ok(Property::Custom(self).display(&Value::Number(if n == 0.0 { 0.0 } else { n })))
            }
        }
    }
}

pub enum Change<'a> {
    AddRow,
    /// Only during the initial edit of a newly created row, before it can be used by a view.
    InitialType(Kind),
    RemoveRow,
    Set(&'a str),
    Remove(&'a str),
}

#[derive(Debug)]
pub struct Definition {
    pub field: Field,
    pub name: String,
}

/// Shared read-only with the album's songs. There are no per-song assignments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values(Vec<(Field, Vec<String>)>);

impl Values {
    pub fn fields(&self) -> impl Iterator<Item = Field> + '_ {
        self.0.iter().map(|(field, _)| *field)
    }

    pub fn get(&self, field: Field) -> &[String] {
        self.0.iter().find(|r| r.0 == field).map_or(&[], |r| r.1.as_slice())
    }

    pub fn value(&self, field: Field) -> Value {
        let items = self.get(field);
        match field.kind {
            Kind::List => list(items),
            Kind::Text | Kind::Notes => text(items.first().map(String::as_str)),
            kind => number(items.first().and_then(|s| kind.parse_number(s))),
        }
    }
}

#[derive(Default)]
pub struct Properties {
    db: Option<Connection>,
    pub definitions: Vec<Definition>,
    albums: HashMap<AlbumId, Arc<Values>>,
    vocabulary: HashMap<Field, Vocabulary>,
}

#[derive(Default)]
struct Vocabulary {
    by_key: BTreeMap<String, i64>,
    // Also resolve retired IDs from saved filters. Only live values appear in by_key.
    labels: HashMap<i64, String>,
}

#[derive(Debug)]
pub struct ValueUsage {
    pub label: String,
    pub albums: Vec<AlbumId>,
}

type Error = Box<dyn std::error::Error>;

impl Properties {
    pub fn open(dir: Option<PathBuf>) -> (Self, Option<String>) {
        match Self::load(dir.as_deref()) {
            Ok(result) => result,
            Err(e) => (Self::default(), Some(format!("Album properties unavailable: {e}"))),
        }
    }

    fn read(db: &Connection) -> Result<Self, Error> {
        let mut definitions = Vec::new();
        let mut fields = HashMap::new();
        {
            let mut stmt = db.prepare("SELECT id, kind, name FROM properties ORDER BY id")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let field = Field { id: row.get(0)?, kind: read_type(row.get(1)?)? };
                fields.insert(field.id, field);
                definitions.push(Definition { field, name: row.get(2)? });
            }
        }
        let mut vocabulary = HashMap::<Field, Vocabulary>::new();
        {
            let mut stmt = db.prepare(
                "SELECT property, id, label, label_key FROM property_values
                 UNION ALL
                 SELECT r.property, r.old_id, v.label, NULL FROM value_redirects r
                 JOIN property_values v ON v.property=r.property AND v.id=r.target_id",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let field = *fields.get(&row.get::<_, i64>(0)?).ok_or("Missing property definition")?;
                if !field.vocabulary() {
                    return Err("Unexpected vocabulary on a scalar property".into());
                }
                let vocab = vocabulary.entry(field).or_default();
                let id = row.get(1)?;
                if let Some(key) = row.get(3)? {
                    vocab.by_key.insert(key, id);
                }
                vocab.labels.insert(id, row.get(2)?);
            }
        }
        let albums = read_albums(db, None)?;
        Ok(Self { db: None, definitions, vocabulary, albums })
    }

    pub fn available(&self) -> bool {
        self.db.is_some()
    }

    pub fn label(&self, property: Property) -> &str {
        match property {
            Property::Custom(field) => self.definitions.iter().find(|d| d.field == field).map_or("Missing property", |d| &d.name),
            _ => property.label(),
        }
    }

    pub fn values(&self, album: &AlbumId) -> Arc<Values> {
        self.albums.get(album).cloned().unwrap_or_default()
    }

    pub fn value_id(&self, field: Field, label: &str) -> Option<i64> {
        self.vocabulary.get(&field)?.by_key.get(&comparison_key(label)).copied()
    }

    pub fn value_label(&self, field: Field, id: i64) -> Option<&str> {
        self.vocabulary.get(&field)?.labels.get(&id).map(String::as_str)
    }

    pub fn choices(&self, field: Field) -> BTreeMap<String, String> {
        if field.vocabulary() {
            let Some(vocab) = self.vocabulary.get(&field) else { return BTreeMap::new() };
            vocab.by_key.iter().map(|(key, id)| (key.clone(), vocab.labels[id].clone())).collect()
        } else if field.kind == Kind::Notes {
            // What one album's note says is no use on another.
            BTreeMap::new()
        } else {
            self.albums.values().flat_map(|a| a.get(field)).map(|s| (comparison_key(s), s.clone())).collect()
        }
    }

    /// A field can be assigned even if all its values have been cleared.
    pub fn assigned_albums(&self, field: Field) -> impl Iterator<Item = &AlbumId> {
        self.albums.iter().filter_map(move |(id, values)| values.fields().any(|f| f == field).then_some(id))
    }

    pub fn overlap(&self, field: Field, from: &str, to: &str) -> usize {
        self.albums.values().filter(|album| {
            let items = album.get(field);
            items.iter().any(|s| s == from) && items.iter().any(|s| s == to)
        }).count()
    }

    /// Include albums missing from the current scan, and values with no assignments.
    pub fn usage(&self, field: Field) -> Vec<ValueUsage> {
        let mut usage = HashMap::<&str, Vec<AlbumId>>::new();
        if let Some(vocab) = self.vocabulary.get(&field) {
            for id in vocab.by_key.values() {
                usage.entry(&vocab.labels[id]).or_default();
            }
        }
        for (album, values) in &self.albums {
            for value in values.get(field) {
                usage.entry(value).or_default().push(album.clone());
            }
        }
        usage.into_iter().map(|(label, albums)| ValueUsage { label: label.to_owned(), albums }).collect()
    }

    fn db(&mut self) -> Result<&mut Connection, Error> {
        self.db.as_mut().ok_or_else(|| "Album properties unavailable".into())
    }

    /// Check the type under the write lock, including edits from another window.
    fn transaction(&mut self, field: Option<Field>) -> Result<Transaction<'_>, Error> {
        if let Some(field) = field
            && !self.definitions.iter().any(|d| d.field == field)
        {
            return Err("Unknown property".into());
        }
        let tx = self.db()?.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(field) = field {
            let exists: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM properties WHERE id=? AND kind=?)",
                params![field.id, type_code(field.kind)?],
                |row| row.get(0),
            )?;
            if !exists {
                return Err("Unknown property".into());
            }
        }
        Ok(tx)
    }

    /// Library-wide edits require a full replacement snapshot. Read it before commit
    /// so a failure rolls back the edit without changing visible values.
    fn update<T>(&mut self, field: Option<Field>, write: impl FnOnce(&Connection) -> Result<T, Error>) -> Result<T, Error> {
        let tx = self.transaction(field)?;
        let result = write(&tx)?;
        let mut next = Self::read(&tx)?;
        tx.commit()?;
        next.db = self.db.take();
        *self = next;
        Ok(result)
    }

    fn checked_name<'a>(&self, existing: Option<Field>, name: &'a str) -> Result<&'a str, Error> {
        let name = clean(name, 40)?;
        if name.contains('/') {
            return Err("Property names cannot contain “/”.".into());
        }
        let key = comparison_key(name);
        if Property::ALL.into_iter().chain([Property::Tracks]).any(|p| comparison_key(p.label()) == key)
            || self.definitions.iter().any(|d| Some(d.field) != existing && comparison_key(&d.name) == key)
        {
            return Err("That property name is already taken.".into());
        }
        Ok(name)
    }

    /// Create or rename a definition. [`Self::change_kind`] changes its type.
    pub fn define(&mut self, existing: Option<Field>, name: &str, kind: Kind) -> Result<Field, Error> {
        let Some(field) = existing else { return self.create(name, kind, None) };
        let name = self.checked_name(existing, name)?;
        self.update(Some(field), |db| {
            db.execute("UPDATE properties SET name=?, name_key=? WHERE id=?", params![name, comparison_key(name), field.id])?;
            Ok(field)
        })
    }

    /// A new name and its first empty album row are one edit, even if the user closes before entering a value.
    pub fn create(&mut self, name: &str, kind: Kind, album: Option<&AlbumId>) -> Result<Field, Error> {
        let name = self.checked_name(None, name)?;
        self.update(None, |db| {
            db.execute(
                "INSERT INTO properties(name, name_key, kind) VALUES (?,?,?)",
                params![name, comparison_key(name), type_code(kind)?],
            )?;
            let field = Field { id: db.last_insert_rowid(), kind };
            if let Some(album) = album {
                db.execute("INSERT INTO album_fields(album,property) VALUES (?,?)", params![serde_json::to_string(album)?, field.id])?;
            }
            Ok(field)
        })
    }

    /// Never remove assignments, even for albums not in the current scan.
    pub fn delete_unused(&mut self, field: Field) -> Result<(), Error> {
        self.update(Some(field), |db| {
            let deleted =
                db.execute("DELETE FROM properties WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM album_fields WHERE property=?1)", [field.id])?;
            if deleted == 0 {
                return Err("Only unused properties can be deleted. Remove its row from all albums first.".into());
            }
            Ok(())
        })
    }

    pub fn add_value(&mut self, field: Field, name: &str) -> Result<(), Error> {
        if !field.vocabulary() {
            return Err("Only Text and List properties have a vocabulary.".into());
        }
        let label = field.normalize(name)?;
        self.update(Some(field), |db| {
            if lookup(db, field.id, &label)?.is_some() {
                return Err("That value already exists.".into());
            }
            insert_value(db, field.id, &label)?;
            Ok(())
        })
    }

    /// Edit all uses without removing the property row, including on unscanned albums.
    pub fn edit_value(&mut self, field: Field, old: &str, new: Option<&str>, merge: bool) -> Result<(), Error> {
        let new = new.map(|s| field.normalize(s)).transpose()?;
        self.update(Some(field), |db| {
            if !field.vocabulary() {
                if db.execute("UPDATE album_fields SET scalar=? WHERE property=? AND scalar=?", params![new, field.id, old])? == 0 {
                    return Err("That value no longer exists.".into());
                }
                return Ok(());
            }
            let (source, _) = lookup(db, field.id, old)?.ok_or("That value no longer exists.")?;
            if let Some(label) = new {
                let target = lookup(db, field.id, &label)?.map(|v| v.0);
                if merge {
                    let target = target.filter(|&id| id != source).ok_or("Choose another existing value to merge into.")?;
                    // Overlaps stay on the source until its cascading delete. Redirects
                    // always point directly to a live value, even across repeated merges.
                    db.execute(
                        "UPDATE OR IGNORE album_values SET value_id=? WHERE value_id=? AND property=?",
                        params![target, source, field.id],
                    )?;
                    db.execute(
                        "UPDATE value_redirects SET target_id=? WHERE target_id=? AND property=?",
                        params![target, source, field.id],
                    )?;
                    db.execute("INSERT INTO value_redirects(old_id,property,target_id) VALUES (?,?,?)", params![source, field.id, target])?;
                } else {
                    if target.is_some_and(|id| id != source) {
                        return Err("That value already exists. Merge the values instead.".into());
                    }
                    db.execute("UPDATE property_values SET label=?, label_key=? WHERE id=?", params![label, comparison_key(&label), source])?;
                    return Ok(());
                }
            }
            db.execute("DELETE FROM property_values WHERE id=?", [source])?;
            Ok(())
        })
    }

    /// One durable edit. A failed insert never loses the old single value or changes the UI.
    pub fn change(&mut self, album: &AlbumId, field: Field, change: Change<'_>) -> Result<Arc<Values>, Error> {
        let id = serde_json::to_string(album)?;
        let db = self.transaction(Some(field))?;
        let mut assigned = None;
        let pair = params![id, field.id];
        if matches!(change, Change::AddRow | Change::Set(_)) {
            db.execute("INSERT INTO album_fields(album,property) VALUES (?,?) ON CONFLICT DO NOTHING", pair)?;
        }
        match change {
            Change::AddRow => (),
            Change::InitialType(kind) => {
                let changed = db.execute(
                    "UPDATE properties SET kind=?3 WHERE id=?2
                     AND EXISTS (SELECT 1 FROM album_fields WHERE property=?2 AND album=?1 AND scalar IS NULL)
                     AND NOT EXISTS (SELECT 1 FROM album_fields WHERE property=?2 AND album<>?1)
                     AND NOT EXISTS (SELECT 1 FROM property_values WHERE property=?2)",
                    params![id, field.id, type_code(kind)?],
                )?;
                if changed == 0 {
                    return Err("This property is already in use.".into());
                }
            }
            Change::RemoveRow => {
                db.execute("DELETE FROM album_fields WHERE album=? AND property=?", pair)?;
            }
            Change::Remove(value) => {
                if field.vocabulary() {
                    let value_id = lookup(&db, field.id, value)?.map(|v| v.0);
                    db.execute("DELETE FROM album_values WHERE album=? AND property=? AND value_id=?", params![id, field.id, value_id])?;
                } else {
                    db.execute(
                        "UPDATE album_fields SET scalar=NULL WHERE album=? AND property=? AND scalar=?",
                        params![id, field.id, value],
                    )?;
                }
            }
            Change::Set(value) => {
                let value = field.normalize(value)?;
                if field.vocabulary() {
                    if field.kind == Kind::Text {
                        db.execute("DELETE FROM album_values WHERE album=? AND property=?", pair)?;
                    }
                    let (value_id, label) = ensure_value(&db, field.id, value)?;
                    assigned = Some((value_id, label));
                    db.execute(
                        "INSERT INTO album_values(album,property,value_id) VALUES (?,?,?) ON CONFLICT DO NOTHING",
                        params![id, field.id, value_id],
                    )?;
                } else {
                    db.execute("UPDATE album_fields SET scalar=? WHERE album=? AND property=?", params![value, id, field.id])?;
                }
            }
        }
        // Ordinary assignment edits need only this album, even in large libraries.
        let values = read_albums(&db, Some(&id))?.remove(album).unwrap_or_default();
        db.commit()?;
        if let Some((id, label)) = assigned {
            let vocab = self.vocabulary.entry(field).or_default();
            vocab.by_key.insert(comparison_key(&label), id);
            vocab.labels.insert(id, label);
        }
        if let Change::InitialType(kind) = change {
            self.definitions.iter_mut().find(|d| d.field == field).expect("checked before edit").field.kind = kind;
        }
        if values.0.is_empty() {
            self.albums.remove(album);
        } else {
            self.albums.insert(album.clone(), values.clone());
        }
        Ok(values)
    }
}

fn read_albums(db: &Connection, album: Option<&str>) -> Result<HashMap<AlbumId, Arc<Values>>, Error> {
    let filter = if album.is_some() { "WHERE f.album=?" } else { "" };
    let mut stmt = db.prepare_cached(&format!(
        "SELECT f.album, f.property, p.kind, f.scalar, v.label FROM album_fields f
         LEFT JOIN properties p ON p.id=f.property
         LEFT JOIN album_values a USING (album,property)
         LEFT JOIN property_values v ON v.property=f.property AND v.id=a.value_id
         {filter} ORDER BY f.id, v.label_key"
    ))?;
    let mut rows = stmt.query(params_from_iter(album))?;
    let mut albums = HashMap::<AlbumId, Arc<Values>>::new();
    while let Some(row) = rows.next()? {
        let id = serde_json::from_str(&row.get::<_, String>(0)?)?;
        let field = Field { id: row.get(1)?, kind: read_type(row.get(2)?)? };
        let scalar: Option<String> = row.get(3)?;
        let label: Option<String> = row.get(4)?;
        if scalar.as_deref().is_some_and(|s| field.kind != Kind::Notes && field.kind.parse_number(s).is_none()) || label.is_some() && !field.vocabulary() {
            return Err("Invalid value type for album property".into());
        }
        let values = &mut Arc::make_mut(albums.entry(id).or_default()).0;
        if values.last().is_none_or(|r| r.0 != field) {
            values.push((field, vec![]));
        } else if field.kind != Kind::List {
            return Err("Multiple values on a single-value album property".into());
        }
        if let Some(v) = label.or(scalar) {
            values.last_mut().unwrap().1.push(v);
        }
    }
    Ok(albums)
}

fn read_type(code: String) -> Result<Kind, Error> {
    TYPES.iter().find(|t| t.0 == code).map(|t| t.2).ok_or_else(|| "Unknown album property type".into())
}

fn type_code(kind: Kind) -> Result<&'static str, Error> {
    TYPES.iter().find(|t| t.2 == kind).map(|t| t.0).ok_or_else(|| "Unsupported property type".into())
}

fn lookup(db: &Connection, property: i64, label: &str) -> rusqlite::Result<Option<(i64, String)>> {
    db.prepare_cached("SELECT id, label FROM property_values WHERE property=? AND label_key=?")?
        .query_row(params![property, comparison_key(label)], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()
}

fn insert_value(db: &Connection, property: i64, label: &str) -> rusqlite::Result<i64> {
    let mut insert = db.prepare_cached("INSERT INTO property_values(property,label,label_key) VALUES (?,?,?)")?;
    insert.execute(params![property, label, comparison_key(label)])?;
    Ok(db.last_insert_rowid())
}

fn ensure_value(db: &Connection, property: i64, label: String) -> rusqlite::Result<(i64, String)> {
    match lookup(db, property, &label)? {
        Some(value) => Ok(value),
        None => Ok((insert_value(db, property, &label)?, label)),
    }
}

/// The start of a value, short enough to name it in a message or a list.
pub fn excerpt(value: &str) -> String {
    let line = one_line(value);
    match line.char_indices().nth(60) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

/// Far past anything typed by hand, but not a pasted book: every note stays in memory.
const NOTE_LIMIT: usize = 20_000;

fn clean_note(input: &str) -> Result<String, Error> {
    let note = input.replace("\r\n", "\n").replace('\r', "\n");
    let note = note.trim();
    if note.is_empty() || note.chars().count() > NOTE_LIMIT {
        return Err(format!("Enter between 1 and {NOTE_LIMIT} characters.").into());
    }
    if note.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t')) {
        return Err("Notes can only hold text.".into());
    }
    Ok(note.to_owned())
}

fn clean(input: &str, limit: usize) -> Result<&str, Error> {
    let s = input.trim();
    if s.is_empty() || s.chars().count() > limit {
        return Err(format!("Enter between 1 and {limit} characters.").into());
    }
    if s.chars().any(char::is_control) {
        return Err("Use a single line.".into());
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, Output};
    use crate::query::filter::{Condition, Node, Operator};
    use crate::query::property::Mode;
    use crate::query::store::Store;
    use crate::query::view::{Direction, Sort};
    use std::path::Path;

    #[test]
    fn album_identity_and_saved_queries_survive_renames_moves_and_restart() {
        let dir = std::env::temp_dir().join(format!("peri-properties-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let open = || App::new(Output::Silent, Store::at(dir.join("prefs.json")));
        let mut s = open();
        crate::scene_library(&mut s);
        let id = s.albums()[1].id();
        s.open_properties(1);
        s.add_property(s.properties.definitions[0].field);
        s.change_property(" Top 10 ", false);
        let tags = s.properties.definitions[0].field;
        let field = s.properties.define(None, "Weather", Kind::Text).unwrap();
        s.edit_property(crate::app::property_editor::Edit::Values(field));
        s.change_property("Rain", false);
        let view = s.views.active_mut();
        view.set_mode(Mode::Albums);
        view.columns.push(Property::Custom(field));
        view.widths.insert(Property::Custom(field), 132.0);
        view.sorts.push(Sort { property: Property::Custom(tags), direction: Direction::Asc });
        view.filter.children.push(Node::Condition(Condition {
            property: Property::Custom(field),
            op: Operator::Is,
            value: "Rain".into(),
            value_id: None,
        }));
        s.views.page_columns.push(Property::Custom(tags));
        s.views.page_widths.insert(Property::Custom(tags), 215.0);
        s.views_changed();
        assert_eq!(s.shown_albums, [1]);
        s.properties.define(Some(field), "Forecast", Kind::Text).unwrap();
        drop(s);

        let mut next = open();
        assert!(next.error.is_none(), "{:?}", next.error);
        let mut tracks = crate::demo_tracks();
        for t in &mut tracks {
            t.path = Path::new("moved").join(t.path.file_name().unwrap());
            t.album = t.album.as_ref().map(|a| a.to_uppercase());
        }
        let mut other_year = tracks[0].clone();
        other_year.year = Some(2000);
        tracks.push(other_year);
        next.set_library(tracks, false);
        assert_eq!(next.properties.label(Property::Custom(field)), "Forecast");
        assert!(next.shown_columns().contains(&Property::Custom(field)));
        assert_eq!(next.shown_widths()[&Property::Custom(field)], 132.0);
        assert!(next.views.page_columns.contains(&Property::Custom(tags)));
        assert_eq!(next.views.page_widths[&Property::Custom(tags)], 215.0);
        assert_eq!(next.shown_albums.len(), 1);
        let album = &next.albums()[next.shown_albums[0]];
        assert_eq!(album.id(), id);
        assert_eq!(album.properties.get(tags), ["Top 10"]);
        assert_eq!(next.views.active().sorts[0].property, Property::Custom(tags));
        assert_eq!(std::fs::read_dir(dir.join("library-backups")).unwrap().count(), 1);
        drop(next);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn default_lists_can_both_be_deleted_and_stay_deleted_after_restart() {
        let dir = std::env::temp_dir().join(format!("peri-property-defaults-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut props, _) = Properties::load(Some(&dir)).unwrap();
        let defaults = props.definitions.iter().map(|d| (d.name.as_str(), d.field.kind));
        assert!(defaults.eq([("Tags", Kind::List), ("Mood", Kind::List)]));
        let [tags, mood] = [props.definitions[0].field, props.definitions[1].field];
        props.delete_unused(mood).unwrap();
        props.delete_unused(tags).unwrap();
        drop(props);
        let (reopened, _) = Properties::load(Some(&dir)).unwrap();
        assert!(reopened.definitions.is_empty());
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deletion_is_blocked_by_assigned_values_and_saved_views() {
        use crate::app::property_editor::Edit;
        use crate::app::property_manager::Action;
        let delete = |s: &mut App, field| {
            s.manage_property(field);
            s.manage(Action::DeleteField);
            s.submit_managed();
            s.property_manager.take().unwrap().error.unwrap_or_default()
        };
        let mut s = App::new(Output::Silent, Store::memory());
        crate::scene_library(&mut s);
        s.open_properties(1);
        let tags = s.properties.definitions[0].field;
        s.add_property(tags);
        s.change_property("A", false);
        assert!(!delete(&mut s, tags).is_empty());
        s.open_properties(1);
        s.edit_property(Edit::Values(tags));
        s.change_property("A", true);
        s.remove_property(tags);
        s.views.active_mut().filter.children.push(Node::Condition(Condition::new(Property::Custom(tags))));
        assert!(delete(&mut s, tags).contains("view"));
        s.views.active_mut().filter.children.clear();
        let p = Property::Custom(tags);
        s.views.active_mut().columns.push(p);
        delete(&mut s, tags);
        assert!(s.properties.definitions.iter().any(|d| d.field == tags));
        s.views.active_mut().columns.pop();
        s.views.page_columns.push(p);
        delete(&mut s, tags);
        assert!(s.properties.definitions.iter().any(|d| d.field == tags));
        s.views.page_columns.pop();
        s.views.page_widths.insert(p, 120.0);
        delete(&mut s, tags);
        assert!(!s.views.page_widths.contains_key(&p));
        assert!(!s.properties.definitions.iter().any(|d| d.field == tags));
        assert_ne!(s.properties.define(None, "Tags", Kind::List).unwrap(), tags);
    }

    #[test]
    fn checks_names_values_and_atomic_single_value_replacement() {
        let mut props = Properties::load(None).unwrap().0;
        for name in [" tags ", "YEAR", "Track count", "", "a/b"] {
            assert!(props.define(None, name, Kind::Text).is_err());
        }
        let album = crate::album::build(&crate::demo_tracks())[0].id();
        let season = props.define(None, "Season", Kind::Text).unwrap();
        props.change(&album, season, Change::Set("Winter")).unwrap();
        props
            .db()
            .unwrap()
            .execute_batch("CREATE TRIGGER fail BEFORE INSERT ON album_values BEGIN SELECT RAISE(ABORT,'test'); END;")
            .unwrap();
        for bad in [" ", "a/b", "Spring"] {
            assert!(props.change(&album, season, Change::Set(bad)).is_err());
        }
        assert_eq!(props.values(&album).get(season), ["Winter"]);
        let saved = Properties::read(props.db().unwrap()).unwrap();
        assert_eq!(saved.values(&album).get(season), ["Winter"]);
        assert_eq!(saved.choices(season).len(), 1);
    }

    #[test]
    fn inline_creation_is_atomic_and_cannot_retype_a_populated_or_shared_row() {
        let (mut props, _) = Properties::load(None).unwrap();
        let albums = crate::album::build(&crate::demo_tracks());
        let id = albums[0].id();
        props
            .db()
            .unwrap()
            .execute_batch("CREATE TRIGGER fail BEFORE INSERT ON album_fields BEGIN SELECT RAISE(ABORT,'test'); END;")
            .unwrap();
        assert!(props.create("Occasion", Kind::Text, Some(&id)).is_err());
        assert_eq!(props.definitions.len(), 2);
        assert_eq!(props.values(&id).fields().count(), 0);
        props.db().unwrap().execute_batch("DROP TRIGGER fail").unwrap();
        let field = props.create("Occasion", Kind::Text, Some(&id)).unwrap();
        props.change(&id, field, Change::InitialType(Kind::List)).unwrap();
        let list = Field { kind: Kind::List, ..field };
        assert!(props.values(&id).fields().eq([list]));
        let saved: String = props.db().unwrap().query_row("SELECT kind FROM properties WHERE id=?", [field.id], |r| r.get(0)).unwrap();
        assert_eq!(saved, "list");
        props.change(&id, list, Change::Set("Travel")).unwrap();
        assert!(props.change(&id, list, Change::InitialType(Kind::Number)).is_err());
        assert_eq!(props.values(&id).get(list), ["Travel"]);
        props.change(&id, list, Change::Remove("Travel")).unwrap();
        props.change(&albums[1].id(), list, Change::AddRow).unwrap();
        assert!(props.change(&id, list, Change::InitialType(Kind::Text)).is_err());
    }

    #[test]
    fn no_editing_unknown_album_buckets_or_a_replacement_at_the_same_index() {
        let mut s = App::new(Output::Silent, Store::memory());
        crate::scene_library(&mut s);
        s.open_properties(0);
        s.edit_property(crate::app::property_editor::Edit::Values(s.properties.definitions[0].field));
        let mut track = crate::demo_tracks().remove(0);
        track.album = None;
        s.set_library(vec![track], false);
        s.change_property("Wrong album", false);
        assert!(s.properties.albums.is_empty());
        s.property_editor = None;
        s.open_properties(0);
        assert!(s.property_editor.is_none());
    }

    #[test]
    fn v1_migrates_existing_values_and_preserves_empty_rows_and_old_view_keys() {
        let dir = std::env::temp_dir().join(format!("peri-v1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let id = crate::album::build(&crate::demo_tracks())[0].id();
        let db = Connection::open(dir.join("library.db")).unwrap();
        db.execute_batch(schema::V1).unwrap();
        db.execute_batch(
            "INSERT INTO properties(name, name_key, multiple) VALUES ('Tags','tags',1), ('Season','season',0), ('Mood','mood',0);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO album_properties VALUES (?1,1,'Warm','warm'), (?1,1,'Calm','calm'), (?1,2,'Fall','fall')",
            [serde_json::to_string(&id).unwrap()],
        )
        .unwrap();
        drop(db);
        let (mut props, _) = Properties::load(Some(&dir)).unwrap();
        let tags: Field = serde_json::from_str(r#"{"id":1,"multiple":true}"#).unwrap();
        let season: Field = serde_json::from_str(r#"{"id":2,"multiple":false}"#).unwrap();
        assert_eq!(tags.kind, Kind::List);
        assert_eq!(season.kind, Kind::Text);
        assert_eq!(props.values(&id).get(tags), ["Calm", "Warm"]);
        assert_eq!(props.values(&id).get(season), ["Fall"]);
        let backup = std::fs::read_dir(dir.join("library-backups")).unwrap().next().unwrap().unwrap().path();
        assert_eq!(Connection::open(backup).unwrap().query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        let mood = props.definitions[2].field;
        props.change(&id, mood, Change::AddRow).unwrap();
        props.change(&id, tags, Change::RemoveRow).unwrap();
        drop(props);
        let (reopened, _) = Properties::load(Some(&dir)).unwrap();
        assert_eq!(reopened.values(&id).fields().collect::<Vec<_>>(), [season, mood]);
        assert_eq!(reopened.values(&id).value(mood), Value::None);
        assert!(reopened.values(&id).get(tags).is_empty());
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn typed_properties_validate_sort_filter_and_group_without_losing_precision() {
        use crate::query::view::{GroupBy, View, evaluate};
        let mut albums = crate::album::build(&crate::demo_tracks());
        let (mut props, _) = Properties::open(None);
        for (kind, small, large, invalid) in [
            (Kind::Number, "2.125", "10", "NaN"),
            (Kind::Date, "2024-02-29", "2024-03-01", "2025-02-29"),
            (Kind::Time, "00:05", "23:59", "24:01"),
            (Kind::DateTime, "1960-01-01 09:30", "1960-01-01 09:31", "2020-02-30 12:00"),
        ] {
            let field = props.define(None, &format!("My {kind:?}"), kind).unwrap();
            let p = Property::Custom(field);
            for (i, v) in [(0, large), (1, small)] {
                albums[i].properties = props.change(&albums[i].id(), field, Change::Set(v)).unwrap();
                assert_eq!(p.display(&p.value(&albums[i])), v);
            }
            assert!(props.change(&albums[1].id(), field, Change::Set(invalid)).is_err());
            assert_eq!(props.values(&albums[1].id()).get(field), [small]);
            let mut view = View::new("Typed");
            view.sorts.push(Sort { property: p, direction: Direction::Asc });
            assert_eq!(&evaluate(&view, &albums, "").order[..2], &[1, 0]);
            view.group_by = Some(GroupBy { property: p, direction: Direction::Asc });
            let result = evaluate(&view, &albums, "");
            assert_eq!(result.sections[0].title, small);
            assert_eq!(result.sections[1].title, large);
            view.filter.children.push(Node::Condition(Condition { property: p, op: Operator::Gt, value: small.into(), value_id: None }));
            assert_eq!(evaluate(&view, &albums, "").order, [0]);
        }
    }
}
