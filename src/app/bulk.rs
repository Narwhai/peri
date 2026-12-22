//! Selecting albums in an album view, and changing one property on all of them at once.
//! Nothing is written before its preview: the form only ever builds a plan, and Apply writes
//! that plan.
use super::{AlbumId, App, HashSet, Mode, Page, Property, Row, TextEdit, Tx};
use crate::properties::{Applied, BulkEdit, BulkTarget, Field, RowChange, comparison_key};
use crate::query::property::Kind;

/// Albums by identity, so a search, filter or rescan doesn't change what's selected.
#[derive(Default)]
pub struct Selection {
    pub albums: HashSet<AlbumId>,
    /// The last album pressed, where a Shift-press ranges from. In a grouped view it can show
    /// in several sections.
    anchor: Option<(Option<usize>, AlbumId)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkMode {
    Set,
    RemoveItems,
    RemoveProperty,
}

/// Which field's dropdown shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Property,
    Value,
}

/// How the preview groups its rows, in this order: what's lost comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effect {
    Replace,
    Remove,
    Add,
    /// Left alone because it has a value and those are being kept.
    Kept,
    Same,
}

pub struct PreviewRow {
    pub effect: Effect,
    pub title: String,
    pub artist: String,
    pub change: RowChange,
}

pub struct Bulk {
    albums: Vec<AlbumId>,
    pub mode: BulkMode,
    pub name: TextEdit,
    pub field: Option<Field>,
    /// The typed name was accepted as a new property, of this type.
    pub creating: bool,
    pub new_kind: Kind,
    /// Items entered for a list. A single value stays in the field.
    pub values: Vec<String>,
    pub value: TextEdit,
    pub open: Option<Slot>,
    pub highlighted: Option<usize>,
    /// Fill in albums without a value and leave the others.
    pub keep: bool,
    pub preview: Vec<PreviewRow>,
    /// There's a change to preview. Until then the rows show what the albums have now.
    pub ready: bool,
    pub error: Option<String>,
    /// Bumped with the preview, so its list knows its rows changed.
    pub version: u64,
}

impl Bulk {
    pub fn count(&self) -> usize {
        self.albums.len()
    }

    pub fn tally(&self, effect: Effect) -> usize {
        self.preview.iter().filter(|r| r.effect == effect).count()
    }

    /// Albums that Apply would change.
    pub fn changes(&self) -> usize {
        self.preview.iter().filter(|r| r.change.changes()).count()
    }

    pub fn kind(&self) -> Option<Kind> {
        self.field.map(|f| f.kind).or(self.creating.then_some(self.new_kind))
    }

    /// What the form holds so far, the field's text included.
    fn entered(&self) -> Vec<String> {
        let typed = self.value.text.trim();
        let mut all = if self.kind() == Some(Kind::List) { self.values.clone() } else { Vec::new() };
        if !typed.is_empty() && !all.iter().any(|v| comparison_key(v) == comparison_key(typed)) {
            all.push(typed.to_owned());
        }
        all
    }
}

/// The last bulk change, as the selection bar reports it.
pub struct BulkDone {
    pub message: String,
    pub applied: Option<Applied>,
}

impl App {
    /// Whether the page shows albums that can be selected.
    pub fn can_select(&self) -> bool {
        self.page == Page::Library && self.mode() == Mode::Albums
    }

    pub fn start_selecting(&mut self) {
        if self.can_select() && self.selecting.is_none() {
            self.selecting = Some(Selection::default());
            self.selection_version += 1;
        }
    }

    pub fn stop_selecting(&mut self) {
        self.selecting = None;
        self.bulk = None;
        self.selection_version += 1;
    }

    pub fn clear_selection(&mut self) {
        if let Some(sel) = &mut self.selecting {
            *sel = Selection::default();
        }
        self.selection_version += 1;
    }

    pub fn is_selected(&self, a: usize) -> bool {
        self.selecting.as_ref().is_some_and(|sel| !sel.albums.is_empty() && self.albums.get(a).is_some_and(|album| sel.albums.contains(&album.id())))
    }

