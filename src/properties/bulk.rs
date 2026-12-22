//! One change to a property across several albums. The plan is worked out first and shown for
//! confirmation; applying it writes exactly those rows, and undoing it writes them back.

use super::*;

#[derive(Clone, Copy)]
pub enum BulkEdit<'a> {
    /// A list gains the items and keeps its own; anything else takes the one value.
    Set(&'a [String]),
    RemoveItems(&'a [String]),
    RemoveProperty,
}

/// One album's row before and after. `None` is no row at all, unlike an empty one.
#[derive(Clone, Debug, PartialEq)]
pub struct RowChange {
    pub album: AlbumId,
    pub before: Option<Vec<String>>,
    pub after: Option<Vec<String>>,
}

impl RowChange {
    pub fn changes(&self) -> bool {
        self.before != self.after
    }
}

/// A property in the catalog, or one the change creates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BulkTarget<'a> {
    Existing(Field),
    New(&'a str, Kind),
}

/// What undoing an applied change needs.
#[derive(Debug)]
pub struct Applied {
    pub field: Field,
    pub created: bool,
    /// Values the property didn't have before.
    pub labels: Vec<String>,
    /// Each changed row, with the id that gave it its place on the album page.
    rows: Vec<(RowChange, Option<i64>)>,
}

impl Properties {
    fn row(&self, album: &AlbumId, field: Field) -> Option<Vec<String>> {
        let values = self.albums.get(album)?;
        values.fields().any(|f| f == field).then(|| values.get(field).to_vec())
    }

    /// What `edit` would do to each of `albums`, in their order. Values are checked, and take
    /// the spelling the property already has for them.
    pub fn plan_bulk(&self, target: BulkTarget<'_>, albums: &[AlbumId], edit: BulkEdit<'_>) -> Result<Vec<RowChange>, Error> {
        let field = match target {
            BulkTarget::Existing(field) => field,
            // No album has it, whatever its id will be.
            BulkTarget::New(name, kind) => {
                self.checked_name(None, name)?;
                Field { id: 0, kind }
            }
        };
        let canonical = |values: &[String]| -> Result<Vec<String>, Error> {
            values
                .iter()
                .map(|v| {
                    let v = field.normalize(v)?;
                    Ok(self.value_id(field, &v).and_then(|id| self.value_label(field, id)).map_or(v, str::to_owned))
                })
                .collect()
        };
        let has = |list: &[String], v: &str| list.iter().any(|x| comparison_key(x) == comparison_key(v));
        let (values, removing) = match edit {
            BulkEdit::Set(v) => (canonical(v)?, false),
            BulkEdit::RemoveItems(v) => (canonical(v)?, true),
            BulkEdit::RemoveProperty => (Vec::new(), true),
        };
        if field.kind != Kind::List && values.len() > 1 {
            return Err(format!("{} holds one value.", field.type_label()).into());
        }
        Ok(albums
            .iter()
            .map(|album| {
                let before = self.row(album, field);
                let after = match edit {
                    BulkEdit::RemoveProperty => None,
                    _ if removing => before.as_ref().map(|list| list.iter().filter(|x| !has(&values, x)).cloned().collect()),
                    _ if field.kind == Kind::List => {
                        let mut list = before.clone().unwrap_or_default();
                        for v in &values {
                            if !has(&list, v) {
                                list.push(v.clone());
                            }
                        }
                        // As they're read back.
                        list.sort_by_cached_key(|v| comparison_key(v));
                        Some(list)
                    }
                    _ => Some(values.clone()),
                };
                RowChange { album: album.clone(), before, after }
            })
            .collect())
    }

    /// Writes a plan in one transaction: all of it or, when anything has changed since, none.
    pub fn apply_bulk(&mut self, target: BulkTarget<'_>, plan: &[RowChange]) -> Result<Applied, Error> {
        let known = match target {
            BulkTarget::Existing(field) => Some(field),
            BulkTarget::New(..) => None,
        };
        if let Some(field) = known
            && plan.iter().any(|r| self.row(&r.album, field) != r.before)
        {
            return Err("These albums have changed. Check the preview again.".into());
        }
        let name = match target {
            BulkTarget::New(name, _) => self.checked_name(None, name)?.to_owned(),
            BulkTarget::Existing(_) => String::new(),
        };
        let changed: Vec<&RowChange> = plan.iter().filter(|r| r.changes()).collect();
        let mut labels: Vec<String> = Vec::new();
        for v in changed.iter().filter_map(|r| r.after.as_ref()).flatten() {
            if known.is_none_or(|f| f.vocabulary() && self.value_id(f, v).is_none()) && !labels.contains(v) {
                labels.push(v.clone());
            }
        }
        self.update(known, |db| {
            let field = match target {
                BulkTarget::Existing(field) => field,
                BulkTarget::New(_, kind) => {
                    db.execute(
                        "INSERT INTO properties(name, name_key, kind) VALUES (?,?,?)",
                        params![name, comparison_key(&name), type_code(kind)?],
                    )?;
                    Field { id: db.last_insert_rowid(), kind }
                }
            };
            let rows = changed
                .into_iter()
                .map(|r| Ok((r.clone(), write_row(db, field, &r.album, r.after.as_deref(), None)?)))
                .collect::<Result<Vec<_>, Error>>()?;
            Ok(Applied { field, created: known.is_none(), labels, rows })
        })
    }

    /// Puts every row back. Refused once any of them has been edited, rather than lose that.
    /// `keep` names new values a saved filter has come to use.
    pub fn undo_bulk(&mut self, applied: &Applied, keep: impl Fn(&str) -> bool) -> Result<(), Error> {
        let field = applied.field;
        if applied.rows.iter().any(|(r, _)| self.row(&r.album, field) != r.after) {
            return Err("Some of these albums have changed since, so this can’t be undone.".into());
        }
        self.update(Some(field), |db| {
            for (r, id) in &applied.rows {
                write_row(db, field, &r.album, r.before.as_deref(), *id)?;
            }
            for label in applied.labels.iter().filter(|l| field.vocabulary() && !keep(l)) {
                db.execute(
                    "DELETE FROM property_values WHERE property=?1 AND label_key=?2
                     AND NOT EXISTS (SELECT 1 FROM album_values WHERE property=?1 AND value_id=property_values.id)",
                    params![field.id, comparison_key(label)],
                )?;
            }
            Ok(())
        })
    }
}

/// Makes the album's row hold exactly `values`, or removes it. `place` is the id a removed row
/// had, taken again if it's still free. Returns the id the row had before.
fn write_row(db: &Connection, field: Field, album: &AlbumId, values: Option<&[String]>, place: Option<i64>) -> Result<Option<i64>, Error> {
    let album = serde_json::to_string(album)?;
    let existing: Option<i64> =
        db.query_row("SELECT id FROM album_fields WHERE album=? AND property=?", params![album, field.id], |r| r.get(0)).optional()?;
    db.execute("DELETE FROM album_values WHERE album=? AND property=?", params![album, field.id])?;
    let Some(values) = values else {
        db.execute("DELETE FROM album_fields WHERE album=? AND property=?", params![album, field.id])?;
        return Ok(existing);
    };
    if existing.is_none() {
        let taken = db.query_row("SELECT EXISTS (SELECT 1 FROM album_fields WHERE id=?)", [place], |r| r.get::<_, bool>(0))?;
        let place = place.filter(|_| !taken);
        db.execute("INSERT INTO album_fields(id,album,property) VALUES (?,?,?)", params![place, album, field.id])?;
    }
    if field.vocabulary() {
        for value in values {
            let (id, _) = ensure_value(db, field.id, value.clone())?;
            db.execute("INSERT INTO album_values(album,property,value_id) VALUES (?,?,?)", params![album, field.id, id])?;
        }
    } else {
        db.execute("UPDATE album_fields SET scalar=? WHERE album=? AND property=?", params![values.first(), album, field.id])?;
    }
    Ok(existing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> (Properties, Vec<AlbumId>) {
        (Properties::load(None).unwrap().0, crate::album::build(&crate::demo_tracks()).iter().map(|a| a.id()).collect())
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_single_value_replaces_and_undo_restores_values_and_places() {
        let (mut props, ids) = open();
        let tags = props.definitions[0].field;
        let season = props.define(None, "Season", Kind::Text).unwrap();
        props.change(&ids[0], season, Change::Set("Winter")).unwrap();
        props.change(&ids[0], tags, Change::Set("Live")).unwrap();
        props.change(&ids[1], season, Change::AddRow).unwrap();
        props.add_value(season, "Summer").unwrap();
        let target = BulkTarget::Existing(season);
        let plan = props.plan_bulk(target, &ids[..3], BulkEdit::Set(&list(&["summer"]))).unwrap();
        let before: Vec<_> = plan.iter().map(|r| r.before.clone()).collect();
        assert_eq!(before, [Some(list(&["Winter"])), Some(vec![]), None]);
        assert!(plan.iter().all(|r| r.after == Some(list(&["Summer"]))), "the property's own spelling");
        let done = props.apply_bulk(target, &plan).unwrap();
        assert_eq!((done.rows.len(), done.created, done.labels.len()), (3, false, 0));
        assert!(props.apply_bulk(target, &plan).is_err(), "a stale plan writes nothing");
        assert!(ids[..3].iter().all(|id| props.values(id).get(season) == ["Summer"]));
        props.undo_bulk(&done, |_| false).unwrap();
        assert_eq!(props.values(&ids[0]).get(season), ["Winter"]);
        assert!(props.values(&ids[1]).fields().eq([season]) && props.values(&ids[2]).fields().next().is_none());

        let plan = props.plan_bulk(target, &ids[..3], BulkEdit::RemoveProperty).unwrap();
        assert_eq!(plan.iter().filter(|r| r.changes()).count(), 2);
        let done = props.apply_bulk(target, &plan).unwrap();
        assert!(props.values(&ids[0]).fields().eq([tags]));
        props.undo_bulk(&done, |_| false).unwrap();
        assert!(props.values(&ids[0]).fields().eq([season, tags]), "back in its old place");
    }

    #[test]
    fn lists_append_without_duplicates_and_lose_only_the_named_items() {
        let (mut props, ids) = open();
        let tags = props.definitions[0].field;
        props.change(&ids[0], tags, Change::Set("Live")).unwrap();
        props.change(&ids[1], tags, Change::Set("Top 10")).unwrap();
        let target = BulkTarget::Existing(tags);
        let plan = props.plan_bulk(target, &ids[..3], BulkEdit::Set(&list(&["Late", "LIVE"]))).unwrap();
        assert_eq!(plan[0].after, Some(list(&["Late", "Live"])));
        assert_eq!(plan[1].after, Some(list(&["Late", "Live", "Top 10"])));
        let done = props.apply_bulk(target, &plan).unwrap();
        for r in &plan {
            assert_eq!(props.row(&r.album, tags), r.after, "the preview is what was written");
        }
        assert_eq!(done.labels, ["Late"]);
        let plan = props.plan_bulk(target, &ids[..4], BulkEdit::RemoveItems(&list(&["live"]))).unwrap();
        assert_eq!(plan[0].after, Some(list(&["Late"])));
        assert_eq!((plan[3].before.clone(), plan[3].changes()), (None, false));
        let removed = props.apply_bulk(target, &plan).unwrap();
        assert!(props.undo_bulk(&done, |_| false).is_err(), "edited since");
        props.undo_bulk(&removed, |_| false).unwrap();
        props.undo_bulk(&done, |_| false).unwrap();
        assert_eq!(props.values(&ids[1]).get(tags), ["Top 10"]);
        assert!(props.value_id(tags, "Late").is_none(), "a value it brought in goes with it");
    }

    #[test]
    fn a_new_property_is_created_with_its_values_or_not_at_all() {
        let (mut props, ids) = open();
        let target = BulkTarget::New("Rating", Kind::Number);
        assert!(props.plan_bulk(target, &ids, BulkEdit::Set(&list(&["high"]))).is_err());
        assert!(props.plan_bulk(BulkTarget::New("tags", Kind::Text), &ids, BulkEdit::Set(&[])).is_err());
        let plan = props.plan_bulk(target, &ids, BulkEdit::Set(&list(&["9.50"]))).unwrap();
        assert_eq!(props.definitions.len(), 2, "planning creates nothing");
        let done = props.apply_bulk(target, &plan).unwrap();
        assert!(done.created);
        assert!(ids.iter().all(|id| props.values(id).get(done.field) == ["9.5"]));
        props.undo_bulk(&done, |_| false).unwrap();
        assert_eq!(props.assigned_albums(done.field).count(), 0);
    }
}
