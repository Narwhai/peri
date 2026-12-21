//! Personal album metadata. SQLite is the source of truth; views and the editor read a
//! snapshot in memory. A rescan merely joins it to the new albums by Peri's own AlbumId.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::album::AlbumId;
use crate::query::property::{Property, Value, list, text};

/// The immutable part of a definition. Saved views refer to this, not the editable name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Field {
    pub id: i64,
    pub multiple: bool,
}

#[derive(Debug)]
pub struct Definition {
    pub field: Field,
    pub name: String,
}

/// Shared read-only with the album's songs. There are no per-song assignments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values(BTreeMap<i64, Vec<String>>);

impl Values {
    pub fn get(&self, field: Field) -> &[String] {
        self.0.get(&field.id).map_or(&[], Vec::as_slice)
    }

    pub fn value(&self, field: Field) -> Value {
        let items = self.get(field);
        if field.multiple { list(items) } else { text(items.first().map(String::as_str)) }
    }
}

#[derive(Default)]
pub struct Properties {
    db: Option<Connection>,
    pub definitions: Vec<Definition>,
    albums: HashMap<AlbumId, Arc<Values>>,
}

type Error = Box<dyn std::error::Error>;

const SCHEMA: &str = "
CREATE TABLE properties (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    name_key TEXT UNIQUE NOT NULL,
    multiple INTEGER NOT NULL CHECK(multiple IN (0, 1))
);
INSERT INTO properties(name, name_key, multiple) VALUES
    ('Tags', 'tags', 1), ('Season', 'season', 0), ('Mood', 'mood', 0);
