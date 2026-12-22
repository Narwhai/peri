//! Library-wide property maintenance. Build usage once per selection/change; drawing the
//! dialog and filtering its rows never touch SQLite or walk the music library.
use super::{AlbumId, App, HashMap, HashSet, Property, TextEdit, Views, Widths};
use crate::properties::{Field, Properties, comparison_key, excerpt};
use crate::query::filter::{Condition, Group, Node, Operator};
use crate::query::property::Kind;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Idle,
    NewField(Kind),
    RenameField,
    DeleteField,
    /// The type picked for the property, which may still be its own.
    ChangeType(Kind),
    FieldAlbums,
    FieldViews,
    NewValue,
    Rename(usize),
    Menu(usize),
    Albums(usize),
    Views(usize),
    Merge(usize),
    Confirm { index: usize, target: Option<String>, overlap: usize },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Name,
    Albums,
    Views,
}

pub struct Entry {
    pub label: String,
    pub albums: Vec<String>,
    pub views: Vec<String>,
}

pub struct Manager {
    pub field: Option<Field>,
    pub rows: Vec<Entry>,
    pub albums: Vec<String>,
    pub uses: Vec<String>,
    pub sort: Sort,
    pub descending: bool,
    pub action: Action,
    pub search: TextEdit,
    pub input: TextEdit,
    pub error: Option<String>,
    /// What the chosen type change would do, or why it can't be made.
    pub plan: Result<String, String>,
}

impl Manager {
    fn sort_rows(&mut self) {
        let Some(field) = self.field else { return };
        // Put the labels in typed order, preserving that order when counts tie.
        self.rows.sort_by_cached_key(|r| comparison_key(&r.label));
        if !field.vocabulary() {
            let number = |row: &Entry| field.kind.parse_number(&row.label).unwrap_or_default();
            self.rows.sort_by(|a, b| number(a).total_cmp(&number(b)));
        }
        if self.sort == Sort::Name {
            if self.descending {
                self.rows.reverse();
            }
        } else {
            let count = |r: &Entry| if self.sort == Sort::Albums { r.albums.len() } else { r.views.len() };
            self.rows.sort_by(|a, b| if self.descending { count(b).cmp(&count(a)) } else { count(a).cmp(&count(b)) });
        }
    }
}

/// Bind legacy literals on first use. After a rename/merge, the ID (including a merged
/// ID from older preferences) takes precedence over the now-outdated display string.
fn resolve(group: &mut Group, properties: &Properties, refresh: bool) {
    for node in &mut group.children {
        match node {
            Node::Group(g) => resolve(g, properties, refresh),
            Node::Condition(c) => {
                if let Property::Custom(field) = c.property
                    && field.vocabulary()
                    && c.exact()
                {
                    if refresh && let Some(label) = c.value_id.and_then(|id| properties.value_label(field, id)) {
                        c.value = label.to_owned();
                    }
                    c.value_id = properties.value_id(field, &c.value);
                } else {
                    c.value_id = None;
                }
            }
        }
    }
}

/// One mention per view, even for nested filters or both positive and negative tests.
pub(super) fn exact_keys(group: &Group, field: Field, keys: &mut HashSet<String>) {
    for node in &group.children {
        match node {
            Node::Group(g) => exact_keys(g, field, keys),
            Node::Condition(c) if c.property == Property::Custom(field) && c.exact() => {
                if field.vocabulary() {
                    keys.insert(comparison_key(&c.value));
                } else if let Ok(label) = field.normalize(&c.value) {
                    keys.insert(comparison_key(&label));
                }
            }
            _ => {}
        }
    }
}

impl App {
    pub(super) fn resolve_property_filters(&mut self, refresh: bool) {
        if refresh {
            self.filter_edits.clear();
        }
        if self.properties.available() {
            for view in &mut self.views.list {
                resolve(&mut view.filter, &self.properties, refresh);
            }
        }
    }

