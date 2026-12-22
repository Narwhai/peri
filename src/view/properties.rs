//! The album page's Properties: every row edits in place, one cell at a time. Clicking a name
//! changes which property the row is; the manager renames properties and changes their types.
use super::*;
use crate::app::property_editor::{Edit, PropertyEditor};
use crate::properties::{Field, TYPES};
use crate::query::property::{Kind, Property};
use rune::{Key, Tx};
use rune_kit::{Placement, TextArea, popover};

/// The columns hold their widths whether a cell is open or not, so nothing moves sideways.
const NAME: f32 = 120.0;
const REMOVE: f32 = 24.0;
const TYPE: f32 = 88.0;
const CELL_H: f32 = 24.0;
/// How much of a note shows at rest, and how tall its field grows before it scrolls.
const NOTE_LINES: usize = 8;
const NOTE_FIELD_LINES: usize = 16;

pub(super) fn start(s: &mut App, tx: &mut Tx, a: usize, edit: Edit) {
    s.edit_album_property(a, edit);
    let key = if matches!(edit, Edit::Type(_)) { "property-type" } else { "property-input" };
    tx.focus(key, true);
    tx.scroll_into_view(key);
}

/// An open type menu or removal question has no field to lose focus, so a click on the page
/// around it closes it.
pub(super) fn dismissible(s: &App, page: El) -> El {
    match s.property_editor.as_ref().map(|e| e.edit) {
        Some(edit @ Edit::Type(_)) => page.on_press(move |s: &mut App| s.leave_property(edit)),
        Some(Edit::Remove(_)) => page.on_press(|s: &mut App| s.edit_property(Edit::Idle)),
        _ => page,
    }
}

/// Keeps the same header and quick-add target even before the album has any properties.
pub(super) fn section(s: &App, a: usize, p: &Palette, kit: &Kit, layer: &mut Vec<El>) -> El {
    let album = &s.albums()[a];
    let editor = s.property_editor.as_ref().filter(|e| e.album == album.id());
    let manage = el()
        .key("manage-properties")
        .size(22.0, 22.0)
        .center()
        .radius(4.0)
        .hover(p.ui.alpha(0.5))
        .cursor(Cursor::Pointer)
        .role("button")
        .focusable(true)
        .label("Manage properties")
        .help("Manage properties")
        .on_press(App::open_property_manager)
        .child(icon(&icons::SETTINGS, 14.0).color(p.tx3));
    let header =
        row().gap(3.0).center_y().h(22.0).child(text("Properties").key("page-properties-title").font(GROUP).color(p.tx)).child(manage);
    let adding = editor.filter(|e| e.edit == Edit::Add);
    // The draft row takes the button's place, at the same height.
    let last = match adding {
        Some(e) => add_row(s, e, p, kit),
        None => row().child(
            row()
                .key("page-add-property")
                .h(CELL_H)
                .px(8.0)
                .gap(5.0)
                .center_y()
                .radius(4.0)
                .fill(p.ui.alpha(0.4))
                .hover(p.ui.alpha(0.5))
                .cursor(Cursor::Pointer)
                .role("button")
                .focusable(true)
                .preserve_focus_on_press(true)
                .label("Add Property")
                .on_press(move |s: &mut App, tx: &mut Tx| start(s, tx, a, Edit::Add))
                .child(icon(&icons::PLUS, 12.0).color(p.accent))
                .child(text("Add Property").font(SMALL).color(p.tx2)),
        ),
    };
    let menu = editor.filter(|e| e.error.is_none()).and_then(|e| match e.edit {
        Edit::Add | Edit::Name(_) => name_menu(s, e, p, kit),
        Edit::Type(f) => Some(type_menu(e, f, p, kit)),
        Edit::Values(_) => value_menu(e, p, kit),
        Edit::Idle | Edit::Remove(_) => None,
    });
    // Above the page: in it, the credits and songs below would show through and take the clicks.
    layer.extend(menu);
    col()
        .key("page-property-section")
        .gap(4.0)
        .child(header)
        .children(album.properties.fields().map(|f| property_row(s, a, editor, f, p, kit)))
        .child(last)
        .children(
            editor.and_then(|e| e.error.as_ref()).map(|e| text(e.clone()).key("property-error").role("alert").font(SMALL).color(p.red).wrap()),
        )
}