    /// Every album the view shows, collapsed groups included.
    pub fn select_all_albums(&mut self) {
        self.start_selecting();
        let Some(sel) = &mut self.selecting else { return };
        sel.albums.extend(self.shown_albums.iter().map(|&a| &self.albums[a]).filter(|a| !a.unknown).map(|a| a.id()));
        self.selection_version += 1;
    }

    /// A press on an album's card: opens it, unless albums are being selected or Ctrl or Shift
    /// is held.
    pub fn press_album(&mut self, a: usize, section: Option<usize>, tx: &mut Tx) {
        let mods = tx.mods();
        if self.can_select() && (self.selecting.is_some() || mods.ctrl || mods.cmd || mods.shift) {
            self.select_album(a, section, mods.shift);
        } else {
            self.show_album(a, tx);
        }
    }

    /// Selects or deselects album `a`, or with `range` every album from the last one pressed.
    pub fn select_album(&mut self, a: usize, section: Option<usize>, range: bool) {
        let Some(id) = self.albums.get(a).filter(|a| !a.unknown).map(|a| a.id()) else { return };
        self.start_selecting();
        let order = if range { self.albums_on_screen() } else { Vec::new() };
        let Some(sel) = &mut self.selecting else { return };
        let from = sel.anchor.as_ref().and_then(|(s, id)| order.iter().position(|&(section, a)| section == *s && self.albums[a].id() == *id));
        let to = order.iter().position(|&at| at == (section, a));
        if let (Some(from), Some(to)) = (from, to) {
            let between = &order[from.min(to)..=from.max(to)];
            sel.albums.extend(between.iter().map(|&(_, a)| &self.albums[a]).filter(|a| !a.unknown).map(|a| a.id()));
        } else if !sel.albums.remove(&id) {
            sel.albums.insert(id.clone());
        }
        sel.anchor = Some((section, id));
        self.selection_version += 1;
    }

    /// The albums in the order the list shows them, collapsed groups left out.
    fn albums_on_screen(&self) -> Vec<(Option<usize>, usize)> {
        let mut order = Vec::new();
        for row in &self.rows {
            match *row {
                Row::Album { album, section } => order.push((section, album)),
                Row::Grid { start, section } => order.extend(self.grid_albums(start, section).iter().map(|&a| (section, a))),
                Row::Header(_) | Row::Track { .. } => {}
            }
        }
        order
    }

    /// The selected albums, in library order.
    fn selected_albums(&self) -> Vec<usize> {
        if self.selecting.as_ref().is_none_or(|sel| sel.albums.is_empty()) {
            return Vec::new();
        }
        (0..self.albums.len()).filter(|&a| !self.albums[a].unknown && self.is_selected(a)).collect()
    }

    /// How many albums are selected, and how many of those the view doesn't show right now.
    pub fn selection_count(&self) -> (usize, usize) {
        let selected = self.selected_albums();
        let shown: HashSet<usize> = self.shown_albums.iter().copied().collect();
        (selected.len(), selected.iter().filter(|a| !shown.contains(a)).count())
    }

    pub fn open_bulk(&mut self) {
        if !self.properties.available() {
            self.error = Some("Album properties unavailable. Check library.db.".into());
            return;
        }
        let albums: Vec<AlbumId> = self.selected_albums().into_iter().map(|a| self.albums[a].id()).collect();
        if albums.is_empty() {
            return;
        }
        self.song_menu = None;
        self.close_panel();
        self.bulk_done = None;
        let mut name = TextEdit::new("");
        name.focused = true;
        self.bulk = Some(Bulk {
            albums,
            mode: BulkMode::Set,
            name,
            field: None,
            creating: false,
            new_kind: Kind::Text,
            values: Vec::new(),
            value: TextEdit::new(""),
            open: Some(Slot::Property),
            highlighted: None,
            keep: false,
            preview: Vec::new(),
            ready: false,
            error: None,
            version: 0,
        });
    }

    pub fn close_bulk(&mut self) {
        self.bulk = None;
    }

