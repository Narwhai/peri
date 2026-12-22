//! Schema upgrades run in the same transaction as reading the first snapshot.

use std::path::Path;

use rusqlite::{Connection, TransactionBehavior, params};

use super::{Error, Properties, ensure_value};

pub(super) const V1: &str = "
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
pub(super) const V2: &str = "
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

// A scalar belongs to the album row itself. Text and List use the same vocabulary;
// composite foreign keys prevent assignments and redirects crossing property boundaries.
pub(super) const V3: &str = "
ALTER TABLE album_fields ADD COLUMN scalar TEXT;
CREATE INDEX album_fields_property ON album_fields(property);
CREATE TABLE property_values (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    property INTEGER NOT NULL REFERENCES properties(id) ON DELETE CASCADE,
    label TEXT NOT NULL,
    label_key TEXT NOT NULL,
    UNIQUE(property, label_key),
    UNIQUE(property, id)
);
CREATE TABLE album_values (
    album TEXT NOT NULL,
    property INTEGER NOT NULL,
    value_id INTEGER NOT NULL,
    PRIMARY KEY(album, property, value_id),
    FOREIGN KEY(album, property) REFERENCES album_fields(album, property) ON DELETE CASCADE,
    FOREIGN KEY(property, value_id) REFERENCES property_values(property, id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX album_values_value ON album_values(property, value_id);
CREATE TABLE value_redirects (
    old_id INTEGER PRIMARY KEY,
    property INTEGER NOT NULL,
    target_id INTEGER NOT NULL,
    FOREIGN KEY(property, target_id) REFERENCES property_values(property, id) ON DELETE CASCADE
);
PRAGMA user_version = 3;";

// SQLite can't widen a CHECK in place. Swapping the column keeps the table, and with it every
// reference to a property.
const V4: &str = "
ALTER TABLE properties RENAME COLUMN kind TO old_kind;
ALTER TABLE properties ADD COLUMN kind TEXT NOT NULL DEFAULT 'text'
    CHECK (kind IN ('text','list','number','date','time','datetime','notes'));
UPDATE properties SET kind=old_kind;
ALTER TABLE properties DROP COLUMN old_kind;
PRAGMA user_version = 4;";

fn migrate(db: &Connection, version: i64) -> Result<(), Error> {
    if version < 3 {
        migrate_to_v3(db, version)?;
    }
    db.execute_batch(V4)?;
    Ok(())
}

fn migrate_to_v3(db: &Connection, version: i64) -> Result<(), Error> {
    if version == 0 {
        db.execute_batch(V1)?;
    }
    if version < 2 {
        db.execute_batch(V2)?;
    }
    db.execute_batch(V3)?;
    // First assigned row wins the spelling. Recompute keys in Rust, not SQLite's ASCII-only lower().
    {
        let mut stmt = db.prepare(
            "SELECT a.album, a.property, a.value, p.kind IN ('text','list')
             FROM album_properties a LEFT JOIN properties p ON p.id=a.property
             LEFT JOIN album_fields f USING(album,property) ORDER BY f.id, a.value_key",
        )?;
        let mut assignments = stmt.query([])?;
        let mut link = db.prepare("INSERT OR IGNORE INTO album_values(album,property,value_id) VALUES (?,?,?)")?;
        let mut scalar = db.prepare("UPDATE album_fields SET scalar=? WHERE album=? AND property=? AND scalar IS NULL")?;
        while let Some(row) = assignments.next()? {
            let album: String = row.get(0)?;
            let property: i64 = row.get(1)?;
            let label: String = row.get(2)?;
            if row.get(3)? {
                let (id, _) = ensure_value(db, property, label)?;
                link.execute(params![album, property, id])?;
            } else if scalar.execute(params![label, album, property])? == 0 {
                return Err("Missing album row or multiple scalar values for an album property".into());
            }
        }
    }
    db.execute_batch("DROP TABLE album_properties;")?;
    // An empty catalog can also mean the user deleted both defaults.
    if version == 0 {
        db.execute_batch("INSERT INTO properties(name, name_key, kind) VALUES ('Tags','tags','list'), ('Mood','mood','list');")?;
    }
    Ok(())
}

impl Properties {
    pub(super) fn load(dir: Option<&Path>) -> Result<(Self, Option<String>), Error> {
        let mut db = if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
            Connection::open(dir.join("library.db"))?
        } else {
            Connection::open_in_memory()?
        };
        db.busy_timeout(std::time::Duration::from_millis(250))?;
        db.execute_batch("PRAGMA foreign_keys = ON;")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > 4 {
            return Err("library.db needs a newer version of Peri".into());
        }
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
        let mut warning = None;
        if let Some(dir) = dir {
            if (1..4).contains(&version) {
                // Don't migrate unless we have a snapshot of the old schema.
                let folder = dir.join("library-backups");
                std::fs::create_dir_all(&folder)?;
                let name = format!("before-v4-{}.db", crate::listen::unix_now()?);
                backup(&db, &folder.join(name))?;
            } else if version == 4 {
                warning = snapshot(&db, dir).err().map(|e| format!("Couldn't back up album properties: {e}"));
            }
        }
        let tx = if version < 4 {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            migrate(&tx, version)?;
            tx
        } else {
            db.transaction()?
        };
        let mut store = Self::read(&tx)?;
        tx.commit()?;
        store.db = Some(db);
        Ok((store, warning))
    }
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
