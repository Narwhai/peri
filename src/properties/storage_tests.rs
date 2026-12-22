use super::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("peri-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn albums() -> [AlbumId; 2] {
    let albums = crate::album::build(&crate::demo_tracks());
    [albums[0].id(), albums[1].id()]
}

#[test]
fn v2_migration_preserves_rows_scalars_and_property_scoped_spelling() {
    let dir = temp("properties-v2");
    let [a, b] = albums();
    let db = Connection::open(dir.join("library.db")).unwrap();
    db.execute_batch(schema::V1).unwrap();
    db.execute_batch(schema::V2).unwrap();
    db.execute_batch(
        "INSERT INTO properties(name,name_key,kind) VALUES
            ('Season','season','text'), ('Tags','tags','list'), ('Rating','rating','number'), ('When','when','datetime');",
    )
    .unwrap();
    let ids = [serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap()];
    db.execute("INSERT INTO album_fields(album,property) VALUES (?1,3), (?2,1), (?1,4), (?1,2), (?1,1), (?2,2), (?2,4)", ids.each_ref())
        .unwrap();
    db.execute(
        "INSERT INTO album_properties VALUES
            (?1,1,'ÉTÉ','été'), (?2,1,'Été','été'), (?1,2,'été','été'), (?2,2,'ÉTÉ','été'), (?1,2,'Rain','rain'),
            (?1,3,'2.125','2.125'), (?2,4,'1960-01-01 09:30','1960-01-01 09:30')",
        ids.each_ref(),
    )
    .unwrap();
    drop(db);

    let (mut props, _) = Properties::load(Some(&dir)).unwrap();
    let backup = std::fs::read_dir(dir.join("library-backups")).unwrap().next().unwrap().unwrap().path();
    let version = |db: &Connection| db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0)).unwrap();
    assert_eq!(version(&Connection::open(backup).unwrap()), 2);
    assert_eq!(version(props.db().unwrap()), 4);
    let [season, tags, rating, when] = [0, 1, 2, 3].map(|i| props.definitions[i].field);
    assert!(props.values(&a).fields().eq([rating, when, tags, season]));
    assert_eq!(props.values(&a).get(rating), ["2.125"]);
    assert!(props.values(&a).get(when).is_empty());
    assert_eq!(props.assigned_albums(when).count(), 2);
    assert_eq!(props.values(&b).get(when), ["1960-01-01 09:30"]);
    assert_eq!(props.values(&a).get(tags), ["Rain", "été"]);
    assert_eq!(props.values(&b).get(tags), ["été"]);
    assert_eq!(props.values(&a).get(season), ["Été"]);
    assert_eq!(props.values(&b).get(season), ["Été"]);
    assert_eq!(props.value_id(rating, "2.125"), None);
    assert_eq!(props.usage(season)[0].albums.len(), 2);
    let id = props.value_id(season, " ÉTÉ ").unwrap();
    assert_eq!(props.value_label(tags, id), None);
    assert!(props.db().unwrap().execute("INSERT INTO album_values VALUES (?,2,?)", params![ids[0], id]).is_err());
    drop(props);
    let (props, _) = Properties::load(Some(&dir)).unwrap();
    assert_eq!(props.value_label(season, id), Some("Été"));
    assert!(props.values(&a).fields().eq([rating, when, tags, season]));
    drop(props);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unassigned_choices_persist_and_single_value_changes_reuse_the_vocabulary() {
    let dir = temp("properties-vocab");
    let [a, b] = albums();
    let (mut props, _) = Properties::load(Some(&dir)).unwrap();
    let field = props.create("Season", Kind::Text, Some(&a)).unwrap();
    props.add_value(field, " Summer ").unwrap();
    assert!(props.add_value(field, "SUMMER").is_err());
    assert!(props.change(&a, field, Change::InitialType(Kind::Number)).is_err());
    let summer = props.value_id(field, "summer").unwrap();
    props.change(&a, field, Change::Set("summer")).unwrap();
    props.change(&b, field, Change::Set("SUMMER")).unwrap();
    assert_eq!(props.values(&a).get(field), ["Summer"]);
    props.change(&b, field, Change::Set("Rain/Snow")).unwrap();
    assert_eq!(props.values(&b).get(field), ["Rain/Snow"]);
    props.change(&a, field, Change::Remove("SUMMER")).unwrap();
    assert!(props.values(&a).get(field).is_empty());
    props.add_value(field, "Winter").unwrap();
    drop(props);

    let (mut props, _) = Properties::load(Some(&dir)).unwrap();
    assert_eq!(props.assigned_albums(field).count(), 2);
    assert_eq!(props.choices(field)["summer"], "Summer");
    assert_eq!(props.value_id(field, "summer"), Some(summer));
    assert_eq!(props.usage(field).iter().filter(|v| v.albums.is_empty()).count(), 2);
    props.edit_value(field, "Rain/Snow", Some("FALL"), false).unwrap();
    props.edit_value(field, "fall", Some("Winter"), true).unwrap();
    assert_eq!(props.values(&b).get(field), ["Winter"]);
    props.change(&b, field, Change::RemoveRow).unwrap();
    assert_eq!(props.choices(field).len(), 2);
    assert!(props.delete_unused(field).is_err());
    props.change(&a, field, Change::RemoveRow).unwrap();
    props.delete_unused(field).unwrap();
    assert_eq!(props.value_label(field, summer), None);
    drop(props);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn merging_overlaps_retargets_saved_ids_but_deleting_never_reuses_them() {
    let dir = temp("properties-merges");
    let [a, b] = albums();
    let (mut props, _) = Properties::load(Some(&dir)).unwrap();
    let [tags, mood] = [0, 1].map(|i| props.definitions[i].field);
    props.change(&a, mood, Change::Set("Calm")).unwrap();
    for label in ["Calm", "WARM", "calm"] {
        props.change(&a, tags, Change::Set(label)).unwrap();
    }
    props.change(&b, tags, Change::Set("CALM")).unwrap();
    assert_eq!(props.values(&a).get(tags), ["Calm", "WARM"]);
    props.add_value(tags, "Breezy").unwrap();
    let ids = ["Calm", "Warm", "Breezy"].map(|s| props.value_id(tags, s).unwrap());
    props.edit_value(tags, "Calm", Some("CALM"), false).unwrap();
    assert_eq!(props.value_id(tags, "calm"), Some(ids[0]));
    assert_eq!(props.values(&a).get(tags), ["CALM", "WARM"]);
    assert_eq!(props.values(&b).get(tags), ["CALM"]);
    assert!(props.edit_value(tags, "Calm", Some("warm"), false).is_err());
    assert!(props.edit_value(tags, "Calm", Some("missing"), true).is_err());
    props.edit_value(tags, "Calm", Some("warm"), true).unwrap();
    assert_eq!(props.value_id(tags, "calm"), None);
    assert_eq!(props.values(&a).get(tags), ["WARM"]);
    assert_eq!(props.values(&b).get(tags), ["WARM"]);
    props.edit_value(tags, "warm", Some("Breezy"), true).unwrap();
    props.edit_value(tags, "Breezy", Some("Soft"), false).unwrap();
    drop(props);

    let (mut props, _) = Properties::load(Some(&dir)).unwrap();
    assert_eq!(props.choices(tags).len(), 1);
    assert_eq!(props.value_id(tags, "soft"), Some(ids[2]));
    for id in ids {
        assert_eq!(props.value_label(tags, id), Some("Soft"));
        assert_eq!(props.value_label(mood, id), None);
    }
    props.edit_value(tags, "Soft", None, false).unwrap();
    assert!(props.values(&a).fields().eq([mood, tags]));
    assert_eq!(props.values(&a).get(mood), ["Calm"]);
    assert_eq!(props.assigned_albums(tags).count(), 2);
    assert!(props.usage(tags).is_empty());
    props.add_value(tags, "Soft").unwrap();
    assert!(props.value_id(tags, "soft").unwrap() > ids[2]);
    for id in ids {
        assert_eq!(props.value_label(tags, id), None);
    }
    drop(props);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn replacing_and_clearing_scalars_preserves_each_row_without_creating_choices() {
    let [a, b] = albums();
    let (mut props, _) = Properties::load(None).unwrap();
    for (kind, old, new, canonical) in [
        (Kind::Number, "2", "-0.00", "0"),
        (Kind::Time, "01:00", "15:10", "15:10"),
        (Kind::Date, "1960-02-29", "2012-03-10", "2012-03-10"),
        (Kind::DateTime, "1960-02-01 12:00", "2024-01-01T10:01", "2024-01-01 10:01"),
    ] {
        let field = props.define(None, &format!("My {kind:?}"), kind).unwrap();
        assert!(props.add_value(field, old).is_err());
        for album in [&a, &b] {
            props.change(album, field, Change::Set(old)).unwrap();
        }
        assert!(props.edit_value(field, old, Some("invalid"), false).is_err());
        assert_eq!(props.usage(field)[0].albums.len(), 2);
        props.edit_value(field, old, Some(new), false).unwrap();
        assert_eq!(props.values(&a).get(field), [canonical]);
        assert_eq!(props.values(&b).get(field), [canonical]);
        assert_eq!(props.value_id(field, canonical), None);
        props.edit_value(field, canonical, None, false).unwrap();
        assert!(props.choices(field).is_empty());
        assert!(props.usage(field).is_empty());
        assert_eq!(props.assigned_albums(field).count(), 2);
    }
}

#[test]
fn failed_snapshot_read_rolls_back_the_entire_merge() {
    let (mut props, _) = Properties::load(None).unwrap();
    let a = &albums()[0];
    let tags = props.definitions[0].field;
    props.change(a, tags, Change::Set("One")).unwrap();
    props.add_value(tags, "Two").unwrap();
    props
        .db()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER poison AFTER DELETE ON property_values BEGIN
           INSERT INTO album_fields(album,property) VALUES ('not JSON',old.property);
         END;",
        )
        .unwrap();
    assert!(props.edit_value(tags, "One", Some("Two"), true).is_err());
    assert_eq!(props.values(a).get(tags), ["One"]);
    let reread = Properties::read(props.db().unwrap()).unwrap();
    assert_eq!(reread.choices(tags), props.choices(tags));
    assert_eq!(reread.values(a), props.values(a));
}

#[test]
fn invalid_single_value_assignments_block_migration_without_losing_v2_data() {
    let dir = temp("properties-invalid");
    let db = Connection::open(dir.join("library.db")).unwrap();
    db.execute_batch(schema::V1).unwrap();
    db.execute_batch(schema::V2).unwrap();
    db.execute_batch("INSERT INTO properties(name,name_key,kind) VALUES ('Season','season','text')").unwrap();
    let id = serde_json::to_string(&albums()[0]).unwrap();
    db.execute("INSERT INTO album_fields(album,property) VALUES (?,1)", [&id]).unwrap();
    db.execute("INSERT INTO album_properties VALUES (?1,1,'A','a'), (?1,1,'B','b')", [&id]).unwrap();
    drop(db);
    assert!(Properties::load(Some(&dir)).is_err());
    let db = Connection::open(dir.join("library.db")).unwrap();
    assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    assert_eq!(db.query_row("SELECT count(*) FROM album_properties", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn v3_upgrades_for_notes_with_every_reference_intact() {
    let dir = temp("properties-v3");
    let [a, _] = albums();
    let id = serde_json::to_string(&a).unwrap();
    let db = Connection::open(dir.join("library.db")).unwrap();
    db.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    for schema in [schema::V1, schema::V2, schema::V3] {
        db.execute_batch(schema).unwrap();
    }
    db.execute_batch(
        "INSERT INTO properties(id,name,name_key,kind) VALUES (4,'Season','season','text'), (7,'Rating','rating','number');
         INSERT INTO property_values(id,property,label,label_key) VALUES (3,4,'Fall','fall'), (9,4,'Unused','unused');
         INSERT INTO value_redirects(old_id,property,target_id) VALUES (2,4,3);",
    )
    .unwrap();
    db.execute("INSERT INTO album_fields(album,property,scalar) VALUES (?1,7,'9.5'), (?1,4,NULL)", [&id]).unwrap();
    db.execute("INSERT INTO album_values(album,property,value_id) VALUES (?1,4,3)", [&id]).unwrap();
    drop(db);

    let (mut props, warning) = Properties::load(Some(&dir)).unwrap();
    assert!(warning.is_none());
    let [season, rating] = [0, 1].map(|i| props.definitions[i].field);
    assert_eq!((season.id, season.kind, rating.id, rating.kind), (4, Kind::Text, 7, Kind::Number));
    assert!(props.values(&a).fields().eq([rating, season]));
    assert_eq!((props.values(&a).get(rating), props.values(&a).get(season)), (&["9.5".to_owned()][..], &["Fall".to_owned()][..]));
    assert_eq!(props.value_label(season, 2), Some("Fall"));
    assert_eq!(props.choices(season).len(), 2);
    let backup = std::fs::read_dir(dir.join("library-backups")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(Connection::open(backup).unwrap().query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
    let broken = props.db().unwrap().prepare("PRAGMA foreign_key_check").unwrap().exists([]).unwrap();
    assert!(!broken);
    assert!(props.db().unwrap().execute("DELETE FROM properties WHERE id=7", []).is_err(), "still referenced");

    let notes = props.define(None, "Notes", Kind::Notes).unwrap();
    assert!(notes.id > 7);
    props.change(&a, notes, Change::Set("  First line.\r\n\r\nSecond/third.\n ")).unwrap();
    drop(props);
    let (props, _) = Properties::load(Some(&dir)).unwrap();
    assert_eq!(props.values(&a).get(notes), ["First line.\n\nSecond/third."]);
    assert!(props.choices(notes).is_empty(), "one album's note isn't suggested on another");
    drop(props);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notes_convert_from_anything_single_and_back_only_when_short() {
    let (mut props, _) = Properties::load(None).unwrap();
    let [a, _] = albums();
    let source = props.define(None, "Source", Kind::Text).unwrap();
    props.change(&a, source, Change::Set("Vinyl")).unwrap();
    let notes = props.change_kind(source, Kind::Notes).unwrap();
    assert_eq!(props.values(&a).get(notes), ["Vinyl"]);
    props.change(&a, notes, Change::Set("Vinyl.\nSecond pressing.")).unwrap();
    let why = props.change_kind(notes, Kind::Text).unwrap_err().to_string();
    assert!(why.contains("“Vinyl. Second pressing.”") && why.contains("one line"), "{why}");
    let too_long = "x".repeat(20_001);
    assert!(props.change(&a, notes, Change::Set(&too_long)).is_err());
    props.change(&a, notes, Change::Set("CD")).unwrap();
    assert_eq!(props.change_kind(notes, Kind::Text).unwrap().kind, Kind::Text);
}