    pub fn bulk_name_input(&mut self) -> &mut TextEdit {
        match &mut self.bulk {
            Some(b) => &mut b.name,
            None => &mut self.closed_input,
        }
    }

    pub fn bulk_value_input(&mut self) -> &mut TextEdit {
        match &mut self.bulk {
            Some(b) => &mut b.value,
            None => &mut self.closed_input,
        }
    }

    pub fn set_bulk_mode(&mut self, mode: BulkMode) {
        let Some(b) = &mut self.bulk else { return };
        b.mode = mode;
        b.values.clear();
        b.value = TextEdit::new("");
        b.creating = false;
        // Keep the property where the mode offers it.
        if let Some(field) = b.field
            && !self.bulk_fields().contains(&field)
        {
            let b = self.bulk.as_mut().unwrap();
            b.field = None;
            b.name = TextEdit::new("");
        }
        self.refresh_bulk();
    }

    /// The properties the mode can work on. A note belongs to one album, so notes are only
    /// ever removed in bulk; and only what the albums have can be removed.
    fn bulk_fields(&self) -> Vec<Field> {
        let Some(b) = &self.bulk else { return Vec::new() };
        let present: HashSet<Field> = b.albums.iter().flat_map(|id| self.properties.values(id).fields().collect::<Vec<_>>()).collect();
        self.properties
            .definitions
            .iter()
            .map(|d| d.field)
            .filter(|f| match b.mode {
                BulkMode::Set => f.kind != Kind::Notes,
                BulkMode::RemoveItems => f.kind == Kind::List && present.contains(f),
                BulkMode::RemoveProperty => present.contains(f),
            })
            .collect()
    }

    pub fn bulk_property_matches(&self) -> Vec<(Field, String)> {
        let Some(b) = &self.bulk else { return Vec::new() };
        // A chosen name lists everything again until it's typed over.
        let needle = if b.field.is_some() { String::new() } else { comparison_key(&b.name.text) };
        self.bulk_fields()
            .into_iter()
            .map(|f| (f, self.properties.label(Property::Custom(f)).to_owned()))
            .filter(|(_, name)| comparison_key(name).contains(&needle))
            .collect()
    }

    /// Whether the typed name could become a new property.
    pub fn bulk_can_create(&self) -> bool {
        self.bulk.as_ref().is_some_and(|b| b.mode == BulkMode::Set && !b.name.text.trim().is_empty() && self.named_property(&b.name.text).is_none())
    }

    pub fn bulk_value_matches(&self) -> Vec<String> {
        let Some(b) = &self.bulk else { return Vec::new() };
        let Some(field) = b.field else { return Vec::new() };
        let needle = comparison_key(&b.value.text);
        let mut choices = self.properties.choices(field);
        if b.mode == BulkMode::RemoveItems {
            let present: HashSet<String> =
                b.albums.iter().flat_map(|id| self.properties.values(id).get(field).iter().map(|v| comparison_key(v)).collect::<Vec<_>>()).collect();
            choices.retain(|key, _| present.contains(key));
        }
        for v in &b.values {
            choices.remove(&comparison_key(v));
        }
        choices.into_iter().filter(|(key, _)| key.contains(&needle) && *key != needle).take(8).map(|(_, v)| v).collect()
    }

    /// The name was typed in. An exact match is chosen; anything else waits to be accepted.
    pub fn bulk_name_changed(&mut self) {
        let Some(b) = &self.bulk else { return };
        let field = self.named_property(&b.name.text).filter(|f| self.bulk_fields().contains(f));
        let b = self.bulk.as_mut().unwrap();
        if field != b.field || b.creating {
            b.values.clear();
            b.value = TextEdit::new("");
        }
        b.field = field;
        b.creating = false;
        b.highlighted = None;
        b.open = Some(Slot::Property);
        self.refresh_bulk();
    }

