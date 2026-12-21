//! The properties dialog follows the album (not its index) across scans.
use super::{AlbumId, App, Property, TextEdit};
use crate::properties::{Change, Field};
use crate::query::property::Kind;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Edit {
    Table,
    Add(Kind),
    Values(Field),
    Rename(Field),
    Remove(Field),
}

pub struct PropertyEditor {
    pub album: AlbumId,
    pub edit: Edit,
    pub input: TextEdit,
    choices: BTreeMap<String, String>,
    pub selected: Option<usize>,
    pub error: Option<String>,
}

impl PropertyEditor {
    pub fn suggestions(&self) -> Vec<&str> {
        let needle = if self.input.anchor != self.input.focus { String::new() } else { self.input.text.trim().to_lowercase() };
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
            edit: Edit::Table,
            input: TextEdit::new(""),
            choices: BTreeMap::new(),
            selected: None,
            error: None,
        });
    }

    pub fn delete_unused_property(&mut self) {
        let Some(editor) = &mut self.property_editor else { return };
        let Edit::Rename(field) = editor.edit else { return };
        let p = Property::Custom(field);
        if self.views.page_columns.contains(&p) {
            editor.error = Some("Remove this column from album and artist pages first.".into());
            return;
        }
        if let Some(view) = self.views.list.iter().find(|v| {
            v.columns.contains(&p) || v.filter.uses(p) || v.sorts.iter().any(|s| s.property == p) || v.group_by.is_some_and(|g| g.property == p)
        }) {
            editor.error = Some(format!("This property is used in the view “{}”.", view.name));
            return;
        }
        match self.properties.delete_unused(field) {
            Ok(()) => {
                // Hidden columns keep their manual widths until the definition is deleted.
                self.views.page_widths.remove(&p);
                for view in &mut self.views.list {
                    view.widths.remove(&p);
                }
                self.save_views();
                self.edit_property(Edit::Table);
            }
            Err(e) => editor.error = Some(e.to_string()),
        }
    }

    pub fn edit_property(&mut self, edit: Edit) {
        let Some(editor) = &mut self.property_editor else { return };
        editor.error = None;
        editor.selected = None;
        editor.edit = edit;
        editor.choices.clear();
        let values = self.properties.values(&editor.album);
        let initial = match edit {
            Edit::Rename(field) => self.properties.label(Property::Custom(field)),
            Edit::Values(field) => {
                let current = values.get(field);
                editor.choices = self.properties.choices(field);
                for v in current {
                    editor.choices.remove(&v.to_lowercase());
                }
                if field.kind == Kind::List { "" } else { current.first().map_or("", String::as_str) }
            }
            _ => "",
        };
        editor.input = TextEdit::new(initial);
        editor.input.anchor = 0;
        editor.input.focus = initial.len();
        editor.input.focused = matches!(edit, Edit::Rename(_) | Edit::Values(_) | Edit::Add(_));
    }

    pub fn add_property(&mut self, field: Field) {
        if self.update_property(field, Change::AddRow) {
            self.edit_property(Edit::Values(field));
        }
    }

    pub fn remove_property(&mut self, field: Field) {
        if self.update_property(field, Change::RemoveRow) {
            self.edit_property(Edit::Table);
        }
    }

    fn properties_changed(&mut self) {
        self.column_fits.get_mut().clear();
        self.refilter();
    }

    pub fn submit_property(&mut self) {
        let Some(editor) = &mut self.property_editor else { return };
        let typed = editor.input.text.trim();
        let (existing, kind) = match editor.edit {
            Edit::Table | Edit::Remove(_) => return,
            Edit::Values(field) => {
                let choice = editor.selected.and_then(|i| editor.suggestions().get(i).copied());
                let value = choice.or_else(|| editor.choices.get(&typed.to_lowercase()).map(String::as_str)).unwrap_or(typed).to_owned();
                if value.is_empty() && field.kind != Kind::List {
                    let values = self.properties.values(&editor.album);
                    if let Some(old) = values.get(field).first() {
                        self.change_property(old, true);
                    } else {
                        self.edit_property(Edit::Table);
                    }
                } else {
                    self.change_property(&value, false);
                }
                return;
            }
            Edit::Add(kind) => {
                if let Some(d) = self.properties.definitions.iter().find(|d| d.name.to_lowercase() == typed.to_lowercase()) {
                    self.add_property(d.field);
                    return;
                }
                (None, kind)
            }
            Edit::Rename(field) => (Some(field), field.kind),
        };
        match self.properties.define(existing, typed, kind) {
            Err(e) => editor.error = Some(e.to_string()),
            Ok(field) if existing.is_none() => self.add_property(field),
            Ok(_) => {
                self.edit_property(Edit::Table);
                self.properties_changed();
            }
        }
    }

    pub fn change_property(&mut self, value: &str, remove: bool) {
        let Some(Edit::Values(field)) = self.property_editor.as_ref().map(|e| e.edit) else { return };
        let change = if remove { Change::Remove(value) } else { Change::Set(value) };
        if self.update_property(field, change) {
            self.edit_property(if field.kind == Kind::List { Edit::Values(field) } else { Edit::Table });
        }
    }

    fn update_property(&mut self, field: Field, change: Change<'_>) -> bool {
        let Some(editor) = &mut self.property_editor else { return false };
        let Some(album) = self.albums.iter_mut().find(|a| a.id() == editor.album) else { return false };
        match self.properties.change(&editor.album, field, change) {
            Err(e) => {
                editor.error = Some(e.to_string());
                false
            }
            Ok(values) => {
                for &i in &album.tracks {
                    self.tracks[i].album_properties = values.clone();
                }
                album.properties = values;
                self.properties_changed();
                true
            }
        }
    }
}