fn property_row(s: &App, a: usize, editor: Option<&PropertyEditor>, f: Field, p: &Palette, kit: &Kit) -> El {
    let values = s.albums()[a].properties.get(f);
    let name = s.properties.label(Property::Custom(f));
    let editor = editor.filter(|e| matches!(e.edit, Edit::Name(x) | Edit::Type(x) | Edit::Values(x) | Edit::Remove(x) if x == f));
    let edit = editor.map(|e| e.edit);
    let label = match editor {
        Some(e) if e.edit == Edit::Name(f) => row().w(NAME).child(text_field(e, "Property name", None, kit)),
        _ => row()
            .key(format!("property-name-{}", f.id))
            .w(NAME)
            .min_h(CELL_H)
            .pr(4.0)
            .center_y()
            .radius(4.0)
            .hover(p.ui.alpha(0.45))
            .cursor(Cursor::Text)
            .role("button")
            .focusable(true)
            .label(format!("Change {name} to another property on this album"))
            .help(format!("{name} · {}", f.type_label()))
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut App, tx: &mut Tx| start(s, tx, a, Edit::Name(f)))
            .child(text(name.to_owned()).font(SMALL).color(p.tx3).wrap().shrink()),
    };
    // A property made a moment ago can still take another type.
    let kind = editor.filter(|e| e.fresh == Some(f)).map(|_| type_cell(f.type_label(), p).on_press(move |s: &mut App, tx: &mut Tx| start(s, tx, a, Edit::Type(f))));
    // The line keeps its key as chips and the type come and go around the field: moving a
    // focused element in the tree counts as leaving it.
    let line = row().key(format!("property-line-{}", f.id)).w_full().center_y();
    let value = match editor {
        Some(e) if e.edit == Edit::Values(f) => {
            // Where the closed cell shows them, so opening it only adds the field below.
            let chips = (f.kind == Kind::List && !values.is_empty())
                .then(|| row().min_h(CELL_H).px(4.0).center_y().child(chips(a, f, values, p).grow(1.0).shrink().min_w(0.0)));
            let placeholder = if f.kind == Kind::List { "Add a value…" } else { f.kind.placeholder() };
            col().gap(4.0).children(chips).child(line.child(if f.kind == Kind::Notes { note_field(e, f, kind, kit) } else { text_field(e, placeholder, kind, kit) }))
        }
        _ => {
            let typed = editor.filter(|e| matches!(e.edit, Edit::Type(_)) && !e.input.text.is_empty()).map(|e| e.input.text.as_str());
            col().gap(4.0).child(line.child(value_cell(a, f, name, typed, values, p).grow(1.0).shrink().min_w(0.0)).children(kind))
        }
    };
    let empty = values.is_empty();
    let remove = toolbar::small_icon_button(format!("property-drop-{}", f.id), &icons::TRASH, "Remove from this album", p)
        .role("button")
        .focusable(true)
        .preserve_focus_on_press(true)
        .group_opacity(if edit.is_some() { 1.0 } else { 0.0 }, 1.0)
        .on_press(move |s: &mut App| {
            s.edit_album_property(a, Edit::Remove(f));
            if empty {
                s.remove_property(f);
            }
        });
    let line = row().gap(8.0).items_start().child(label).child(value.grow(1.0).shrink().min_w(0.0)).child(remove);
    let confirm = (edit == Some(Edit::Remove(f))).then(|| {
        let button = |key: &'static str, label: &'static str, ink| {
            text(label)
                .key(key)
                .font(SMALL)
                .color(ink)
                .px(6.0)
                .py(4.0)
                .radius(4.0)
                .hover(p.ui.alpha(0.5))
                .cursor(Cursor::Pointer)
                .role("button")
                .focusable(true)
        };
        row()
            .center_y()
            .gap(4.0)
            .px(4.0)
            .child(text(format!("Remove {name} and its values from this album?")).font(SMALL).color(p.tx).wrap().grow(1.0).shrink())
            .child(button("property-cancel", "Cancel", p.tx2).on_press(|s: &mut App| s.edit_property(Edit::Idle)))
            .child(button("property-confirm", "Remove", p.red).on_press(move |s: &mut App| s.remove_property(f)))
    });
    col().key(format!("property-row-{}", f.id)).w_full().hover_group().child(line).children(confirm)
}

