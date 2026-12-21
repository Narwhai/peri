//! Personal album metadata. SQLite is the source of truth; views and the editor read a
//! snapshot in memory. A rescan merely joins it to the new albums by Peri's own AlbumId.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::album::AlbumId;
use crate::query::property::{Kind, Property, Value, list, number, text};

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
pub const TYPES: [(&str, &str, Kind); 6] = [
    ("text", "Text", Kind::Text),
    ("list", "List", Kind::List),
    ("number", "Number", Kind::Number),
    ("date", "Date", Kind::Date),
    ("time", "Time", Kind::Time),
    ("datetime", "Date & time", Kind::DateTime),
];

impl Field {
    pub fn type_label(self) -> &'static str {
        TYPES.iter().find(|t| t.2 == self.kind).map_or("Unknown", |t| t.1)
    }

    fn normalize(self, input: &str) -> Result<String, Error> {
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
            Kind::Text => text(items.first().map(String::as_str)),
            kind => number(items.first().and_then(|s| kind.parse_number(s))),
        }
    }
}

#[derive(Default)]
pub struct Properties {
    db: Option<Connection>,
    pub definitions: Vec<Definition>,
    albums: HashMap<AlbumId, Arc<Values>>,
}

type Error = Box<dyn std::error::Error>;

const V1: &str = "
CREATE TABLE properties (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    name_key TEXT UNIQUE NOT NULL,
    multiple INTEGER NOT NULL CHECK(multiple IN (0, 1))
);
CREATE TABLE album_properties (
    album TEXT NOT NULL,
    property INTEGER NOT NULL REFERENCES properties(id) ON DELETE RESTRICT,
    value TEXT NOT NULL,
    value_key TEXT NOT NULL,
    PRIMARY KEY (album, property, value_key)
) WITHOUT ROWID;
PRAGMA user_version = 1;";

// Keep the row itself even when its last value is cleared. Its id gives insertion order.
const V2: &str = "
ALTER TABLE properties ADD COLUMN kind TEXT NOT NULL DEFAULT 'text'
    CHECK (kind IN ('text','list','number','date','time','datetime'));
UPDATE properties SET kind='list' WHERE multiple=1;
ALTER TABLE properties DROP COLUMN multiple;
CREATE TABLE album_fields (
    id INTEGER PRIMARY KEY,
    album TEXT NOT NULL,
    property INTEGER NOT NULL REFERENCES properties(id) ON DELETE RESTRICT,
    UNIQUE(album, property)
);
INSERT INTO album_fields(album,property) SELECT DISTINCT album,property FROM album_properties ORDER BY album,property;
PRAGMA user_version = 2;";

impl Properties {
    pub fn open(dir: Option<PathBuf>) -> (Self, Option<String>) {
        match Self::load(dir.as_deref()) {
            Ok(result) => result,
            Err(e) => (Self::default(), Some(format!("Album properties unavailable: {e}"))),
        }
    }