    pub fn pick_bulk_property(&mut self, field: Field) {
        let name = self.properties.label(Property::Custom(field)).to_owned();
        let Some(b) = &mut self.bulk else { return };
        if b.field != Some(field) {
            b.values.clear();
            b.value = TextEdit::new("");
        }
        b.name = TextEdit::new(name);
        b.field = Some(field);
        b.creating = false;
        b.open = None;
        b.highlighted = None;
        self.refresh_bulk();
    }

    pub fn create_bulk_property(&mut self) {
        if !self.bulk_can_create() {
            return;
        }
        let Some(b) = &mut self.bulk else { return };
        b.creating = true;
        b.open = None;
        b.highlighted = None;
        self.refresh_bulk();
    }

    /// Enter or Tab in the name field. True when there's a property to give a value to.
    pub fn accept_bulk_property(&mut self) -> bool {
        let Some(b) = &self.bulk else { return false };
        let picked = b.highlighted.and_then(|i| self.bulk_property_matches().get(i).map(|m| m.0)).or(b.field);
        match picked {
            Some(field) => self.pick_bulk_property(field),
            None => self.create_bulk_property(),
        }
        self.bulk.as_ref().is_some_and(|b| b.kind().is_some())
    }

    pub fn set_bulk_kind(&mut self, kind: Kind) {
        let Some(b) = &mut self.bulk else { return };
        b.new_kind = kind;
        b.values.clear();
        self.refresh_bulk();
    }

    /// Takes a value from the dropdown, or the typed one. True when a list is ready for another.
    pub fn accept_bulk_value(&mut self, picked: Option<String>) -> bool {
        let Some(b) = &mut self.bulk else { return false };
        let list = b.kind() == Some(Kind::List);
        let value = picked.unwrap_or_else(|| b.value.text.trim().to_owned());
        if value.is_empty() {
            return false;
        }
        b.highlighted = None;
        if list {
            if !b.values.iter().any(|v| comparison_key(v) == comparison_key(&value)) {
                b.values.push(value);
            }
            b.value = TextEdit::new("");
            b.value.focused = true;
        } else {
            b.value = TextEdit::new(value);
            b.open = None;
        }
        self.refresh_bulk();
        list
    }

    pub fn drop_bulk_value(&mut self, i: usize) {
        if let Some(b) = &mut self.bulk
            && i < b.values.len()
        {
            b.values.remove(i);
            self.refresh_bulk();
        }
    }

    pub fn set_bulk_keep(&mut self, keep: bool) {
        if let Some(b) = &mut self.bulk {
            b.keep = keep;
            self.refresh_bulk();
        }
    }

    /// Works the preview out again from the form.
    pub fn refresh_bulk(&mut self) {
        let Some(b) = &self.bulk else { return };
        let entered = b.entered();
        let target = match b.field {
            Some(field) => Some(BulkTarget::Existing(field)),
            None if b.creating => Some(BulkTarget::New(&b.name.text, b.new_kind)),
            None => None,
        };
        let edit = match b.mode {
            BulkMode::Set => BulkEdit::Set(&entered),
            BulkMode::RemoveItems => BulkEdit::RemoveItems(&entered),
            BulkMode::RemoveProperty => BulkEdit::RemoveProperty,
        };
        let ready = b.mode == BulkMode::RemoveProperty || !entered.is_empty();
        let plan = match target {
            Some(target) if ready => self.properties.plan_bulk(target, &b.albums, edit),
            // Removing nothing: each row as it is.
            Some(target @ BulkTarget::Existing(_)) => self.properties.plan_bulk(target, &b.albums, BulkEdit::RemoveItems(&[])),
            // A name that's taken or unusable is worth saying before there's a value.
            Some(target) => self.properties.plan_bulk(target, &[], BulkEdit::Set(&[])),
            None => Ok(Vec::new()),
        };
        let ready = ready && target.is_some();
        let (mode, keep) = (b.mode, b.keep);
        let mut preview = Vec::new();
        let mut error = None;
        match plan {
            Err(e) => error = Some(e.to_string()),
            Ok(plan) => {
                let library: super::HashMap<_, _> = self.albums.iter().map(|a| (a.id(), a)).collect();
                for mut change in plan {
                    let had = change.before.as_ref().is_some_and(|v| !v.is_empty());
                    let loses = change.before.iter().flatten().any(|v| !change.after.iter().flatten().any(|a| a == v));
                    let effect = match mode {
                        _ if !change.changes() => Effect::Same,
                        BulkMode::Set if loses && keep => {
                            change.after = change.before.clone();
                            Effect::Kept
                        }
                        BulkMode::Set if loses && had => Effect::Replace,
                        BulkMode::Set => Effect::Add,
                        BulkMode::RemoveItems | BulkMode::RemoveProperty => Effect::Remove,
                    };
                    let (title, artist) = match library.get(&change.album) {
                        Some(a) => (a.title.clone(), a.artist_name().to_owned()),
                        None => (change.album.stored_label(), String::new()),
                    };
                    preview.push(PreviewRow { effect, title, artist, change });
                }
                preview.sort_by_key(|r| r.effect);
            }
        }
        let b = self.bulk.as_mut().unwrap();
        b.preview = preview;
        b.ready = ready;
        b.error = error;
        b.version += 1;
    }

