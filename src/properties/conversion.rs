//! Moving values between properties and types. Values are checked against the target before
//! anything is written, so a conversion either keeps every value in use or doesn't happen.

use super::*;

/// The property an album row moves to: one in the catalog, or a new name.
#[derive(Clone, Copy)]
pub enum Target<'a> {
    Existing(Field),
    New(&'a str),
}

/// What a type change does beyond relabelling the property.
#[derive(Debug, Default, PartialEq)]
pub struct KindPlan {
    /// Reusable values on no album. Only Text and List keep those.
    pub dropped: Vec<String>,
    /// Values whose spelling changes, such as `9.50` to `9.5`.
    pub respelled: Vec<(String, String)>,
}

/// `“A”, “B” and 3 more`
fn sample(items: &[String]) -> String {
    let shown: Vec<String> = items.iter().take(3).map(|s| format!("“{}”", excerpt(s))).collect();
    match items.len().saturating_sub(3) {
        0 => shown.join(", "),
        n => format!("{} and {n} more", shown.join(", ")),
    }
}

impl Properties {
    /// Changes which property one album row is, keeping its place and its values. The old
    /// property stays as it is on every other album. A new name takes the old one's type.
    pub fn reassign(&mut self, album: &AlbumId, from: Field, target: Target<'_>) -> Result<Field, Error> {
        let (kind, name) = match target {
            Target::Existing(to) => (to.kind, self.label(Property::Custom(to)).to_owned()),
            Target::New(name) => (from.kind, self.checked_name(None, name)?.to_owned()),
        };
        let current = self.values(album);
        if let Target::Existing(to) = target
            && current.fields().any(|f| f == to)
        {
            return Err(format!("{name} is already on this album.").into());
        }
        let values = current.get(from);
        if kind != Kind::List && values.len() > 1 {
            return Err(format!("{name} holds one value, but this album has {}. Remove the extra values first.", values.len()).into());
        }
        // The id is only known once a new property is inserted; the checks need just its type.
        let checked = Field { id: 0, kind };
        let values: Vec<String> = values
            .iter()
            .map(|v| checked.normalize(v).map_err(|_| format!("“{}” doesn’t fit {name} ({}).", excerpt(v), checked.type_label()).into()))
            .collect::<Result<_, Error>>()?;
        let id = serde_json::to_string(album)?;
        self.update(Some(from), |db| {
            let to = match target {
                Target::Existing(to) => to.id,
                Target::New(_) => {
                    db.execute(
                        "INSERT INTO properties(name, name_key, kind) VALUES (?,?,?)",
                        params![name, comparison_key(&name), type_code(kind)?],
                    )?;
                    db.last_insert_rowid()
                }
            };
            db.execute("DELETE FROM album_values WHERE album=? AND property=?", params![id, from.id])?;
            // Moving the row itself, not replacing it, keeps the order on the album page.
            let moved = db.execute("UPDATE album_fields SET property=?, scalar=NULL WHERE album=? AND property=?", params![to, id, from.id])?;
            if moved == 0 {
                return Err("This property is no longer on the album.".into());
            }
            for value in values {
                if checked.vocabulary() {
                    let (value_id, _) = ensure_value(db, to, value)?;
                    db.execute("INSERT INTO album_values(album,property,value_id) VALUES (?,?,?) ON CONFLICT DO NOTHING", params![id, to, value_id])?;
                } else {
                    db.execute("UPDATE album_fields SET scalar=? WHERE album=? AND property=?", params![value, id, to])?;
                }
            }
            Ok(Field { id: to, kind })
        })
    }

