//! The album's property rows, in the order they were added. Only the selected cell
//! has a text editor. The shared catalog appears when adding or managing a property.
use super::*;
use crate::album::Album;
use crate::app::property_editor::{Edit, PropertyEditor};
use crate::properties::{Field, TYPES};
use crate::query::property::{Kind, Property};
use rune::{Key, ScrollSpec, Tx};
use rune_kit::{Dialog, Placement, popover};

const NAME: f32 = 158.0;
const TYPE: f32 = 86.0;

pub(super) fn dialog(s: &App, p: &Palette, kit: &Kit, layer: &mut Vec<El>, height: f32) {
    let Some(editor) = &s.property_editor else { return };
    if matches!(editor.edit, Edit::PageRename(_)) {
        return;
    }
    let body = match s.albums().iter().find(|a| a.id() == editor.album) {
        Some(album) => table(s, editor, album, p, kit, height),
        None => text("This album is no longer in the library.").font(BODY).color(p.tx2),
    };
    Dialog::new("properties", "Album properties")
        .open(true)
        .width(652.0)
        .fit()
        .on_close(|s: &mut App| s.property_editor = None)
        .child(body.px(16.0).pb(16.0))
        .build(kit, layer);
}

pub(super) fn start_add(s: &mut App, tx: &mut Tx) {
    s.edit_property(Edit::Add);
    tx.focus("property-input", true);
    tx.scroll_into_view_in("property-list", "add-row");
}

fn table(s: &App, editor: &PropertyEditor, album: &Album, p: &Palette, kit: &Kit, height: f32) -> El {
    let mut rows = col().key("property-list").w_full().max_h((height - 180.0).clamp(235.0, 470.0)).scroll(ScrollSpec { stick_bottom: false });
    if album.properties.fields().next().is_none() && !matches!(editor.edit, Edit::Add | Edit::Rename(_)) {
        rows = rows.child(toolbar::hint("No properties on this album yet.", p));
    } else {
        rows = rows.child(
            row()
                .gap(10.0)
                .px(8.0)
                .h(28.0)
                .center_y()
                .radius(4.0)
                .fill(p.ui.alpha(0.4))
                .child(text("Property").w(NAME).font(GROUP).color(p.tx2))
                .child(text("Type").w(TYPE).font(GROUP).color(p.tx2))
                .child(text("Value").font(GROUP).color(p.tx2)),
        );
        for f in album.properties.fields() {
            rows = rows.child(property_row(s, editor, album, f, p, kit));
        }
    }
    rows = match editor.edit {
        Edit::Add => rows.child(add_row(s, editor, p, kit)),
        // An unassigned definition can be managed in the draft row without adding it to the album.
        Edit::Rename(f) if !album.properties.fields().any(|field| field == f) => rows.child(
            row()
                .key("add-row")
                .gap(10.0)
                .px(8.0)
                .py(5.0)
                .center_y()
                .child(row().w(NAME).child(rename_input(editor, true, kit)))
                .child(text(f.type_label()).font(SMALL).color(p.tx3).w(TYPE))
                .child(
                    toolbar::menu_row("property-delete", &icons::TRASH, "Delete unused property", p)
                        .on_press(move |s: &mut App| {
                            // Even an unassigned definition may hold values the user added by hand.
                            if f.vocabulary() && !s.properties.choices(f).is_empty() {
                                s.open_property_manager();
                                s.manage(crate::app::property_manager::Action::DeleteField);
                            } else {
                                s.delete_unused_property();
                            }
                        }),
                )
                .child(cancel(p)),
        ),
        _ => rows.child(toolbar::menu_row("property-new", &icons::PLUS, "Add property", p).mt(6.0).on_press_tx(start_add)),
    };
    col()
        .gap(8.0)
        .w_full()
        .child(if matches!(editor.edit, Edit::Rename(_)) {
            text("Renames across the library").font(TITLE).color(p.tx2)
        } else {
            row().w_full().gap(8.0).center_y()
                .child(text(format!("{}  ·  {}", album.title, album.artist_name())).font(TITLE).color(p.tx2).truncate().grow(1.0).shrink())
                .child(toolbar::menu_row("manage-properties", &icons::SETTINGS, "Manage properties", p).on_press(App::open_property_manager))
        })
        .child(rows)
        .children(match editor.edit {
            Edit::Add if editor.error.is_none() => name_menu(s, editor, p, kit),
            Edit::Type(f) => Some(type_menu(editor, f, p, kit)),
            _ => None,
        })
        .children(editor.error.as_ref().map(|e| text(e.clone()).key("property-error").font(SMALL).color(p.red).wrap()))
}