    fn load(dir: Option<&Path>) -> Result<(Self, Option<String>), Error> {
        let mut db = if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
            Connection::open(dir.join("library.db"))?
        } else {
            Connection::open_in_memory()?
        };
        db.busy_timeout(std::time::Duration::from_millis(250))?;
        db.execute_batch("PRAGMA foreign_keys = ON;")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > 2 {
            return Err("library.db needs a newer version of Peri".into());
        }
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
        let mut warning = None;
        if version < 2 {
            if version == 1
                && let Some(dir) = dir
            {
                // Don't migrate unless we have a snapshot of the old schema.
                let folder = dir.join("library-backups");
                std::fs::create_dir_all(&folder)?;
                let name = format!("before-v2-{}.db", crate::listen::unix_now()?);
                backup(&db, &folder.join(name))?;
            }
            let tx = db.transaction()?;
            if version == 0 {
                tx.execute_batch(V1)?;
            }
            tx.execute_batch(V2)?;
            // Seed only a new library. An empty catalog can also mean the user deleted both defaults.
            if version == 0 {
                tx.execute_batch("INSERT INTO properties(name, name_key, kind) VALUES ('Tags','tags','list'), ('Mood','mood','list');")?;
            }
            tx.commit()?;
        } else if let Some(dir) = dir {
            warning = snapshot(&db, dir).err().map(|e| format!("Couldn't back up album properties: {e}"));
        }
        let mut definitions = Vec::new();
        let mut fields = HashMap::new();
        {
            let mut stmt = db.prepare("SELECT id, kind, name FROM properties ORDER BY id")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let code: String = row.get(1)?;
                let kind = TYPES.iter().find(|t| t.0 == code).ok_or("Unknown album property type")?.2;
                let field = Field { id: row.get(0)?, kind };
                fields.insert(field.id, field);
                definitions.push(Definition { field, name: row.get(2)? });
            }
        }
        let mut albums = HashMap::<AlbumId, Arc<Values>>::new();
        {
            let mut stmt = db.prepare(
                "SELECT f.album, f.property, v.value FROM album_fields f
                LEFT JOIN album_properties v USING (album,property) ORDER BY f.id, v.value_key",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id = serde_json::from_str(&row.get::<_, String>(0)?)?;
                let field = *fields.get(&row.get::<_, i64>(1)?).ok_or("Missing property definition")?;
                let values = &mut Arc::make_mut(albums.entry(id).or_default()).0;
                if values.last().is_none_or(|r| r.0 != field) {
                    values.push((field, vec![]));
                }
                if let Some(v) = row.get::<_, Option<String>>(2)? {
                    values.last_mut().unwrap().1.push(v);
                }
            }
        }
        Ok((Self { db: Some(db), definitions, albums }, warning))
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

    pub fn choices(&self, field: Field) -> BTreeMap<String, String> {
        self.albums.values().flat_map(|a| a.get(field)).map(|s| (s.to_lowercase(), s.clone())).collect()
    }

    fn db(&mut self) -> Result<&mut Connection, Error> {
        self.db.as_mut().ok_or_else(|| "Album properties unavailable".into())
    }

    fn checked_name<'a>(&self, existing: Option<Field>, name: &'a str) -> Result<&'a str, Error> {
        let name = clean(name, 40)?;
        if name.contains('/') {
            return Err("Property names cannot contain “/”.".into());
        }
        let key = name.to_lowercase();
        if Property::ALL.into_iter().chain([Property::Tracks]).any(|p| p.label().to_lowercase() == key)
            || self.definitions.iter().any(|d| Some(d.field) != existing && d.name.to_lowercase() == key)
        {
            return Err("That property name is already taken.".into());
        }
        Ok(name)
    }

    /// Create or rename a definition. Its type never changes under a saved query.
    pub fn define(&mut self, existing: Option<Field>, name: &str, kind: Kind) -> Result<Field, Error> {
        let Some(field) = existing else { return self.create(name, kind, None) };
        let name = self.checked_name(existing, name)?;
        if self.db()?.execute("UPDATE properties SET name=?, name_key=? WHERE id=?", params![name, name.to_lowercase(), field.id])? == 0 {
            return Err("Property no longer exists.".into());
        }
        let def = self.definitions.iter_mut().find(|d| d.field == field).ok_or("Unknown property")?;
        def.name = name.to_owned();
        Ok(field)
    }

    /// A new name and its first empty album row are one edit, even if the user closes before entering a value.
    pub fn create(&mut self, name: &str, kind: Kind, album: Option<&AlbumId>) -> Result<Field, Error> {
        let name = self.checked_name(None, name)?;
        let code = TYPES.iter().find(|t| t.2 == kind).ok_or("Unsupported property type")?.0;
        let tx = self.db()?.transaction()?;
        tx.execute("INSERT INTO properties(name, name_key, kind) VALUES (?,?,?)", params![name, name.to_lowercase(), code])?;
        let field = Field { id: tx.last_insert_rowid(), kind };
        if let Some(album) = album {
            tx.execute("INSERT INTO album_fields(album,property) VALUES (?,?)", params![serde_json::to_string(album)?, field.id])?;
        }
        tx.commit()?;
        self.definitions.push(Definition { field, name: name.to_owned() });
        if let Some(album) = album {
            Arc::make_mut(self.albums.entry(album.clone()).or_default()).0.push((field, Vec::new()));
        }
        Ok(field)
    }

    /// Never remove assignments, even for albums not in the current scan.
    pub fn delete_unused(&mut self, field: Field) -> Result<(), Error> {
        let deleted = self
            .db()?
            .execute("DELETE FROM properties WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM album_fields WHERE property=?1)", [field.id])?;
        if deleted == 0 {
            return Err("Only unused properties can be deleted. Remove its row from all albums first.".into());
        }
        self.definitions.retain(|d| d.field != field);
        Ok(())
    }

    /// One durable edit. A failed insert never loses the old single value or changes the UI.
    pub fn change(&mut self, album: &AlbumId, field: Field, change: Change<'_>) -> Result<Arc<Values>, Error> {
        if !self.definitions.iter().any(|d| d.field == field) {
            return Err("Unknown property".into());
        }
        let id = serde_json::to_string(album)?;
        let tx = self.db()?.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let pair = params![id, field.id];
        let clear = "DELETE FROM album_properties WHERE album=? AND property=?";
        if matches!(change, Change::AddRow | Change::Set(_)) {
            tx.execute("INSERT INTO album_fields(album,property) VALUES (?,?) ON CONFLICT DO NOTHING", pair)?;
        }
        match change {
            Change::AddRow => (),
            Change::InitialType(kind) => {
                let code = TYPES.iter().find(|t| t.2 == kind).ok_or("Unsupported property type")?.0;
                // A second window may have assigned or populated the field in the meantime.
                let changed = tx.execute(
                    "UPDATE properties SET kind=?3 WHERE id=?2
                     AND EXISTS (SELECT 1 FROM album_fields WHERE property=?2 AND album=?1)
                     AND NOT EXISTS (SELECT 1 FROM album_fields WHERE property=?2 AND album<>?1)
                     AND NOT EXISTS (SELECT 1 FROM album_properties WHERE property=?2)",
                    params![id, field.id, code],
                )?;
                if changed == 0 {
                    return Err("This property is already in use.".into());
                }
            }
            Change::RemoveRow => {
                tx.execute(clear, pair)?;
                tx.execute("DELETE FROM album_fields WHERE album=? AND property=?", pair)?;
            }
            Change::Remove(value) => {
                tx.execute(
                    "DELETE FROM album_properties WHERE album=? AND property=? AND value_key=?",
                    params![id, field.id, value.to_lowercase()],
                )?;
            }
            Change::Set(value) => {
                let value = field.normalize(value)?;
                if field.kind != Kind::List {
                    tx.execute(clear, pair)?;
                }
                tx.execute(
                    "INSERT INTO album_properties(album, property, value, value_key) VALUES (?,?,?,?) ON CONFLICT DO NOTHING",
                    params![id, field.id, value, value.to_lowercase()],
                )?;
            }
        }
        let items = tx
            .prepare("SELECT value FROM album_properties WHERE album=? AND property=? ORDER BY value_key")?
            .query_map(pair, |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        tx.commit()?;
        let field = if let Change::InitialType(kind) = change {
            let def = self.definitions.iter_mut().find(|d| d.field == field).expect("checked above");
            def.field.kind = kind;
            def.field
        } else {
            field
        };
        let values = self.albums.entry(album.clone()).or_default();
        let rows = &mut Arc::make_mut(values).0;
        if matches!(change, Change::RemoveRow) {
            rows.retain(|r| r.0 != field);
        } else if let Some(row) = rows.iter_mut().find(|r| r.0.id == field.id) {
            *row = (field, items);
        } else {
            rows.push((field, items));
        }
        Ok(values.clone())
    }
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

fn backup(db: &Connection, target: &Path) -> Result<(), Error> {
    let tmp = target.with_extension(format!("{}.tmp", std::process::id()));
    db.execute("VACUUM INTO ?", [tmp.to_str().ok_or("Invalid backup path")?])?;
    std::fs::rename(tmp, target)?;
    Ok(())
}

/// The first open per UTC day snapshots the last session, including any WAL pages.
fn snapshot(db: &Connection, dir: &Path) -> Result<(), Error> {
    let dir = dir.join("library-backups");
    let day = crate::listen::unix_now()?.div_euclid(86400);
    let target = dir.join(format!("library-{day}.db"));
    if target.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    backup(db, &target)?;
    let mut days: Vec<i64> = std::fs::read_dir(&dir)?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.strip_prefix("library-")?.strip_suffix(".db")?.parse().ok())
        .collect();
    days.sort_unstable();
    for day in days.into_iter().rev().skip(7) {
        std::fs::remove_file(dir.join(format!("library-{day}.db")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, Output};
    use crate::query::filter::{Condition, Node, Operator};
    use crate::query::property::Mode;
    use crate::query::store::Store;
    use crate::query::view::{Direction, Sort};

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
        view.filter.children.push(Node::Condition(Condition { property: Property::Custom(field), op: Operator::Is, value: "Rain".into() }));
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
        let mut s = App::new(Output::Silent, Store::memory());
        crate::scene_library(&mut s);
        s.open_properties(1);
        let tags = s.properties.definitions[0].field;
        s.add_property(tags);
        s.change_property("A", false);
        s.edit_property(Edit::Rename(tags));
        s.delete_unused_property();
        assert!(s.property_editor.as_ref().unwrap().error.is_some());
        s.edit_property(Edit::Values(tags));
        s.change_property("A", true);
        s.remove_property(tags);
        s.views.active_mut().filter.children.push(Node::Condition(Condition::new(Property::Custom(tags))));
        s.edit_property(Edit::Rename(tags));
        s.delete_unused_property();
        assert!(s.property_editor.as_ref().unwrap().error.as_ref().unwrap().contains("view"));
        s.views.active_mut().filter.children.clear();
        let p = Property::Custom(tags);
        s.views.active_mut().columns.push(p);
        s.delete_unused_property();
        assert!(s.properties.definitions.iter().any(|d| d.field == tags));
        s.views.active_mut().columns.pop();
        s.views.page_columns.push(p);
        s.delete_unused_property();
        assert!(s.properties.definitions.iter().any(|d| d.field == tags));
        s.views.page_columns.pop();
        s.views.page_widths.insert(p, 120.0);
        s.delete_unused_property();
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
            .execute_batch("CREATE TRIGGER fail BEFORE INSERT ON album_properties BEGIN SELECT RAISE(ABORT,'test'); END;")
            .unwrap();
        for bad in [" ", "a/b", "Spring"] {
            assert!(props.change(&album, season, Change::Set(bad)).is_err());
        }
        assert_eq!(props.values(&album).get(season), ["Winter"]);
        let saved: String = props.db().unwrap().query_row("SELECT value FROM album_properties", [], |r| r.get(0)).unwrap();
        assert_eq!(saved, "Winter");
    }

    #[test]
    fn inline_creation_is_atomic_and_cannot_retype_a_populated_or_shared_row() {
        let (mut props, _) = Properties::load(None).unwrap();
        let albums = crate::album::build(&crate::demo_tracks());
        let id = albums[0].id();
        props.db().unwrap().execute_batch("CREATE TRIGGER fail BEFORE INSERT ON album_fields BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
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
        db.execute_batch(V1).unwrap();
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
            view.filter.children.push(Node::Condition(Condition { property: p, op: Operator::Gt, value: small.into() }));
            assert_eq!(evaluate(&view, &albums, "").order, [0]);
        }
    }
}