    /// Whether every value in use fits `kind`, and what else the change would do.
    pub fn plan_kind(&self, field: Field, kind: Kind) -> Result<KindPlan, String> {
        let to = Field { kind, ..field };
        if field.kind == Kind::List && kind != Kind::List {
            let several = self.albums.values().filter(|a| a.get(field).len() > 1).count();
            if several > 0 {
                let albums = if several == 1 { "1 album has".to_owned() } else { format!("{several} albums have") };
                return Err(format!("{albums} more than one value. {} holds only one, so remove the extra values first.", to.type_label()));
            }
        }
        let mut plan = KindPlan::default();
        let mut unfit = Vec::new();
        for ValueUsage { label, albums } in self.usage(field) {
            // Leaving Text or List drops the unused values whether or not they'd fit.
            if albums.is_empty() && !to.vocabulary() {
                plan.dropped.push(label);
                continue;
            }
            match to.normalize(&label) {
                Ok(new) if new == label => {}
                Ok(new) => plan.respelled.push((label, new)),
                Err(_) => unfit.push(label),
            }
        }
        unfit.sort_by_cached_key(|s| comparison_key(s));
        plan.dropped.sort_by_cached_key(|s| comparison_key(s));
        plan.respelled.sort();
        if unfit.is_empty() {
            return Ok(plan);
        }
        let verb = if unfit.len() == 1 { "doesn’t" } else { "don’t" };
        let expected = match kind {
            Kind::Text => "one line, up to 120 characters".to_owned(),
            Kind::List => "one line without “/”, up to 120 characters".to_owned(),
            _ => format!("expected {}", kind.placeholder()),
        };
        Err(format!("{} {verb} fit {} ({expected}). Change or remove them first.", sample(&unfit), to.type_label()))
    }