    pub fn open_property_manager(&mut self) {
        if !self.properties.available() {
            self.error = Some("Album properties unavailable. Check library.db.".into());
            return;
        }
        self.close_panel();
        self.property_manager = Some(Manager {
            field: None,
            rows: Vec::new(),
            albums: Vec::new(),
            uses: Vec::new(),
            sort: Sort::Name,
            descending: false,
            action: Action::Idle,
            search: TextEdit::new(""),
            input: TextEdit::new(""),
            error: None,
            plan: Ok(String::new()),
        });
        if let Some(field) = self.properties.definitions.first().map(|d| d.field) {
            self.select_managed_field(field);
        }
    }

    /// The manager opened on one property, from its row in the album's list.
    pub fn manage_property(&mut self, field: Field) {
        self.open_property_manager();
        self.select_managed_field(field);
    }

    pub fn close_property_manager(&mut self) {
        self.property_manager = None;
    }

    pub fn managed_input(&mut self) -> &mut TextEdit {
        match &mut self.property_manager {
            Some(m) => &mut m.input,
            None => &mut self.closed_input,
        }
    }

    pub fn managed_search(&mut self) -> &mut TextEdit {
        match &mut self.property_manager {
            Some(m) => &mut m.search,
            None => &mut self.closed_input,
        }
    }

    pub fn select_managed_field(&mut self, field: Field) {
        let Some(m) = &mut self.property_manager else { return };
        let property = Property::Custom(field);
        if m.field != Some(field) {
            m.sort = Sort::Name;
            m.descending = false;
            m.search = TextEdit::new("");
        }
        m.field = Some(field);
        m.action = Action::Idle;
        m.error = None;
        m.uses.clear();
        if self.views.page_columns.contains(&property) {
            m.uses.push("Album and artist pages".into());
        }
        let mut views: HashMap<String, Vec<String>> = HashMap::new();
        for v in self.views.list.iter().filter(|v| v.uses(property)) {
            m.uses.push(v.name.clone());
            let mut keys = HashSet::new();
            exact_keys(&v.filter, field, &mut keys);
            for k in keys {
                views.entry(k).or_default().push(v.name.clone());
            }
        }
        let library: HashMap<_, _> = self.albums.iter().map(|a| (a.id(), a)).collect();
        let album_label = |id: &AlbumId| match library.get(id) {
            Some(a) => {
                let year = a.year.map_or_else(String::new, |y| format!(" ({y})"));
                format!("{} · {}{year}", a.title, a.artist_name())
            }
            None => id.stored_label(),
        };
        m.albums = self.properties.assigned_albums(field).map(album_label).collect();
        m.albums.sort_by_cached_key(|a| comparison_key(a));
        m.rows = self
            .properties
            .usage(field)
            .into_iter()
            .map(|u| {
                let mut albums: Vec<_> = u.albums.iter().map(album_label).collect();
                albums.sort_by_cached_key(|a| comparison_key(a));
                let views = views.remove(&comparison_key(&u.label)).unwrap_or_default();
                Entry { label: u.label, albums, views }
            })
            .collect();
        m.sort_rows();
    }

    pub fn manage(&mut self, action: Action) {
        let plan = match (&action, self.property_manager.as_ref().and_then(|m| m.field)) {
            (&Action::ChangeType(kind), Some(field)) => self.plan_type(field, kind),
            _ => Ok(String::new()),
        };
        let Some(m) = &mut self.property_manager else { return };
        m.plan = plan;
        let text = match action {
            Action::RenameField => m.field.map_or("", |f| self.properties.label(Property::Custom(f))),
            Action::Rename(i) => &m.rows[i].label,
            _ => "",
        };
        m.input = TextEdit::new(text);
        m.input.anchor = 0;
        m.input.focus = text.len();
        m.input.focused = matches!(action, Action::Rename(_) | Action::NewField(_) | Action::NewValue | Action::RenameField);
        m.action = action;
        m.error = None;
    }

    pub fn sort_managed(&mut self, sort: Sort) {
        self.manage(Action::Idle);
        if let Some(m) = &mut self.property_manager {
            m.descending = if sort == m.sort { !m.descending } else { sort != Sort::Name };
            m.sort = sort;
            m.sort_rows();
        }
    }

