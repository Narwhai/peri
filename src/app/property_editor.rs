//! Editing an album's properties on its page, one cell at a time. The editor follows the
//! album (not its index) across scans.
use super::{AlbumId, App, Property, TextEdit};
use crate::properties::{Change, Definition, Field, Target, comparison_key};
use crate::query::property::Kind;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Edit {
    /// No cell is open.
    Idle,
    Add,
    /// Choosing which property the row is. Renaming one is the manager's job.
    Name(Field),
    Type(Field),
    Values(Field),
    Remove(Field),
}

pub struct PropertyEditor {
    pub album: AlbumId,
    pub edit: Edit,
    pub input: TextEdit,
    choices: BTreeMap<String, String>,
    pub selected: Option<usize>,
    /// Only a freshly created, still-empty field can change type.
    pub fresh: Option<Field>,
    pub error: Option<String>,
}

impl PropertyEditor {
    pub fn suggestions(&self) -> Vec<&str> {
        let needle = if self.input.anchor != self.input.focus { String::new() } else { comparison_key(&self.input.text) };
        self.choices.iter().filter(|(key, _)| key.contains(&needle)).take(8).map(|(_, v)| v.as_str()).collect()
    }
}

impl App {
    pub fn open_properties(&mut self, a: usize) {
        self.song_menu = None;
        self.close_panel();
        let Some(album) = self.albums.get(a).filter(|a| !a.unknown) else { return };
        if !self.properties.available() {
            self.error = Some("Album properties unavailable. Check library.db.".into());
            return;
        }
        self.property_editor = Some(PropertyEditor {
            album: album.id(),
            edit: Edit::Idle,
            input: TextEdit::new(""),
            choices: BTreeMap::new(),
            selected: None,
            fresh: None,
            error: None,
        });
    }

    /// Opens one cell of album `a`'s properties, keeping the state of a row just created.
    pub fn edit_album_property(&mut self, a: usize, edit: Edit) {
        let Some(id) = self.albums.get(a).map(|album| album.id()) else { return };
        match &self.property_editor {
            Some(e) if e.album == id => {
                // Moving between the type and value of a new row isn't leaving it.
                let same = matches!(edit, Edit::Type(f) | Edit::Values(f) if e.fresh == Some(f));
                if !same {
                    self.leave_property(e.edit);
                }
            }
            _ => self.open_properties(a),
        }
        self.edit_property(edit);
    }

    /// Closes the open cell for good, saving a value in it.
    pub fn close_property_editor(&mut self) {
        if let Some(edit) = self.property_editor.as_ref().map(|e| e.edit) {
            self.leave_property(edit);
        }
        self.property_editor = None;
        self.note_unsaved = None;
    }

    /// The open cell's text. Never fails: a field can outlive the editor by one event.
    pub fn property_input(&mut self) -> &mut TextEdit {
        match &mut self.property_editor {
            Some(e) => &mut e.input,
            None => &mut self.closed_input,
        }
    }

    pub(super) fn delete_definition(&mut self, field: Field) -> Result<(), String> {
        let p = Property::Custom(field);
        if self.views.page_columns.contains(&p) {
            return Err("Remove this column from album and artist pages first.".into());
        }
        if let Some(view) = self.views.list.iter().find(|v| v.uses(p)) {
            return Err(format!("This property is used in the view “{}”.", view.name));
        }
        self.checkpoint_property_views()?;
        self.properties.delete_unused(field).map_err(|e| e.to_string())?;
        // Hidden columns keep their manual widths until the definition is deleted.
        self.views.page_widths.remove(&p);
        for view in &mut self.views.list {
            view.widths.remove(&p);
        }
        self.save_views();
        Ok(())
    }

    pub fn edit_property(&mut self, edit: Edit) {
        let Some(editor) = &mut self.property_editor else { return };
        editor.error = None;
        editor.selected = None;
        // Switching between Type and Value on a new row must not discard a partially typed value.
        if matches!(edit, Edit::Type(f) | Edit::Values(f) if Some(f) == editor.fresh) {
            editor.input.focused = matches!(edit, Edit::Values(_));
            editor.edit = edit;
            return;
        }
        editor.fresh = None;
        editor.edit = edit;
        editor.choices.clear();
        let values = self.properties.values(&editor.album);
        let initial = match edit {
            Edit::Name(field) => self.properties.label(Property::Custom(field)),
            Edit::Values(field) => {
                let current = values.get(field);
                editor.choices = self.properties.choices(field);
                for v in current {
                    editor.choices.remove(&comparison_key(v));
                }
                if field.kind == Kind::List { "" } else { current.first().map_or("", String::as_str) }
            }
            _ => "",
        };
        editor.input = TextEdit::new(initial);
        // Typing replaces a short value, but carries on from the end of a note.
        let note = matches!(edit, Edit::Values(f) if f.kind == Kind::Notes);
        editor.input.anchor = if note { initial.len() } else { 0 };
        editor.input.focus = initial.len();
        editor.input.focused = matches!(edit, Edit::Name(_) | Edit::Values(_) | Edit::Add);
    }