    /// Writes the previewed plan.
    pub fn apply_bulk(&mut self) {
        let Some(b) = &self.bulk else { return };
        let changes = b.changes();
        let target = match b.field {
            Some(field) => BulkTarget::Existing(field),
            None if b.creating => BulkTarget::New(b.name.text.trim(), b.new_kind),
            None => return,
        };
        if changes == 0 || b.error.is_some() {
            return;
        }
        let name = b.name.text.trim().to_owned();
        let plan: Vec<RowChange> = b.preview.iter().map(|r| r.change.clone()).collect();
        let entered = b.entered();
        let albums = if changes == 1 { "1 album".to_owned() } else { format!("{changes} albums") };
        let (mode, list) = (b.mode, b.kind() == Some(Kind::List));
        match self.properties.apply_bulk(target, &plan) {
            Ok(applied) => {
                // As saved: `summer` may have become the Summer that was there.
                let field = applied.field;
                let saved = |v: &String| {
                    let known = self.properties.value_id(field, v).and_then(|id| self.properties.value_label(field, id));
                    known.map(str::to_owned).or_else(|| field.normalize(v).ok()).unwrap_or_else(|| v.clone())
                };
                let entered = entered.iter().map(saved).collect::<Vec<_>>().join(", ");
                let message = match (mode, list) {
                    (BulkMode::Set, true) => format!("Added {entered} to {name} on {albums}"),
                    (BulkMode::Set, false) => format!("Set {name} to {entered} on {albums}"),
                    (BulkMode::RemoveItems, _) => format!("Removed {entered} from {name} on {albums}"),
                    (BulkMode::RemoveProperty, _) => format!("Removed {name} from {albums}"),
                };
                self.bulk = None;
                self.bulk_done = Some(BulkDone { message, applied: Some(applied) });
                self.properties_rewritten();
            }
            Err(e) => {
                // Show what's there now before trying again.
                self.refresh_bulk();
                self.bulk.as_mut().unwrap().error = Some(e.to_string());
            }
        }
    }

    pub fn undo_bulk(&mut self) {
        let Some(BulkDone { applied: Some(applied), message }) = self.bulk_done.take() else { return };
        let field = applied.field;
        let mut used = HashSet::new();
        for view in &self.views.list {
            super::property_manager::exact_keys(&view.filter, field, &mut used);
        }
        let message = match self.properties.undo_bulk(&applied, |label| used.contains(&comparison_key(label))) {
            Ok(()) => {
                if applied.created {
                    // Stays if a view or an album has started using it.
                    let _ = self.delete_definition(field);
                }
                self.properties_rewritten();
                format!("Undone: {}", message)
            }
            Err(e) => e.to_string(),
        };
        self.bulk_done = Some(BulkDone { message, applied: None });
    }

    fn properties_rewritten(&mut self) {
        for i in 0..self.albums.len() {
            self.attach_properties(i);
        }
        self.properties_changed();
    }
}