fn cancel(p: &Palette) -> El {
    text("Cancel")
        .key("property-cancel")
        .font(TITLE)
        .color(p.tx2)
        .py(6.0)
        .px(8.0)
        .radius(4.0)
        .hover(p.ui.alpha(0.5))
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut App| s.edit_property(Edit::Table))
}

/// On the album page the label itself edits in place; the dialog uses the same interaction in its Property column.
pub(super) fn name_cell(s: &App, field: Field, page: Option<usize>, p: &Palette, kit: &Kit) -> El {
    let edit = if page.is_some() { Edit::PageRename(field) } else { Edit::Rename(field) };
    if let Some(e) = &s.property_editor
        && e.edit == edit
        && page.is_none_or(|a| s.albums()[a].id() == e.album)
    {
        return row().child(rename_input(e, false, kit));
    }
    let name = s.properties.label(Property::Custom(field));
    let label = text(name.to_owned());
    let label = if page.is_some() { label.font(SMALL).color(p.tx3).pt(2.0).wrap() } else { label.font(TITLE).color(p.tx).truncate() };
    let cell = if page.is_some() {
        row().key(format!("page-property-name-{}", field.id)).min_h(19.0)
    } else {
        row().key(format!("property-name-{}", field.id)).center_y().min_h(28.0)
    };
    cell.radius(4.0)
        .hover(p.ui.alpha(0.45))
        .cursor(Cursor::Text)
        .role("button")
        .focusable(true)
        .label(format!("Rename {name} across the library"))
        .help("Rename across the library")
        .on_press_tx(move |s: &mut App, tx| {
            if let Some(a) = page {
                s.open_properties(a);
            }
            s.edit_property(edit);
            tx.focus("property-input", true);
            tx.scroll_into_view("property-input");
        })
        .child(label.shrink())
}

fn rename_input(editor: &PropertyEditor, managing: bool, kit: &Kit) -> El {
    let edit = editor.edit;
    let page = matches!(edit, Edit::PageRename(_));
    let mut input = TextInput::new(&editor.input)
        .label("Rename across the library")
        .width(None)
        .on_edit(|s: &mut App| &mut s.property_editor.as_mut().expect("renaming property").input)
        .on_change(|s: &mut App, _| {
            if let Some(e) = &mut s.property_editor {
                e.error = None;
            }
        })
        .on_key(move |s: &mut App, ev, tx| {
            if s.property_editor.as_ref().is_none_or(|e| e.input.preedit().is_some()) {
                return false;
            }
            match ev.key {
                Key::Escape => s.end_property_rename(),
                Key::Tab if !ev.mods.shift => {
                    s.submit_property();
                    if let Edit::Rename(field) = edit
                        && !managing
                        && s.property_editor.as_ref().is_some_and(|e| e.edit == Edit::Table)
                    {
                        s.edit_property(Edit::Values(field));
                        tx.focus("property-input", true);
                    }
                }
                _ => return false,
            }
            true
        })
        .on_submit(|s: &mut App, _| s.submit_property());
    if !managing {
        input = input.on_blur(move |s: &mut App, _| {
            if s.property_editor.as_ref().is_some_and(|e| e.edit == edit) {
                s.submit_property();
            }
        });
    }
    if page {
        input = input.text_style(SMALL).height(19.0);
    }
    input.build(kit).key("property-input").grow(1.0).shrink()
}

