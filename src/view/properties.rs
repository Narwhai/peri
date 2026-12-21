//! One editor for album values and the property definitions shared by all albums.
use super::*;
use crate::album::Album;
use crate::app::property_editor::{Edit, PropertyEditor};
use crate::query::property::Property;
use rune::ScrollSpec;
use rune_kit::Dialog;

pub(super) fn dialog(s: &App, p: &Palette, kit: &Kit, layer: &mut Vec<El>) {
    let Some(editor) = &s.property_editor else { return };
    let body = match s.albums().iter().find(|a| a.id() == editor.album) {
        Some(album) => {
            let left = sidebar(s, editor, album, p);
            let right = field(s, editor, album, p, kit);
            col()
                .gap(14.0)
                .w_full()
                .child(text(format!("{}  ·  {}", album.title, album.artist_name())).font(TITLE).color(p.tx2).truncate())
                .child(row().gap(16.0).h(230.0).items_stretch().child(left).child(el().w(1.0).fill(p.ui)).child(right))
        }
        None => text("This album is no longer in the library.").font(BODY).color(p.tx2),
    };
    Dialog::new("properties", "Album properties")
        .open(true)
        .width(600.0)
        .fit()
        .on_close(|s: &mut App| s.property_editor = None)
        .child(body.px(16.0).pb(16.0))
        .build(kit, layer);
}

fn sidebar(s: &App, editor: &PropertyEditor, album: &Album, p: &Palette) -> El {
    let mut list = col().key("property-list").gap(3.0).grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false });
    for def in &s.properties.definitions {
        let f = def.field;
        let active = matches!(editor.edit, Edit::Values(x) | Edit::Rename(x) if x == f);
        let values = album.properties.get(f);
        let preview = if values.is_empty() { "Not set".to_owned() } else { values.join(", ") };
        let option = col()
            .key(format!("property-{}", f.id))
            .gap(2.0)
            .px(9.0)
            .py(6.0)
            .radius(4.0)
            .fill(if active { p.selected.alpha(0.15) } else { p.ui.alpha(0.0) })
            .hover(p.ui.alpha(0.35))
            .role("button")
            .focusable(true)
            .label(def.name.clone())
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut App| s.edit_property(Edit::Values(f)))
            .child(text(def.name.clone()).font(TITLE).color(if active { p.selected } else { p.tx }).truncate())
            .child(text(preview).font(SMALL).color(if values.is_empty() { p.tx3 } else { p.tx2 }).truncate());
        list = list.child(option);
    }
    col().w(170.0).gap(6.0).child(list).child(
        toolbar::menu_row("property-new", &icons::PLUS, "New property", p)
            .on_press(|s: &mut App| s.edit_property(Edit::New { multiple: false })),
    )
}

fn field(s: &App, editor: &PropertyEditor, album: &Album, p: &Palette, kit: &Kit) -> El {
    let mut body = col().grow(1.0).shrink().gap(10.0);
    let (title, placeholder, action) = match editor.edit {
        Edit::New { .. } => ("New property", "Property name", "Create"),
        Edit::Rename(_) => ("Rename for all albums", "Property name", "Rename"),
        Edit::Values(f) => (
            s.properties.label(Property::Custom(f)),
            if f.multiple { "Add a value…" } else { "Set a value…" },
            if f.multiple { "Add" } else { "Set" },
        ),
    };
    let mut heading = row().center_y().gap(8.0).child(text(title.to_owned()).font(HEADING).color(p.tx).truncate().shrink());
    if let Edit::Values(f) = editor.edit {
        heading = heading.child(
            toolbar::small_icon_button("property-rename".into(), &icons::EDIT, "Edit property", p)
                .on_press(move |s: &mut App| s.edit_property(Edit::Rename(f))),
        );
    }
    body = body.child(heading);
    if let Edit::New { multiple } = editor.edit {
        body = body.child(row().child(toolbar::segmented(
            "property-kind",
            &[("single", "One value"), ("multiple", "Multiple values")],
            if multiple { "multiple" } else { "single" },
            p,
            |s, kind| {
                if let Some(editor) = &mut s.property_editor {
                    editor.edit = Edit::New { multiple: kind == "multiple" };
                }
            },
        )));
    }
    let input = TextInput::new(&editor.input)
        .label(placeholder)
        .placeholder(placeholder)
        .width(None)
        .on_edit(|s: &mut App| &mut s.property_editor.as_mut().expect("editor open").input)
        .on_submit(|s: &mut App, _| s.submit_property())
        .build(kit)
        .key("property-input")
        .grow(1.0)
        .shrink();
    let submit = row()
        .key("property-submit")
        .px(14.0)
        .h(32.0)
        .center()
        .radius(5.0)
        .fill(p.accent)
        .hover(p.accent.alpha(0.88))
        .cursor(Cursor::Pointer)
        .role("button")
        .focusable(true)
        .label(action)
        .on_press(|s: &mut App| s.submit_property())
        .child(text(action).font(TITLE).color(p.on_accent));
    body = body.child(row().gap(8.0).center_y().child(input).child(submit));
    if let Some(e) = &editor.error {
        body = body.child(text(e.clone()).key("property-error").font(SMALL).color(p.red).wrap());
    }
    if matches!(editor.edit, Edit::Rename(_)) {
        body = body.child(row().child(
            toolbar::menu_row("property-delete", &icons::TRASH, "Delete unused property", p).on_press(|s: &mut App| s.delete_unused_property()),
        ));
    }
    let Edit::Values(f) = editor.edit else {
        return body.child(toolbar::hint("Property names are shared across your library. Values belong to each album.", p));
    };
    let current = album.properties.get(f);
    let mut values = col().key(format!("property-values-{}", f.id)).gap(9.0).grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false });
    if !current.is_empty() {
        let chips = current.iter().enumerate().map(|(i, value)| chip(i, value, true, p));
        values = values.child(row().gap(5.0).flex_wrap().children(chips));
    } else {
        values = values.child(toolbar::hint(
            if f.multiple { "Add as many values as you like, one at a time." } else { "One value per album. Setting another replaces it." },
            p,
        ));
    }
    let needle = editor.input.text.trim().to_lowercase();
    let choices: Vec<_> = editor
        .choices
        .iter()
        .filter(|(key, v)| key.contains(&needle) && !current.contains(v))
        .take(20)
        .enumerate()
        .map(|(i, (_, value))| chip(i, value, false, p))
        .collect();
    if !choices.is_empty() {
        values = values.child(text("Used on other albums").font(SMALL).color(p.tx3)).child(row().gap(5.0).flex_wrap().children(choices));
    }
    body.child(values)
}

fn chip(i: usize, value: &str, remove: bool, p: &Palette) -> El {
    let (key, label, shown) = if remove {
        (format!("property-remove-{i}"), format!("Remove {value}"), format!("{value}  ×"))
    } else {
        (format!("property-choice-{i}"), format!("Use {value}"), value.to_owned())
    };
    let value = value.to_owned();
    row()
        .key(key)
        .h(25.0)
        .max_w(330.0)
        .center_y()
        .px(9.0)
        .radius(12.0)
        .fill(if remove { p.selected.alpha(0.14) } else { p.ui.alpha(0.55) })
        .hover(p.ui)
        .cursor(Cursor::Pointer)
        .role("button")
        .focusable(true)
        .label(label.clone())
        .help(label)
        .on_press(move |s: &mut App| s.change_property(&value, remove))
        .child(text(shown).font(TITLE).color(if remove { p.selected } else { p.tx2 }).shrink().truncate())
}