CREATE TABLE album_properties (
    album TEXT NOT NULL,
    property INTEGER NOT NULL REFERENCES properties(id) ON DELETE RESTRICT,
    value TEXT NOT NULL,
    value_key TEXT NOT NULL,
    PRIMARY KEY (album, property, value_key)
) WITHOUT ROWID;
PRAGMA user_version = 1;";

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
        if version > 1 {
            return Err("library.db needs a newer version of Peri".into());
        }
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
        let mut warning = None;
        if version == 0 {
            let tx = db.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.commit()?;
        } else if let Some(dir) = dir {
            warning = snapshot(&db, dir).err().map(|e| format!("Couldn't back up album properties: {e}"));
        }
        let definitions = db
            .prepare("SELECT id, multiple, name FROM properties ORDER BY id")?
            .query_map([], |r| Ok(Definition { field: Field { id: r.get(0)?, multiple: r.get(1)? }, name: r.get(2)? }))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut albums = HashMap::<AlbumId, Arc<Values>>::new();
        {
            let mut stmt = db.prepare("SELECT album, property, value FROM album_properties ORDER BY album, property, value_key")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id = serde_json::from_str(&row.get::<_, String>(0)?)?;
                let values = Arc::make_mut(albums.entry(id).or_default());
                values.0.entry(row.get(1)?).or_default().push(row.get(2)?);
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

    /// Create or rename a definition. Its cardinality never changes under a saved query.
    pub fn define(&mut self, existing: Option<Field>, name: &str, multiple: bool) -> Result<Field, Error> {
        let name = clean(name, 40)?;
        let key = name.to_lowercase();
        if Property::ALL.into_iter().chain([Property::Tracks]).any(|p| p.label().to_lowercase() == key)
            || self.definitions.iter().any(|d| Some(d.field) != existing && d.name.to_lowercase() == key)
        {
            return Err("That property name is already taken.".into());
        }
        if let Some(field) = existing {
            if self.db()?.execute("UPDATE properties SET name=?, name_key=? WHERE id=?", params![name, key, field.id])? == 0 {
                return Err("Property no longer exists.".into());
            }
            let def = self.definitions.iter_mut().find(|d| d.field == field).ok_or("Unknown property")?;
            def.name = name.to_owned();
            Ok(field)
        } else {
            let db = self.db()?;
            db.execute("INSERT INTO properties(name, name_key, multiple) VALUES (?,?,?)", params![name, key, multiple])?;
            let field = Field { id: db.last_insert_rowid(), multiple };
            self.definitions.push(Definition { field, name: name.to_owned() });
            Ok(field)
        }
    }

    /// Never remove assignments, even for albums not in the current scan.
    pub fn delete_unused(&mut self, field: Field) -> Result<(), Error> {
        let deleted = self
            .db()?
            .execute("DELETE FROM properties WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM album_properties WHERE property=?1)", [field.id])?;
        if deleted == 0 {
            return Err("Only unused properties can be deleted. Remove its values from all albums first.".into());
        }
        self.definitions.retain(|d| d.field != field);
        Ok(())
    }

    /// One durable edit. A failed insert never loses the old single value or changes the UI.
    pub fn change(&mut self, album: &AlbumId, field: Field, value: &str, remove: bool) -> Result<Arc<Values>, Error> {
        if !self.definitions.iter().any(|d| d.field == field) {
            return Err("Unknown property".into());
        }
        let value = clean(value, 120)?;
        let key = value.to_lowercase();
        let id = serde_json::to_string(album)?;
        let tx = self.db()?.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if remove {
            tx.execute("DELETE FROM album_properties WHERE album=? AND property=? AND value_key=?", params![id, field.id, key])?;
        } else {
            if !field.multiple {
                tx.execute("DELETE FROM album_properties WHERE album=? AND property=?", params![id, field.id])?;
            }
            tx.execute(
                "INSERT INTO album_properties(album, property, value, value_key) VALUES (?,?,?,?) ON CONFLICT DO NOTHING",
                params![id, field.id, value, key],
            )?;
        }
        let items = tx
            .prepare("SELECT value FROM album_properties WHERE album=? AND property=? ORDER BY value_key")?
            .query_map(params![id, field.id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        tx.commit()?;
        let values = self.albums.entry(album.clone()).or_default();
        if items.is_empty() {
            Arc::make_mut(values).0.remove(&field.id);
        } else {
            Arc::make_mut(values).0.insert(field.id, items);
        }
        Ok(values.clone())
    }
}

fn clean(input: &str, limit: usize) -> Result<&str, Error> {
    let s = input.trim();
    if s.is_empty() || s.chars().count() > limit {
        return Err(format!("Enter between 1 and {limit} characters.").into());
    }
    if s.contains('/') || s.chars().any(char::is_control) {
        return Err("Use a single line without “/”.".into());
    }
    Ok(s)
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
    let tmp = dir.join(format!("snapshot-{}.tmp", std::process::id()));
    db.execute("VACUUM INTO ?", [tmp.to_str().ok_or("Invalid backup path")?])?;
    std::fs::rename(tmp, target)?;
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
        s.change_property(" Top 10 ", false);
        let tags = s.properties.definitions[0].field;
        let field = s.properties.define(None, "Weather", false).unwrap();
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
        s.properties.define(Some(field), "Forecast", false).unwrap();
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
    fn deletion_is_blocked_by_assigned_values_and_saved_views() {
        use crate::app::property_editor::Edit;
        let mut s = App::new(Output::Silent, Store::memory());
        crate::scene_library(&mut s);
        s.open_properties(1);
        let tags = s.properties.definitions[0].field;
        s.change_property("A", false);
        s.edit_property(Edit::Rename(tags));
        s.delete_unused_property();
        assert!(s.property_editor.as_ref().unwrap().error.is_some());
        s.edit_property(Edit::Values(tags));
        s.change_property("A", true);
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
        assert_ne!(s.properties.define(None, "Tags", true).unwrap(), tags);
    }

    #[test]
    fn checks_names_values_and_atomic_single_value_replacement() {
        let mut props = Properties::load(None).unwrap().0;
        for name in [" tags ", "YEAR", "Track count", "", "a/b"] {
            assert!(props.define(None, name, false).is_err());
        }
        let album = crate::album::build(&crate::demo_tracks())[0].id();
        let season = props.definitions[1].field;
        props.change(&album, season, "Winter", false).unwrap();
        props
            .db()
            .unwrap()
            .execute_batch("CREATE TRIGGER fail BEFORE INSERT ON album_properties BEGIN SELECT RAISE(ABORT,'test'); END;")
            .unwrap();
        for bad in [" ", "a/b", "Spring"] {
            assert!(props.change(&album, season, bad, false).is_err());
        }
        assert_eq!(props.values(&album).get(season), ["Winter"]);
        let saved: String = props.db().unwrap().query_row("SELECT value FROM album_properties", [], |r| r.get(0)).unwrap();
        assert_eq!(saved, "Winter");
    }

    #[test]
    fn no_editing_unknown_album_buckets_or_a_replacement_at_the_same_index() {
        let mut s = App::new(Output::Silent, Store::memory());
        crate::scene_library(&mut s);
        s.open_properties(0);
        let mut track = crate::demo_tracks().remove(0);
        track.album = None;
        s.set_library(vec![track], false);
        s.change_property("Wrong album", false);
        assert!(s.properties.albums.is_empty());
        s.property_editor = None;
        s.open_properties(0);
        assert!(s.property_editor.is_none());
    }
}