fn property_row(s: &App, editor: &PropertyEditor, album: &Album, f: Field, p: &Palette, kit: &Kit) -> El {
    let active = editor.edit == Edit::Values(f);
    let values = album.properties.get(f);
    let name = s.properties.label(Property::Custom(f));
    let title = name_cell(s, f, None, p, kit).w(NAME);
    let mut cell = col().gap(6.0).grow(1.0).shrink();
    if active {
        if f.kind == Kind::List && !values.is_empty() {
            cell = cell.child(row().gap(4.0).flex_wrap().children(values.iter().enumerate().map(|(i, v)| chip(i, v, true, false, p))));
        }
        let (placeholder, action) = if f.kind == Kind::List { ("Add a value…", "Add") } else { (f.kind.placeholder(), "Set") };
        cell = cell.child(input(editor, placeholder, action, kit, p));
        let options = editor.suggestions();
        if !options.is_empty() {
            cell = cell.child(
                row().gap(4.0).flex_wrap().children(options.into_iter().enumerate().map(|(i, v)| chip(i, v, false, editor.selected == Some(i), p))),
            );
        }
    } else {
        let value = if editor.edit == Edit::Type(f) && !editor.input.text.is_empty() {
            editor.input.text.clone()
        } else if values.is_empty() {
            "Empty".to_owned()
        } else {
            values.join(", ")
        };
        cell = cell.child(
            row()
                .key(format!("property-value-{}", f.id))
                .w_full()
                .py(6.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .role("button")
                .focusable(true)
                .label(format!("{name}: {value}"))
                .hover(p.ui.alpha(0.45))
                .cursor(Cursor::Pointer)
                .on_press_tx(move |s: &mut App, tx| {
                    s.edit_property(Edit::Values(f));
                    tx.scroll_into_view_in("property-list", format!("property-row-{}", f.id));
                })
                .child(text(value).font(BODY).color(if values.is_empty() { p.tx3 } else { p.tx }).wrap().shrink()),
        );
    }
    let empty = values.is_empty();
    let remove = toolbar::small_icon_button(format!("property-drop-{}", f.id), &icons::TRASH, "Remove from this album", p)
        .on_press(move |s: &mut App| if empty { s.remove_property(f) } else { s.edit_property(Edit::Remove(f)) });
    let line = row()
        .gap(10.0)
        .px(8.0)
        .py(5.0)
        .center_y()
        .child(title)
        .child(if editor.fresh == Some(f) {
            type_cell(f.type_label(), p).on_press_tx(move |s: &mut App, tx| {
                s.edit_property(Edit::Type(f));
                tx.focus("property-type", true);
            })
        } else {
            text(f.type_label()).font(SMALL).color(p.tx3).w(TYPE)
        })
        .child(cell)
        .child(remove);
    let mut body = col().key(format!("property-row-{}", f.id)).w_full().child(line);
    if editor.edit == Edit::Remove(f) {
        body = body.child(
            row()
                .center_y()
                .gap(8.0)
                .px(8.0)
                .pb(6.0)
                .child(text(format!("Remove {name} and its values from this album? ")).font(BODY).color(p.tx).grow(1.0).shrink().wrap())
                .child(cancel(p))
                .child(
                    text("Remove")
                        .key("property-confirm")
                        .py(6.0)
                        .font(TITLE)
                        .color(p.red)
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut App| s.remove_property(f)),
                ),
        );
    }
    body.child(el().w_full().h(1.0).fill(p.ui.alpha(0.6)))
}

fn advance(s: &mut App, tx: &mut Tx, choose_type: bool) {
    s.commit_property_name(choose_type);
    let key = if matches!(s.property_editor.as_ref().map(|e| e.edit), Some(Edit::Type(_))) { "property-type" } else { "property-input" };
    tx.focus(key, true);
    tx.scroll_into_view_in("property-list", key);
}

