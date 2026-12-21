//! The properties dialog follows the album (not its index) across scans.
use super::{AlbumId, App, Property, TextEdit};
use crate::properties::Field;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Edit {
    Values(Field),
    New { multiple: bool },
    Rename(Field),
}

pub struct PropertyEditor {
    pub album: AlbumId,
    pub edit: Edit,
    pub input: TextEdit,
    pub choices: BTreeMap<String, String>,
    pub error: Option<String>,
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
            edit: Edit::New { multiple: false },
            input: TextEdit::new(""),
            choices: BTreeMap::new(),
            error: None,
        });
        self.select_first_property();
    }

    fn select_first_property(&mut self) {
        self.edit_property(self.properties.definitions.first().map_or(Edit::New { multiple: false }, |d| Edit::Values(d.field)));
    }

    pub fn delete_unused_property(&mut self) {
        let Some(editor) = &mut self.property_editor else { return };
        let Edit::Rename(field) = editor.edit else { return };
        let p = Property::Custom(field);
        if self.views.page_columns.contains(&p) {
            editor.error = Some("Remove this column from album and artist pages first.".into());
            return;
        }
        if let Some(view) = self
            .views
            .list
            .iter()
            .find(|v| v.columns.contains(&p) || v.filter.uses(p) || v.sorts.iter().any(|s| s.property == p) || v.group_by.is_some_and(|g| g.property == p))
        {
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
                self.select_first_property();
            }
            Err(e) => editor.error = Some(e.to_string()),
        }
    }

    pub fn edit_property(&mut self, edit: Edit) {
        let Some(editor) = &mut self.property_editor else { return };
        editor.error = None;
        editor.edit = edit;
        editor.input = TextEdit::new(match edit {
            Edit::Rename(field) => self.properties.label(Property::Custom(field)),
            _ => "",
        });
        editor.input.focused = true;
        if let Edit::Values(field) = edit {
            editor.choices = self.properties.choices(field);
        }
    }

    fn properties_changed(&mut self) {
        // The measured widths depend on the property names as well as the cell contents.
        self.column_fits.get_mut().clear();
        self.refilter();
    }

    pub fn submit_property(&mut self) {
        let Some(editor) = &mut self.property_editor else { return };
        let (existing, multiple) = match editor.edit {
            Edit::Values(_) => {
                let value = editor.input.text.trim();
                let value = editor.choices.get(&value.to_lowercase()).cloned().unwrap_or_else(|| value.to_owned());
                self.change_property(&value, false);
                return;
            }
            Edit::New { multiple } => (None, multiple),
            Edit::Rename(field) => (Some(field), field.multiple),
        };
        match self.properties.define(existing, &editor.input.text, multiple) {
            Err(e) => editor.error = Some(e.to_string()),
            Ok(field) => {
                self.edit_property(Edit::Values(field));
                self.properties_changed();
            }
        }
    }

    pub fn change_property(&mut self, value: &str, remove: bool) {
        let Some(editor) = &mut self.property_editor else { return };
        let Edit::Values(field) = editor.edit else { return };
        let Some(album) = self.albums.iter_mut().find(|a| a.id() == editor.album) else { return };
        match self.properties.change(&editor.album, field, value, remove) {
            Err(e) => editor.error = Some(e.to_string()),
            Ok(values) => {
                for &i in &album.tracks {
                    self.tracks[i].album_properties = values.clone();
                }
                album.properties = values;
                editor.error = None;
                editor.choices = self.properties.choices(field);
                editor.input.clear();
                self.properties_changed();
            }
        }
    }
}