    pub fn confirm_managed_change(&mut self, index: usize, target: Option<String>) {
        let Some(m) = &self.property_manager else { return };
        let Some(field) = m.field else { return };
        let overlap = match &target {
            Some(to) if field.kind == Kind::List => self.properties.overlap(field, &m.rows[index].label, to),
            _ => 0,
        };
        self.manage(Action::Confirm { index, target, overlap });
    }

    pub fn submit_managed(&mut self) {
        if let Err(e) = self.apply_managed()
            && let Some(m) = &mut self.property_manager
        {
            m.error = Some(e.to_string());
        }
    }

    fn apply_managed(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let Some(m) = &self.property_manager else { return Ok(()) };
        let action = m.action.clone();
        let input = m.input.text.trim();
        if let Action::NewField(kind) = action {
            let field = self.properties.define(None, input, kind)?;
            self.select_managed_field(field);
            return Ok(());
        }
        let Some(field) = m.field else { return Ok(()) };
        match action {
            Action::RenameField => {
                self.properties.define(Some(field), input, field.kind)?;
            }
            Action::DeleteField => {
                self.delete_definition(field)?;
                if let Some(first) = self.properties.definitions.first() {
                    self.select_managed_field(first.field);
                } else if let Some(m) = &mut self.property_manager {
                    m.field = None;
                    m.rows.clear();
                    self.manage(Action::Idle);
                }
                return Ok(());
            }
            Action::ChangeType(kind) => {
                self.change_property_type(field, kind)?;
                return Ok(());
            }
            Action::NewValue => self.properties.add_value(field, input)?,
            Action::Rename(index) => {
                let target = field.normalize(input)?;
                let old = &m.rows[index].label;
                if target == *old {
                    self.manage(Action::Idle);
                    return Ok(());
                }
                if !field.vocabulary() {
                    self.confirm_managed_change(index, Some(target));
                    return Ok(());
                }
                if let Some(id) = self.properties.value_id(field, &target)
                    && Some(id) != self.properties.value_id(field, old)
                {
                    let label = self.properties.value_label(field, id).ok_or("Unknown destination value.")?;
                    self.confirm_managed_change(index, Some(label.to_owned()));
                    return Ok(());
                }
                self.edit_managed_value(field, index, Some(&target), false)?;
            }
            Action::Confirm { index, ref target, .. } => {
                self.edit_managed_value(field, index, target.as_deref(), field.vocabulary() && target.is_some())?
            }
            _ => return Ok(()),
        }
        self.properties_changed();
        if !matches!(action, Action::RenameField)
            && let Some(m) = &mut self.property_manager
        {
            m.search = TextEdit::new("");
        }
        self.select_managed_field(field);
        Ok(())
    }

    fn edit_managed_value(&mut self, field: Field, index: usize, target: Option<&str>, merge: bool) -> Result<(), Box<dyn std::error::Error>> {
        let row = &self.property_manager.as_ref().unwrap().rows[index];
        let old = row.label.clone();
        if field.vocabulary() {
            if target.is_none() && !row.views.is_empty() {
                return Err("Remove exact filters using this value first, or merge it instead.".into());
            }
            // prefs.json and SQLite cannot share a transaction. Persist IDs *before* the
            // edit, or abort. If interrupted afterwards, resolving IDs (and redirects)
            // on launch repairs any stale labels, even for previously literal filters.
            self.checkpoint_property_views()?;
        }
        self.properties.edit_value(field, &old, target, merge)?;
        if field.vocabulary() {
            self.resolve_property_filters(true);
            self.save_views();
        }
        for i in 0..self.albums.len() {
            self.attach_properties(i);
        }
        Ok(())
    }