fn add_row(s: &App, editor: &PropertyEditor, p: &Palette, kit: &Kit) -> El {
    let highlighted = editor.selected.and_then(|i| s.property_matches().get(i).map(|d| d.field));
    let kind = if let Some(field) = highlighted.or_else(|| s.named_property(&editor.input.text)) {
        text(field.type_label()).font(SMALL).color(p.tx3).w(TYPE)
    } else {
        type_cell("Text", p).on_press_tx(|s: &mut App, tx| advance(s, tx, true))
    };
    row()
        .key("add-row")
        .gap(10.0)
        .px(8.0)
        .py(5.0)
        .center_y()
        .child(row().w(NAME).child(text_field(editor, "Property name", kit)))
        .child(kind)
        .child(
            row()
                .key("property-next-value")
                .grow(1.0)
                .py(6.0)
                .px(6.0)
                .radius(4.0)
                .hover(p.ui.alpha(0.45))
                .cursor(Cursor::Pointer)
                .on_press_tx(|s: &mut App, tx| advance(s, tx, false))
                .child(text("Empty").font(BODY).color(p.tx3)),
        )
        .child(cancel(p))
}

fn menu(rows: El, anchor: &str, width: f32, kit: &Kit) -> El {
    let body = col().key("property-menu").w(width).max_h(228.0).min_h(0.0).padding(4.0).child(popover::fit_scroll(rows));
    popover::anchored(kit, popover::raised(kit, body, 8.0), anchor, Placement::BottomStart, 4.0)
}

fn option(key: String, label: &str, selected: bool, p: &Palette) -> El {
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

fn name_menu(s: &App, editor: &PropertyEditor, p: &Palette, kit: &Kit) -> Option<El> {
    let matches = s.property_matches();
    let typed = editor.input.text.trim();
    let mut rows = col().w_full();
    let create = !typed.is_empty() && s.named_property(typed).is_none();
    if matches.is_empty() && !create {
        return None;
    }
    if create {
        rows = rows.child(
            option("property-create".into(), &format!("+  Create “{typed}”"), editor.selected.is_none(), p)
                .child(text("Tab for type").font(SMALL).color(p.tx3))
                .on_press_tx(|s: &mut App, tx| {
                    if let Some(e) = &mut s.property_editor {
                        e.selected = None;
                    }
                    advance(s, tx, false);
                }),
        );
    }
    for (i, d) in matches.into_iter().enumerate() {
        let f = d.field;
        let add = option(format!("property-{}", f.id), &d.name, editor.selected == Some(i), p)
            .child(text(f.type_label()).font(SMALL).color(p.tx3))
            .on_press_tx(move |s: &mut App, tx| {
                s.add_property(f);
                tx.focus("property-input", true);
                tx.scroll_into_view_in("property-list", "property-input");
            });
        rows = rows.child(
            row().gap(4.0).center_y().child(add).child(
                row()
                    .key(format!("property-manage-{}", f.id))
                    .size(24.0, 24.0)
                    .center()
                    .radius(4.0)
                    .hover(p.ui.alpha(0.6))
                    .cursor(Cursor::Pointer)
                    .role("button")
                    .focusable(true)
                    .label(format!("Manage {}", d.name))
                    .help("Rename or delete property")
                    .on_press_tx(move |s: &mut App, tx| {
                        s.edit_property(Edit::Rename(f));
                        tx.focus("property-input", true);
                        tx.scroll_into_view_in("property-list", "add-row");
                    })
                    .child(text("⋯").font(HEADING).color(p.tx2)),
            ),
        );
    }
    Some(menu(rows, "property-input", 264.0, kit))
}

fn type_cell(label: &'static str, p: &Palette) -> El {
    row()
        .key("property-type")
        .w(TYPE)
        .h(30.0)
        .radius(4.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .hover(p.ui.alpha(0.5))
        .role("button")
        .focusable(true)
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
        option(format!("property-kind/{id}"), label, selected == i, p).on_press_tx(move |s: &mut App, tx| {
            s.choose_initial_type(kind);
            tx.focus("property-input", true);
        })
    }));
    menu(rows, "property-type", 146.0, kit)
}

