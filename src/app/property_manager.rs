//! Library-wide property maintenance. Build usage once per selection/change; drawing the
//! dialog and filtering its rows never touch SQLite or walk the music library.
use super::property_editor::Edit;
use super::{AlbumId, App, HashMap, HashSet, Property, TextEdit};
use crate::properties::{Field, Properties, comparison_key};
use crate::query::filter::{Group, Node};
use crate::query::property::Kind;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Idle,
    NewField(Kind),
    RenameField,
    DeleteField,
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
    return_to: Option<AlbumId>,
    draft: Option<(Edit, TextEdit)>,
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
fn exact_keys(group: &Group, field: Field, keys: &mut HashSet<String>) {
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
        let editor = self.property_editor.take();
        let active = editor.as_ref().and_then(|e| match e.edit {
            Edit::Values(f) | Edit::Type(f) | Edit::Rename(f) => Some(f),
            _ => None,
        });
        let return_to = editor.as_ref().map(|e| e.album.clone());
        // Keep unfinished input, not stale suggestions or the old spelling of an assigned label.
        let draft = editor.and_then(|e| match e.edit {
            Edit::Add => Some((Edit::Add, e.input)),
            Edit::Values(f) | Edit::Type(f) => {
                let values = self.properties.values(&e.album);
                let original = if f.kind == Kind::List { "" } else { values.get(f).first().map_or("", String::as_str) };
                (e.input.text != original).then_some((Edit::Values(f), e.input))
            }
            _ => None,
        });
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
            return_to,
            draft,
        });
        if let Some(field) = active.or_else(|| self.properties.definitions.first().map(|d| d.field)) {
            self.select_managed_field(field);
        }
    }

    pub fn close_property_manager(&mut self) {
        let Some(m) = self.property_manager.take() else { return };
        if let Some(id) = m.return_to
            && let Some(a) = self.albums.iter().position(|a| a.id() == id)
        {
            self.open_properties(a);
            if let Some((edit, input)) = m.draft {
                self.edit_property(edit);
                if let Some(e) = &mut self.property_editor {
                    e.input = input;
                }
            }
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
        let Some(m) = &mut self.property_manager else { return };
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
}