/// A value at rest: chips for a list, plain text otherwise. Pressing it anywhere edits it.
fn value_cell(a: usize, f: Field, name: &str, typed: Option<&str>, values: &[String], p: &Palette) -> El {
    let key = format!("fact-property-{}", f.id);
    let shown = if let Some(typed) = typed {
        text(typed.to_owned()).font(SMALL).color(p.tx).wrap()
    } else if values.is_empty() {
        text("Empty").key(key).font(SMALL).color(p.tx3)
    } else if f.kind == Kind::Notes {
        // Opening it shows the rest.
        text(values[0].clone()).key(key).font(BODY).color(p.tx).max_lines(NOTE_LINES).py(3.0)
    } else if f.kind == Kind::List {
        chips(a, f, values, p).key(key)
    } else {
        text(values[0].clone()).key(key).font(SMALL).color(p.tx).wrap()
    };
    let said = if values.is_empty() { "empty".to_owned() } else { values.join(", ") };
    row()
        .key(format!("property-value-{}", f.id))
        .min_h(CELL_H)
        .px(4.0)
        .center_y()
        .radius(4.0)
        .hover(p.ui.alpha(0.3))
        .cursor(Cursor::Text)
        .role("button")
        .focusable(true)
        .label(format!("Edit {name}: {said}"))
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut App, tx: &mut Tx| start(s, tx, a, Edit::Values(f)))
        .child(shown.shrink().min_w(0.0))
}

fn advance(s: &mut App, tx: &mut Tx, choose_type: bool) {
    s.commit_property_name(choose_type);
    let key = match s.property_editor.as_ref().map(|e| e.edit) {
        Some(Edit::Type(_)) => "property-type",
        Some(Edit::Idle) | None => return,
        _ => "property-input",
    };
    tx.focus(key, true);
    tx.scroll_into_view(key);
}

/// The new row: a name, then its type and value once the name is accepted.
fn add_row(s: &App, editor: &PropertyEditor, p: &Palette, kit: &Kit) -> El {
    let highlighted = editor.selected.and_then(|i| s.property_matches().get(i).map(|d| d.field));
    let kind = match highlighted.or_else(|| s.named_property(&editor.input.text)) {
        Some(field) => text(field.type_label()).font(SMALL).color(p.tx3).w(TYPE).px(6.0),
        None => type_cell("Text", p).on_press(|s: &mut App, tx: &mut Tx| advance(s, tx, true)),
    };
    row()
        .key("add-row")
        .gap(8.0)
        .center_y()
        .child(row().w(NAME).child(text_field(editor, "Property name", None, kit)))
        .child(
            row()
                .key("property-next-value")
                .grow(1.0)
                .h(CELL_H)
                .px(4.0)
                .center_y()
                .radius(4.0)
                .hover(p.ui.alpha(0.45))
                .cursor(Cursor::Text)
                .preserve_focus_on_press(true)
                .on_press(|s: &mut App, tx: &mut Tx| advance(s, tx, false))
                .child(text("Empty").font(SMALL).color(p.tx3)),
        )
        .child(kind)
        .child(el().w(REMOVE))
}

pub(super) fn menu(rows: El, anchor: &str, width: f32, kit: &Kit) -> El {
    let body = col().key("property-menu").preserve_focus_on_press(true).w(width).max_h(228.0).min_h(0.0).padding(4.0).child(popover::fit_scroll(rows));
    popover::anchored(kit, popover::raised(kit, body, 8.0), anchor, Placement::BottomStart, 4.0)
}

pub(super) fn option(key: String, label: &str, selected: bool, p: &Palette) -> El {
    let mut item = row()
        .key(key)
        .grow(1.0)
        .shrink()
        .gap(8.0)
        .h(30.0)
        .px(8.0)
        .radius(4.0)
        .center_y()
        .role("option")
        .label(label.to_owned())
        .cursor(Cursor::Pointer)
        .hover(p.ui.alpha(0.5))
        .child(text(label.to_owned()).font(TITLE).color(p.tx).truncate().shrink().grow(1.0));
    if selected {
        item = item.fill(p.selected.alpha(0.14));
    }
    item
}