fn text_field(editor: &PropertyEditor, placeholder: &'static str, kit: &Kit) -> El {
    TextInput::new(&editor.input)
        .label(placeholder)
        .placeholder(placeholder)
        .width(None)
        .on_edit(|s: &mut App| &mut s.property_editor.as_mut().expect("editor open").input)
        .on_change(|s: &mut App, _| {
            if let Some(e) = &mut s.property_editor {
                e.selected = None;
                e.error = None;
            }
        })
        .on_key(|s: &mut App, ev, tx| {
            let Some(e) = &s.property_editor else { return false };
            if e.input.preedit().is_some() {
                return false;
            }
            let adding = e.edit == Edit::Add;
            match ev.key {
                Key::Escape if adding => s.edit_property(Edit::Table),
                Key::Tab if adding && !ev.mods.shift => advance(s, tx, true),
                Key::Up | Key::Down => {
                    let names = adding.then(|| s.property_matches());
                    let len = names.as_ref().map_or_else(|| e.suggestions().len(), Vec::len);
                    if len == 0 {
                        return false;
                    }
                    let index = if ev.key == Key::Down {
                        e.selected.map_or(0, |i| (i + 1) % len)
                    } else {
                        e.selected.map_or(len - 1, |i| (i + len - 1) % len)
                    };
                    if let Some(names) = names {
                        tx.scroll_into_view(format!("property-{}", names[index].field.id));
                    }
                    s.property_editor.as_mut().unwrap().selected = Some(index);
                }
                _ => return false,
            }
            true
        })
        .on_submit(|s: &mut App, tx| {
            if s.property_editor.as_ref().is_some_and(|e| e.edit == Edit::Add) {
                advance(s, tx, false);
            } else {
                s.submit_property();
                tx.scroll_into_view_in("property-list", "property-input");
            }
        })
        .build(kit)
        .key("property-input")
        .grow(1.0)
        .shrink()
}

fn input(editor: &PropertyEditor, placeholder: &'static str, action: &'static str, kit: &Kit, p: &Palette) -> El {
    let field = text_field(editor, placeholder, kit);
    let submit = row()
        .key("property-submit")
        .px(12.0)
        .h(30.0)
        .center()
        .radius(4.0)
        .fill(p.accent)
        .hover(p.accent.alpha(0.88))
        .cursor(Cursor::Pointer)
        .role("button")
        .focusable(true)
        .label(action)
        .on_press_tx(|s: &mut App, tx| {
            s.submit_property();
            tx.scroll_into_view_in("property-list", "property-input");
        })
        .child(text(action).font(TITLE).color(p.on_accent));
    row().gap(6.0).center_y().child(field).child(submit)
}
fn chip(i: usize, value: &str, remove: bool, selected: bool, p: &Palette) -> El {
    let (key, label, shown) = if remove {
        (format!("property-remove-{i}"), format!("Remove {value}"), format!("{value}  ×"))
    } else {
        (format!("property-choice-{i}"), format!("Use {value}"), value.to_owned())
    };
    let value = value.to_owned();
    row()
        .key(key)
        .h(25.0)
        .max_w(295.0)
        .center_y()
        .px(9.0)
        .radius(12.0)
        .fill(if remove || selected { p.selected.alpha(0.14) } else { p.ui.alpha(0.55) })
        .hover(p.ui)
        .cursor(Cursor::Pointer)
        .role("button")
        .focusable(true)
        .label(label.clone())
        .help(label)
        .on_press(move |s: &mut App| s.change_property(&value, remove))
        .child(text(shown).font(TITLE).color(if remove || selected { p.selected } else { p.tx2 }).shrink().truncate())
}