    /// The same ordered, filtered list drives the dropdown and keyboard navigation.
    pub fn property_matches(&self) -> Vec<&Definition> {
        let Some(editor) = &self.property_editor else { return vec![] };
        // The current name starts selected: list everything until it's typed over.
        let untouched = editor.input.anchor != editor.input.focus;
        let needle = if untouched { String::new() } else { comparison_key(&editor.input.text) };
        let values = self.properties.values(&editor.album);
        self.properties
            .definitions
            .iter()
            .filter(|d| !values.fields().any(|field| field == d.field) && comparison_key(&d.name).contains(&needle))
            .collect()
    }

    pub fn named_property(&self, name: &str) -> Option<Field> {
        let key = comparison_key(name);
        self.properties.definitions.iter().find(|d| comparison_key(&d.name) == key).map(|d| d.field)
    }

    /// Accepts the highlighted or typed name for a new row, or for the row being changed.
    pub fn commit_property_name(&mut self, choose_type: bool) {
        let Some(editor) = &self.property_editor else { return };
        let from = match editor.edit {
            Edit::Add => None,
            Edit::Name(field) => Some(field),
            _ => return,
        };
        let highlighted = editor.selected.and_then(|i| self.property_matches().get(i).map(|d| d.field));
        if let Some(field) = highlighted.or_else(|| self.named_property(&editor.input.text)) {
            self.pick_property(field);
            return;
        }
        let name = editor.input.text.clone();
        if let Some(from) = from {
            self.reassign_property(from, Target::New(&name));
            return;
        }
        let Some(index) = self.albums.iter().position(|a| a.id() == editor.album) else { return };
        match self.properties.create(&name, Kind::Text, Some(&editor.album)) {
            Ok(field) => {
                self.sync_properties(index);
                self.edit_property(if choose_type { Edit::Type(field) } else { Edit::Values(field) });
                self.property_editor.as_mut().unwrap().fresh = Some(field);
            }
            Err(e) => self.property_editor.as_mut().unwrap().error = Some(e.to_string()),
        }
    }

    /// Uses a property from the catalog for the open row.
    pub fn pick_property(&mut self, field: Field) {
        let Some(editor) = &self.property_editor else { return };
        match editor.edit {
            Edit::Name(from) if from == field => self.edit_property(Edit::Idle),
            Edit::Name(from) => self.reassign_property(from, Target::Existing(field)),
            _ if self.properties.values(&editor.album).fields().any(|f| f == field) => self.edit_property(Edit::Values(field)),
            _ => self.add_property(field),
        }
    }

    /// Makes this album's row a different property. The old one is untouched elsewhere.
    fn reassign_property(&mut self, from: Field, target: Target<'_>) {
        let Some(editor) = &mut self.property_editor else { return };
        let Some(index) = self.albums.iter().position(|a| a.id() == editor.album) else { return };
        match self.properties.reassign(&editor.album, from, target) {
            Ok(field) => {
                self.sync_properties(index);
                let empty = self.albums[index].properties.get(field).is_empty();
                self.edit_property(if empty { Edit::Values(field) } else { Edit::Idle });
                if empty && matches!(target, Target::New(_)) {
                    self.property_editor.as_mut().unwrap().fresh = Some(field);
                }
            }
            Err(e) => editor.error = Some(e.to_string()),
        }
    }

    /// Saves a note as it's written, so a crash or a closed window costs at most a few words.
    /// The field and its undo history stay as they are.
    pub fn save_note(&mut self) {
        self.note_unsaved = None;
        let Some(editor) = &self.property_editor else { return };
        let Edit::Values(field) = editor.edit else { return };
        if field.kind != Kind::Notes {
            return;
        }
        let typed = editor.input.text.clone();
        let values = self.properties.values(&editor.album);
        let saved = values.get(field).first();
        let ok = match saved {
            Some(old) if typed.trim().is_empty() => self.update_property(field, Change::Remove(old)),
            None if typed.trim().is_empty() => return,
            Some(old) if field.normalize(&typed).is_ok_and(|new| new == *old) => return,
            _ => self.update_property(field, Change::Set(&typed)),
        };
        if ok && let Some(editor) = &mut self.property_editor {
            // Its type can't change any more.
            editor.fresh = None;
        }
    }