/// The catalog, for a new row or for the property an existing row becomes.
fn name_menu(s: &App, editor: &PropertyEditor, p: &Palette, kit: &Kit) -> Option<El> {
    let matches = s.property_matches();
    let typed = editor.input.text.trim();
    let mut rows = col().w_full();
    let create = !typed.is_empty() && s.named_property(typed).is_none();
    if matches.is_empty() && !create {
        return None;
    }
    if create {
        let hint = match editor.edit {
            Edit::Name(from) => from.type_label(),
            _ => "Tab for type",
        };
        rows = rows.child(
            option("property-create".into(), &format!("+  Create “{typed}”"), editor.selected.is_none(), p)
                .child(text(hint).font(SMALL).color(p.tx3))
                .on_press(|s: &mut App, tx: &mut Tx| {
                    if let Some(e) = &mut s.property_editor {
                        e.selected = None;
                    }
                    advance(s, tx, false);
                }),
        );
    }
    for (i, d) in matches.into_iter().enumerate() {
        let f = d.field;
        let pick = option(format!("property-{}", f.id), &d.name, editor.selected == Some(i), p)
            .child(text(f.type_label()).font(SMALL).color(p.tx3))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.pick_property(f);
                if matches!(s.property_editor.as_ref().map(|e| e.edit), Some(Edit::Values(_))) {
                    tx.focus("property-input", true);
                }
            });
        rows = rows.child(
            row().gap(4.0).center_y().child(pick).child(
                row()
                    .key(format!("property-manage-{}", f.id))
                    .size(24.0, 24.0)
                    .center()
                    .radius(4.0)
                    .hover(p.ui.alpha(0.6))
                    .cursor(Cursor::Pointer)
                    .role("button")
                    .label(format!("Manage {}", d.name))
                    .help("Rename, change type or delete")
                    .on_press(move |s: &mut App| s.manage_property(f))
                    .child(text("⋯").font(HEADING).color(p.tx2)),
            ),
        );
    }
    Some(menu(rows, "property-input", 264.0, kit))
}

fn value_menu(editor: &PropertyEditor, p: &Palette, kit: &Kit) -> Option<El> {
    let options = editor.suggestions();
    if options.is_empty() {
        return None;
    }
    let rows = col().w_full().children(options.into_iter().enumerate().map(|(i, v)| {
        let value = v.to_owned();
        option(format!("property-choice-{i}"), v, editor.selected == Some(i), p).on_press(move |s: &mut App| s.change_property(&value, false))
    }));
    Some(menu(rows, "property-input", 220.0, kit))
}

fn type_cell(label: &'static str, p: &Palette) -> El {
    row()
        .key("property-type")
        .w(TYPE)
        .h(CELL_H - 6.0)
        .px(6.0)
        .radius(4.0)
        .center_y()
        .fill(p.ui.alpha(0.3))
        .cursor(Cursor::Pointer)
        .hover(p.ui.alpha(0.5))
        .role("button")
        .focusable(true)
        .preserve_focus_on_press(true)
        .label(format!("Property type: {label}"))
        .on_key(|s: &mut App, ev, tx| {
            let Some(e) = &mut s.property_editor else { return false };
            let Edit::Type(field) = e.edit else { return false };
            let index = type_index(e, field);
            match ev.key {
                Key::Up => e.selected = Some((index + TYPES.len() - 1) % TYPES.len()),
                Key::Down => e.selected = Some((index + 1) % TYPES.len()),
                Key::Enter | Key::Tab | Key::Escape => {
                    s.choose_initial_type(if ev.key == Key::Escape { field.kind } else { TYPES[index].2 });
                    tx.focus("property-input", true);
                }
                _ => return false,
            }
            true
        })
        .child(text(label).font(SMALL).color(p.tx2).grow(1.0))
        .child(icon(&icons::EXPAND, 12.0).color(p.tx3))
}

fn type_index(e: &PropertyEditor, f: Field) -> usize {
    e.selected.unwrap_or_else(|| TYPES.iter().position(|t| t.2 == f.kind).unwrap())
}

fn type_menu(editor: &PropertyEditor, f: Field, p: &Palette, kit: &Kit) -> El {
    let selected = type_index(editor, f);
    let rows = col().w_full().children(TYPES.into_iter().enumerate().map(|(i, (id, label, kind))| {
        option(format!("property-kind/{id}"), label, selected == i, p).on_press(move |s: &mut App, tx: &mut Tx| {
            s.choose_initial_type(kind);
            tx.focus("property-input", true);
        })
    }));
    menu(rows, "property-type", 146.0, kit)
}

