//! The album's property rows, in the order they were added. Only the selected cell
//! has a text editor. The shared catalog appears when adding or managing a property.
use super::*;
use crate::album::Album;
use crate::app::property_editor::{Edit, PropertyEditor};
use crate::properties::{Field, TYPES};
use crate::query::property::{Kind, Property};
use rune::{Key, ScrollSpec};
use rune_kit::Dialog;

const NAME: f32 = 158.0;
const TYPE: f32 = 86.0;

pub(super) fn dialog(s: &App, p: &Palette, kit: &Kit, layer: &mut Vec<El>, height: f32) {
    let Some(editor) = &s.property_editor else { return };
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

fn table(s: &App, editor: &PropertyEditor, album: &Album, p: &Palette, kit: &Kit, height: f32) -> El {
    let mut rows = col().key("property-list").w_full().max_h((height - 180.0).clamp(235.0, 470.0)).scroll(ScrollSpec { stick_bottom: false });
    if album.properties.fields().next().is_none() {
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
        Edit::Add(kind) => rows.child(add_row(s, editor, album, kind, p, kit)),
        Edit::Rename(_) => rows.child(
            col()
                .gap(6.0)
                .py(8.0)
                .child(toolbar::hint("Rename this property across the library", p))
                .child(input(editor, "Property name", "Rename", kit, p))
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            toolbar::menu_row("property-delete", &icons::TRASH, "Delete unused property", p)
                                .on_press(|s: &mut App| s.delete_unused_property()),
                        )
                        .child(cancel(p)),
                ),
        ),
        _ => rows.child(toolbar::menu_row("property-new", &icons::PLUS, "Add property", p).mt(6.0).on_press_tx(|s: &mut App, tx| {
            s.edit_property(Edit::Add(Kind::Text));
            tx.scroll_into_view_in("property-list", "add-row");
        })),
    };
    col()
        .gap(8.0)
        .w_full()
        .child(text(format!("{}  ·  {}", album.title, album.artist_name())).font(TITLE).color(p.tx2).truncate())
        .child(rows)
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

fn property_row(s: &App, editor: &PropertyEditor, album: &Album, f: Field, p: &Palette, kit: &Kit) -> El {
    let active = editor.edit == Edit::Values(f);
    let values = album.properties.get(f);
    let name = s.properties.label(Property::Custom(f));
    let rename = move |s: &mut App, tx: &mut rune::Tx| {
        s.edit_property(Edit::Rename(f));
        tx.scroll_into_view_in("property-list", "property-delete");
    };
    let title = row()
        .w(NAME)
        .gap(4.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .help("Rename property")
        .on_press_tx(rename)
        .child(text(name.to_owned()).font(TITLE).color(p.tx).shrink().truncate())
        .child(icon(&icons::EDIT, 12.0).color(p.tx3));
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
                row()
                    .gap(4.0)
                    .flex_wrap()
                    .children(options.into_iter().enumerate().map(|(i, v)| chip(i, v, false, editor.selected == Some(i), p))),
            );
        }
    } else {
        let value = if values.is_empty() { "Empty".to_owned() } else { values.join(", ") };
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
        .child(text(f.type_label()).font(SMALL).color(p.tx3).w(TYPE))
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

fn add_row(s: &App, editor: &PropertyEditor, album: &Album, kind: Kind, p: &Palette, kit: &Kit) -> El {
    let needle = editor.input.text.trim().to_lowercase();
    let exact = s.properties.definitions.iter().any(|d| d.name.to_lowercase() == needle);
    let mut body = col().key("add-row").gap(6.0).py(8.0).child(
        row()
            .gap(6.0)
            .center_y()
            .child(input(editor, "Find or create a property…", if exact { "Use" } else { "Create" }, kit, p).grow(1.0).shrink())
            .child(cancel(p)),
    );
    if !exact {
        let options = TYPES.map(|(id, label, _)| (id, label));
        let current = TYPES.iter().find(|x| x.2 == kind).unwrap().0;
        body = body.child(row().gap(8.0).center_y().child(text("New type").font(SMALL).color(p.tx3)).child(toolbar::segmented(
            "property-kind",
            &options,
            current,
            p,
            |s, id| {
                if let Some(e) = &mut s.property_editor
                    && let Some(t) = TYPES.iter().find(|t| t.0 == id)
                {
                    e.edit = Edit::Add(t.2);
                    e.input.focused = true;
                }
            },
        )));
    }
    let mut count = 0;
    for d in &s.properties.definitions {
        let f = d.field;
        if album.properties.fields().any(|field| field == f) || !d.name.to_lowercase().contains(&needle) {
            continue;
        }
        if count == 0 {
            body = body.child(text("Existing properties").font(SMALL).color(p.tx3).mt(4.0));
        }
        count += 1;
        let add = row()
            .key(format!("property-{}", f.id))
            .grow(1.0)
            .shrink()
            .gap(10.0)
            .h(28.0)
            .px(8.0)
            .radius(4.0)
            .center_y()
            .role("button")
            .focusable(true)
            .label(d.name.clone())
            .cursor(Cursor::Pointer)
            .hover(p.ui.alpha(0.5))
            .on_press_tx(move |s: &mut App, tx| {
                s.add_property(f);
                tx.scroll_into_view_in("property-list", "property-input");
            })
            .child(icon(&icons::PLUS, 13.0).color(p.accent))
            .child(text(d.name.clone()).font(TITLE).color(p.tx).truncate().shrink().grow(1.0))
            .child(text(f.type_label()).font(SMALL).color(p.tx3));
        body = body.child(
            row().gap(6.0).center_y().child(add).child(
                toolbar::small_icon_button(format!("property-edit-{}", f.id), &icons::EDIT, "Manage property", p)
                    .on_press(move |s: &mut App| s.edit_property(Edit::Rename(f))),
            ),
        );
    }
    body
}

fn input(editor: &PropertyEditor, placeholder: &'static str, action: &'static str, kit: &Kit, p: &Palette) -> El {
    let field = TextInput::new(&editor.input)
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
        .on_key(|s: &mut App, ev, _| {
            let Some(e) = &mut s.property_editor else { return false };
            let len = e.suggestions().len();
            if len == 0 {
                return false;
            }
            match ev.key {
                Key::Down => e.selected = Some(e.selected.map_or(0, |i| (i + 1) % len)),
                Key::Up => e.selected = Some(e.selected.map_or(len - 1, |i| (i + len - 1) % len)),
                _ => return false,
            }
            true
        })
        .on_submit(|s: &mut App, tx| {
            s.submit_property();
            tx.scroll_into_view_in("property-list", "property-input");
        })
        .build(kit)
        .key("property-input")
        .grow(1.0)
        .shrink();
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