    /// The open field lost focus to something else. A typed value is saved, as Enter would; an
    /// unfinished property name isn't, so a half-typed word never becomes a property.
    pub fn leave_property(&mut self, edit: Edit) {
        let Some(editor) = &mut self.property_editor else { return };
        // Closing a field also takes its focus away.
        if editor.edit != edit {
            return;
        }
        editor.selected = None;
        match edit {
            Edit::Add | Edit::Name(_) => self.edit_property(Edit::Idle),
            Edit::Type(field) => {
                self.choose_initial_type(field.kind);
                self.leave_property(Edit::Values(field));
            }
            Edit::Values(field) => {
                if field.kind == Kind::Notes {
                    self.save_note();
                } else {
                    self.submit_property();
                }
                if self.property_editor.as_ref().is_some_and(|e| e.error.is_none() && e.edit == Edit::Values(field)) {
                    self.edit_property(Edit::Idle);
                }
            }
            Edit::Idle | Edit::Remove(_) => (),
        }
    }

    pub fn choose_initial_type(&mut self, kind: Kind) {
        let Some(editor) = &self.property_editor else { return };
        let Edit::Type(field) = editor.edit else { return };
        if editor.fresh != Some(field) {
            return;
        }
        if field.kind == kind || self.update_property(field, Change::InitialType(kind)) {
            let field = Field { kind, ..field };
            self.property_editor.as_mut().unwrap().fresh = Some(field);
            self.edit_property(Edit::Values(field));
        }
    }

    pub fn add_property(&mut self, field: Field) {
        if self.update_property(field, Change::AddRow) {
            self.edit_property(Edit::Values(field));
        }
    }

    pub fn remove_property(&mut self, field: Field) {
        if self.update_property(field, Change::RemoveRow) {
            self.edit_property(Edit::Idle);
        }
    }

    pub(super) fn properties_changed(&mut self) {
        self.column_fits.get_mut().clear();
        self.content_widths.get_mut().clear();
        self.refilter();
    }

    pub fn submit_property(&mut self) {
        let Some(editor) = &self.property_editor else { return };
        let Edit::Values(field) = editor.edit else { return };
        let typed = editor.input.text.trim();
        let choice = editor.selected.and_then(|i| editor.suggestions().get(i).copied());
        let value = choice.or_else(|| editor.choices.get(&comparison_key(typed)).map(String::as_str)).unwrap_or(typed).to_owned();
        let values = self.properties.values(&editor.album);
        let old = values.get(field).first().filter(|_| field.kind != Kind::List);
        match old {
            Some(old) if value.is_empty() => self.change_property(old, true),
            Some(old) if *old == value => self.edit_property(Edit::Idle),
            _ if value.is_empty() => self.edit_property(Edit::Idle),
            _ => self.change_property(&value, false),
        }
    }

    pub fn change_property(&mut self, value: &str, remove: bool) {
        let Some(Edit::Values(field)) = self.property_editor.as_ref().map(|e| e.edit) else { return };
        let change = if remove { Change::Remove(value) } else { Change::Set(value) };
        if self.update_property(field, change) {
            self.property_editor.as_mut().unwrap().fresh = None;
            self.edit_property(if field.kind == Kind::List { Edit::Values(field) } else { Edit::Idle });
        }
    }

    /// Removes one item from a list on album `a`, whichever cell is open. Text being typed stays.
    pub fn remove_list_item(&mut self, a: usize, field: Field, value: &str) {
        let Some(id) = self.albums.get(a).map(|album| album.id()) else { return };
        if self.property_editor.as_ref().is_none_or(|e| e.album != id) {
            self.open_properties(a);
        }
        if self.update_property(field, Change::Remove(value))
            && let Some(editor) = &mut self.property_editor
        {
            editor.error = None;
            if editor.edit == Edit::Values(field) {
                // It can be suggested again.
                editor.choices.insert(comparison_key(value), value.to_owned());
                editor.selected = None;
            }
        }
    }

    fn update_property(&mut self, field: Field, change: Change<'_>) -> bool {
        let Some(editor) = &mut self.property_editor else { return false };
        let Some(index) = self.albums.iter().position(|a| a.id() == editor.album) else { return false };
        match self.properties.change(&editor.album, field, change) {
            Err(e) => {
                editor.error = Some(e.to_string());
                false
            }
            Ok(_) => {
                self.sync_properties(index);
                true
            }
        }
    }

    fn sync_properties(&mut self, index: usize) {
        self.attach_properties(index);
        self.properties_changed();
    }

    pub(super) fn attach_properties(&mut self, index: usize) {
        let album = &mut self.albums[index];
        let values = self.properties.values(&album.id());
        for &i in &album.tracks {
            self.tracks[i].album_properties = values.clone();
        }
        album.properties = values;
    }
}