    /// Changes a property's type on every album. Its id, album rows and order stay; between
    /// Text and List so do the value ids that saved filters refer to.
    pub fn change_kind(&mut self, field: Field, kind: Kind) -> Result<Field, Error> {
        self.plan_kind(field, kind)?;
        let to = Field { kind, ..field };
        self.update(Some(field), |db| {
            if !(field.vocabulary() && to.vocabulary()) {
                let rows: Vec<(i64, String, String)> = db
                    .prepare(
                        "SELECT f.id, f.album, COALESCE(v.label, f.scalar) FROM album_fields f
                         LEFT JOIN album_values a USING (album,property)
                         LEFT JOIN property_values v ON v.property=f.property AND v.id=a.value_id
                         WHERE f.property=? AND COALESCE(v.label, f.scalar) IS NOT NULL ORDER BY f.id",
                    )?
                    .query_map([field.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                // Cascades to the assignments and to redirects from merged values.
                db.execute("DELETE FROM property_values WHERE property=?", [field.id])?;
                db.execute("UPDATE album_fields SET scalar=NULL WHERE property=?", [field.id])?;
                for (row, album, value) in rows {
                    let value = to.normalize(&value)?;
                    if to.vocabulary() {
                        let (value_id, _) = ensure_value(db, field.id, value)?;
                        db.execute("INSERT INTO album_values(album,property,value_id) VALUES (?,?,?)", params![album, field.id, value_id])?;
                    } else {
                        db.execute("UPDATE album_fields SET scalar=? WHERE id=?", params![value, row])?;
                    }
                }
            }
            db.execute("UPDATE properties SET kind=? WHERE id=?", params![type_code(kind)?, field.id])?;
            Ok(to)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> (Properties, [AlbumId; 2]) {
        let albums = crate::album::build(&crate::demo_tracks());
        (Properties::load(None).unwrap().0, [albums[0].id(), albums[1].id()])
    }

    #[test]
    fn reassigning_a_row_moves_its_values_and_leaves_the_old_property_alone_elsewhere() {
        let (mut props, [a, b]) = open();
        let [tags, mood] = [0, 1].map(|i| props.definitions[i].field);
        let season = props.define(None, "Season", Kind::Text).unwrap();
        for v in ["Calm", "Warm"] {
            props.change(&a, tags, Change::Set(v)).unwrap();
            props.change(&b, tags, Change::Set(v)).unwrap();
        }
        props.change(&a, season, Change::Set("Fall")).unwrap();
        props.change(&b, mood, Change::Set("CALM")).unwrap();

        assert!(props.reassign(&a, tags, Target::Existing(season)).is_err(), "already on the album");
        assert_eq!(props.reassign(&a, tags, Target::Existing(mood)).unwrap(), mood);
        assert!(props.values(&a).fields().eq([mood, season]), "the row keeps its place");
        assert_eq!(props.values(&a).get(mood), ["CALM", "Warm"], "reuses the spelling Mood already has");
        assert_eq!(props.values(&b).get(tags), ["Calm", "Warm"]);
        assert_eq!(props.label(Property::Custom(tags)), "Tags");
        assert!(props.value_id(tags, "Calm").is_some());

        let origin = props.reassign(&a, season, Target::New("Origin")).unwrap();
        assert_eq!(origin.kind, Kind::Text);
        assert_eq!(props.values(&a).get(origin), ["Fall"]);
        assert!(props.reassign(&a, origin, Target::New(" tags ")).is_err(), "names stay unique");
    }

    #[test]
    fn reassigning_never_drops_values_that_do_not_fit() {
        let (mut props, [a, _]) = open();
        let tags = props.definitions[0].field;
        let [season, rating] = [("Season", Kind::Text), ("Rating", Kind::Number)].map(|(n, k)| props.define(None, n, k).unwrap());
        props.change(&a, tags, Change::Set("8")).unwrap();
        props.change(&a, tags, Change::Set("Live")).unwrap();
        for to in [season, rating] {
            assert!(props.reassign(&a, tags, Target::Existing(to)).is_err());
        }
        assert_eq!(props.values(&a).get(tags), ["8", "Live"]);
        props.change(&a, tags, Change::Remove("8")).unwrap();
        assert!(props.reassign(&a, tags, Target::Existing(rating)).unwrap_err().to_string().contains("Live"));
        props.change(&a, tags, Change::Remove("Live")).unwrap();
        props.reassign(&a, tags, Target::Existing(rating)).unwrap();
        assert!(props.values(&a).fields().eq([rating]), "an empty row can become anything");
    }

    #[test]
    fn text_and_list_convert_both_ways_with_the_same_value_ids() {
        let (mut props, [a, b]) = open();
        let tags = props.definitions[0].field;
        props.change(&a, tags, Change::Set("Live")).unwrap();
        props.change(&b, tags, Change::Set("Live")).unwrap();
        props.change(&b, tags, Change::Set("Loud")).unwrap();
        props.add_value(tags, "Unused").unwrap();
        let id = props.value_id(tags, "Live");
        assert!(props.change_kind(tags, Kind::Text).unwrap_err().to_string().contains("1 album has"));
        props.change(&b, tags, Change::Remove("Loud")).unwrap();
        let single = props.change_kind(tags, Kind::Text).unwrap();
        assert_eq!((single.id, single.kind), (tags.id, Kind::Text));
        assert_eq!(props.value_id(single, "Live"), id);
        assert!(props.value_id(single, "Unused").is_some());
        assert_eq!(props.values(&a).get(single), ["Live"]);
        props.change(&a, single, Change::Set("AC/DC")).unwrap();
        assert!(props.change_kind(single, Kind::List).is_err(), "list items reserve the slash");
    }

    #[test]
    fn text_becomes_a_number_and_back_and_reports_what_it_drops() {
        let (mut props, [a, b]) = open();
        let score = props.define(None, "Score", Kind::Text).unwrap();
        props.change(&a, score, Change::Set("9.50")).unwrap();
        props.change(&b, score, Change::Set("great")).unwrap();
        assert!(props.plan_kind(score, Kind::Number).unwrap_err().contains("great"));
        props.change(&b, score, Change::Set("9.5")).unwrap();
        let plan = props.plan_kind(score, Kind::Number).unwrap();
        assert_eq!(plan, KindPlan { dropped: vec!["great".into()], respelled: vec![("9.50".into(), "9.5".into())] });
        let number = props.change_kind(score, Kind::Number).unwrap();
        for album in [&a, &b] {
            assert_eq!(props.values(album).get(number), ["9.5"]);
        }
        assert!(props.change_kind(score, Kind::Number).is_err(), "a stale type is refused");
        assert!(props.change_kind(number, Kind::Date).is_err());
        let list = props.change_kind(number, Kind::List).unwrap();
        assert_eq!(props.usage(list).len(), 1);
        assert_eq!(props.values(&b).get(list), ["9.5"]);
    }
}