/// A note's field, as tall as what's in it. Enter starts a new line, so there's no key that
/// submits; it's saved while it's written, and Escape closes it without throwing anything away.
fn note_field(editor: &PropertyEditor, field: Field, trailing: Option<El>, kit: &Kit) -> El {
    let edit = Edit::Values(field);
    let area = TextArea::new(&editor.input).label("Note").placeholder(field.kind.placeholder()).width(None).auto_grow(3, NOTE_FIELD_LINES);
    let area = match trailing {
        Some(e) => area.trailing(e),
        None => area,
    };
    area.on_edit(App::property_input)
        .on_change(|s: &mut App, _| {
            if let Some(e) = &mut s.property_editor {
                e.error = None;
            }
            s.note_unsaved = Some(std::time::Instant::now());
        })
        .on_focus_change(move |s: &mut App, focused, _| {
            if !focused {
                s.leave_property(edit);
            }
        })
        .on_key(move |s: &mut App, ev, _| {
            if s.property_editor.as_ref().is_none_or(|e| e.input.preedit().is_some()) {
                return false;
            }
            match ev.key {
                Key::Escape => s.leave_property(edit),
                Key::Enter if ev.mods.ctrl || ev.mods.cmd => s.leave_property(edit),
                // Rune's own Enter submits, as in a chat, and leaves new lines to Shift+Enter.
                Key::Enter => {
                    let new_line = rune::KeyEvent { key: Key::Enter, mods: rune::Mods { shift: true, ..Default::default() } };
                    s.property_input().key(&new_line, None);
                    s.note_unsaved = Some(std::time::Instant::now());
                }
                _ => return false,
            }
            true
        })
        .build(kit)
        .key("property-input")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
}

/// The open cell's field. Enter and Tab accept, Escape cancels, and leaving it saves a value.
fn text_field(editor: &PropertyEditor, placeholder: &'static str, trailing: Option<El>, kit: &Kit) -> El {
    let edit = editor.edit;
    let naming = matches!(edit, Edit::Add | Edit::Name(_));
    let field = TextInput::new(&editor.input);
    let field = match trailing {
        Some(e) => field.trailing(e),
        None => field,
    };
    field
        .label(placeholder)
        .placeholder(placeholder)
        .width(None)
        .height(CELL_H)
        .text_style(SMALL)
        .on_edit(App::property_input)
        .on_change(|s: &mut App, _| {
            if let Some(e) = &mut s.property_editor {
                e.selected = None;
                e.error = None;
            }
        })
        .on_focus_change(move |s: &mut App, focused, _| {
            if !focused {
                s.leave_property(edit);
            }
        })
        .on_key(move |s: &mut App, ev, tx| {
            let Some(e) = &s.property_editor else { return false };
            if e.input.preedit().is_some() {
                return false;
            }
            match ev.key {
                Key::Escape => s.edit_property(Edit::Idle),
                Key::Tab if naming && !ev.mods.shift => advance(s, tx, true),
                Key::Up | Key::Down => {
                    let names = naming.then(|| s.property_matches());
                    let len = names.as_ref().map_or_else(|| e.suggestions().len(), Vec::len);
                    if len == 0 {
                        return false;
                    }
                    let index = if ev.key == Key::Down {
                        e.selected.map_or(0, |i| (i + 1) % len)
                    } else {
                        e.selected.map_or(len - 1, |i| (i + len - 1) % len)
                    };
                    tx.scroll_into_view(match names {
                        Some(names) => format!("property-{}", names[index].field.id),
                        None => format!("property-choice-{index}"),
                    });
                    s.property_editor.as_mut().unwrap().selected = Some(index);
                }
                _ => return false,
            }
            true
        })
        .on_submit(move |s: &mut App, tx| if naming { advance(s, tx, false) } else { s.submit_property() })
        .build(kit)
        .key("property-input")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
}

/// A list's items, the same whether its cell is open or not. The × removes one; the rest of an
/// item belongs to the cell.
fn chips(a: usize, f: Field, values: &[String], p: &Palette) -> El {
    let (fill, ink) = p.list_chip();
    row().gap(4.0).flex_wrap().children(values.iter().enumerate().map(|(i, value)| {
        let label = format!("Remove {value}");
        let removed = value.clone();
        let remove = el()
            .key(format!("property-remove-{}-{i}", f.id))
            .size(16.0, 16.0)
            .center()
            .radius(3.0)
            .hover(p.selected.alpha(0.25))
            .hover_alone()
            .cursor(Cursor::Pointer)
            .role("button")
            .preserve_focus_on_press(true)
            .label(label.clone())
            .help(label)
            .on_press(move |s: &mut App| s.remove_list_item(a, f, &removed))
            .child(icon(&rune_kit::glyphs::CLOSE, 9.0).color(ink));
        row()
            .pl(7.0)
            .pr(3.0)
            .py(2.0)
            .gap(2.0)
            .radius(4.0)
            .center_y()
            .shrink()
            .min_w(0.0)
            .fill(fill)
            .preserve_focus_on_press(true)
            .child(text(value.clone()).key(format!("fact-property-{}-{i}", f.id)).font(SMALL).color(ink).wrap().shrink())
            .child(remove)
    }))
}