    /// Describes a type change for its confirmation.
    fn plan_type(&self, field: Field, kind: Kind) -> Result<String, String> {
        if kind == field.kind {
            return Ok(String::new());
        }
        let plan = self.properties.plan_kind(field, kind)?;
        let blocked = retype_views(&mut self.views.clone(), Field { kind, ..field });
        if !blocked.is_empty() {
            let names = blocked.iter().map(|n| format!("“{n}”")).collect::<Vec<_>>().join(", ");
            return Err(format!("{names} filters, sorts or groups by this property in a way the new type doesn’t support. Change that first."));
        }
        let mut notes = vec!["Albums keep their values, and saved views keep working.".to_owned()];
        if let Some((from, to)) = plan.respelled.first() {
            notes.push(format!("Values are rewritten to match the type, such as “{}” to “{}”.", excerpt(from), excerpt(to)));
        }
        match plan.dropped.as_slice() {
            [] => {}
            [one] => notes.push(format!("The unused value “{one}” will be removed.")),
            many => notes.push(format!("{} unused values will be removed.", many.len())),
        }
        Ok(notes.join(" "))
    }

    fn change_property_type(&mut self, field: Field, kind: Kind) -> Result<(), Box<dyn std::error::Error>> {
        if kind == field.kind {
            self.manage(Action::Idle);
            return Ok(());
        }
        self.plan_type(field, kind)?;
        // As for renames: views must be writable first. The database has the final say on the
        // type, so a crash before the second save is repaired by `reconcile_property_types`.
        self.checkpoint_property_views()?;
        let field = self.properties.change_kind(field, kind)?;
        retype_views(&mut self.views, field);
        self.resolve_property_filters(true);
        self.save_views();
        for i in 0..self.albums.len() {
            self.attach_properties(i);
        }
        self.properties_changed();
        self.select_managed_field(field);
        Ok(())
    }

    /// Brings saved views in line with the types in the database.
    pub(super) fn reconcile_property_types(&mut self) {
        for d in &self.properties.definitions {
            retype_views(&mut self.views, d.field);
        }
    }
}

/// Points every reference to the property at its new type. Returns the views that use it in a
/// way the type doesn't support; a filter condition it can't express is left blank there.
fn retype_views(views: &mut Views, field: Field) -> Vec<String> {
    let retype = |p: &mut Property| {
        if matches!(p, Property::Custom(f) if f.id == field.id) {
            *p = Property::Custom(field);
        }
    };
    let rekey = |widths: &mut Widths| {
        *widths = std::mem::take(widths)
            .into_iter()
            .map(|(mut p, w)| {
                retype(&mut p);
                (p, w)
            })
            .collect();
    };
    views.page_columns.iter_mut().for_each(retype);
    rekey(&mut views.page_widths);
    let mut blocked = Vec::new();
    for view in &mut views.list {
        view.columns.iter_mut().for_each(retype);
        view.sorts.iter_mut().for_each(|s| retype(&mut s.property));
        view.group_by.iter_mut().for_each(|g| retype(&mut g.property));
        rekey(&mut view.widths);
        // Long writing has no useful order, so it isn't offered for sorting or grouping either.
        let property = Property::Custom(field);
        let ordered = view.sorts.iter().any(|s| s.property == property) || view.group_by.is_some_and(|g| g.property == property);
        if !retype_filter(&mut view.filter, field) || (ordered && field.kind == Kind::Notes) {
            blocked.push(view.name.clone());
        }
    }
    blocked
}

fn retype_filter(group: &mut Group, to: Field) -> bool {
    let mut kept = true;
    for node in &mut group.children {
        let c = match node {
            Node::Group(g) => {
                kept &= retype_filter(g, to);
                continue;
            }
            Node::Condition(c) => c,
        };
        let Property::Custom(from) = c.property else { continue };
        if from.id != to.id || from.kind == to.kind {
            continue;
        }
        // "Is" on one value and "has" on a list ask the same question.
        let op = match (c.op, to.kind == Kind::List) {
            (Operator::Is, true) => Operator::Has,
            (Operator::IsNot, true) => Operator::HasNot,
            (Operator::Has, false) => Operator::Is,
            (Operator::HasNot, false) => Operator::IsNot,
            (op, _) => op,
        };
        let mut next = Condition { property: Property::Custom(to), op, value: c.value.clone(), value_id: c.value_id };
        if !from.vocabulary() && let Ok(value) = from.normalize(&c.value) {
            next.value = value;
        }
        if !Operator::for_kind(to.kind).contains(&op) || next.is_invalid() {
            kept = false;
            next = Condition::new(Property::Custom(to));
        }
        *c = next;
    }
    kept
}
