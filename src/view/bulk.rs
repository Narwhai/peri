//! Selecting albums and changing a property on all of them: the bar under an album view, and
//! the form whose preview lists every album before anything is written.
use super::*;
use crate::app::bulk::{Bulk, BulkMode, Effect, PreviewRow, Slot};
use crate::properties::{TYPES, excerpt};
use crate::query::property::Kind;
use rune::{GrowthSpec, Key, ScrollSpec, Tx};
use rune_kit::Dialog;

const ROW: f32 = 30.0;
const NAME: f32 = 190.0;

pub(super) fn open(s: &mut App, tx: &mut Tx) {
    s.open_bulk();
    tx.focus("bulk-name", true);
}

/// The library list with the selection bar under it, while there's something to say.
pub(super) fn with_bar(s: &App, list: El, p: &Palette) -> El {
    if !s.can_select() || (s.selecting.is_none() && s.bulk_done.is_none()) {
        return list;
    }
    col().key("library-with-bar").w_full().grow(1.0).min_h(0.0).child(list).child(bar(s, p))
}

fn bar(s: &App, p: &Palette) -> El {
    let (count, hidden) = s.selection_count();
    let mut bar = row().key("selection-bar").w_full().h(44.0).px(12.0).gap(6.0).center_y().fill(p.bg2).border_top(p);
    if s.selecting.is_some() {
        let label = match count {
            0 => "Select albums".to_owned(),
            n => format!("{} selected", plural(n, "album")),
        };
        bar = bar.child(text(label).key("selection-count").font(TITLE).color(p.tx));
        if hidden > 0 {
            bar = bar.child(text(format!("· {hidden} not in this view")).key("selection-hidden").font(BODY).color(p.tx3));
        }
    }
    if let Some(done) = &s.bulk_done {
        bar = bar.child(text(done.message.clone()).key("bulk-message").font(BODY).color(p.tx2).truncate().shrink().px(6.0));
        if done.applied.is_some() {
            bar = bar.child(button("bulk-undo", "Undo", p.selected, p).on_press(App::undo_bulk));
        }
    }
    bar = bar.child(el().grow(1.0));
    if s.selecting.is_none() {
        return bar.child(button("bulk-dismiss", "Dismiss", p.tx2, p).on_press(|s: &mut App| s.bulk_done = None));
    }
    let edit = if count > 0 {
        button("bulk-edit", "Edit properties…", p.on_accent, p).fill(p.accent).hover(p.accent.alpha(0.88)).on_press(open)
    } else {
        // Holds its place, so the bar doesn't jump with the first album.
        button("bulk-edit", "Edit properties…", p.tx3, p).cursor(Cursor::Default).hover(p.ui.alpha(0.0)).press(p.ui.alpha(0.0)).disabled(true)
    };
    bar.child(button("select-all", "Select all", p.tx2, p).on_press(App::select_all_albums))
        .children((count > 0).then(|| button("select-none", "Clear", p.tx2, p).on_press(App::clear_selection)))
        .child(edit)
        .child(button("select-done", "Done", p.tx2, p).on_press(|s: &mut App| {
            s.stop_selecting();
        }))
}

fn button(key: &'static str, label: impl Into<String>, ink: Color, p: &Palette) -> El {
    let label = label.into();
    row()
        .key(key)
        .h(28.0)
        .px(10.0)
        .center_y()
        .radius(4.0)
        .hover(p.ui.alpha(0.55))
        .press(p.ui)
        .cursor(Cursor::Pointer)
        .role("button")
        .focusable(true)
        // Otherwise Enter goes past it to the player's shortcuts.
        .press_on_return()
        .label(label.clone())
        .child(text(label).font(TITLE).color(ink))
}

pub(super) fn dialog(s: &App, p: &Palette, kit: &Kit, layer: &mut Vec<El>, height: f32) {
    let Some(b) = &s.bulk else { return };
    let mode = match b.mode {
        BulkMode::Set => "set",
        BulkMode::RemoveItems => "items",
        BulkMode::RemoveProperty => "property",
    };
    let modes = toolbar::segmented(
        "bulk-mode",
        &[("set", "Add or set"), ("items", "Remove list items"), ("property", "Remove property")],
        mode,
        p,
        |s: &mut App, v: &str| {
            s.set_bulk_mode(match v {
                "items" => BulkMode::RemoveItems,
                "property" => BulkMode::RemoveProperty,
                _ => BulkMode::Set,
            });
        },
    );
    let list = b.kind() == Some(Kind::List);
    let mut fields = row().w_full().gap(8.0).items_end().child(col().w(NAME).child(name_field(b, kit)));
    if b.mode != BulkMode::RemoveProperty {
        // Above the field: its dropdown opens below.
        let chips = (list && !b.values.is_empty()).then(|| {
            row().gap(4.0).flex_wrap().children(b.values.iter().enumerate().map(|(i, v)| {
                pill(v, Tone::Plain, p)
                    .key(format!("bulk-value-{i}"))
                    .cursor(Cursor::Pointer)
                    .role("button")
                    .preserve_focus_on_press(true)
                    .label(format!("Remove {v}"))
                    .help("Remove from this change")
                    .gap(4.0)
                    .on_press(move |s: &mut App| s.drop_bulk_value(i))
                    .child(icon(&rune_kit::glyphs::CLOSE, 9.0).color(p.selected))
            }))
        });
        fields = fields.child(col().grow(1.0).shrink().min_w(0.0).gap(6.0).children(chips).child(value_field(b, kit)));
    }
    let kinds = b.creating.then(|| {
        let options: Vec<(&'static str, &'static str)> = TYPES.iter().filter(|t| t.2 != Kind::Notes).map(|t| (t.0, t.1)).collect();
        let current = TYPES.iter().find(|t| t.2 == b.new_kind).map_or("text", |t| t.0);
        row()
            .gap(8.0)
            .center_y()
            .child(text("New property").font(SMALL).color(p.tx2))
            .child(toolbar::segmented("bulk-kind", &options, current, p, |s: &mut App, v: &str| {
                if let Some(t) = TYPES.iter().find(|t| t.0 == v) {
                    s.set_bulk_kind(t.2);
                }
            }))
    });
    let changes = b.changes();
    let replaced = b.tally(Effect::Replace);
    let kept = b.tally(Effect::Kept);
    // Only a question when some album has a value to lose.
    let keep = (replaced + kept > 0).then(|| {
        let choice = toolbar::segmented(
            "bulk-existing",
            &[("replace", "Replace"), ("keep", "Keep")],
            if b.keep { "keep" } else { "replace" },
            p,
            |s: &mut App, v: &str| s.set_bulk_keep(v == "keep"),
        );
        row().gap(8.0).center_y().child(text("Existing values").font(BODY).color(p.tx2)).child(choice)
    });
    let apply = {
        let label = if changes > 0 { format!("Apply to {}", plural(changes, "album")) } else { "Apply".to_owned() };
        if changes > 0 && b.error.is_none() {
            button("bulk-apply", label, p.on_accent, p).fill(p.accent).hover(p.accent.alpha(0.88)).on_press(App::apply_bulk)
        } else {
            button("bulk-apply", label, p.tx3, p).fill(p.ui.alpha(0.4)).cursor(Cursor::Default).disabled(true)
        }
    };
    let footer = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .children(keep)
        .child(el().grow(1.0))
        .child(button("bulk-cancel", "Cancel", p.tx2, p).on_press(App::close_bulk))
        .child(apply);
    let body = col()
        .w_full()
        .h((height - 110.0).clamp(280.0, 520.0))
        .px(16.0)
        .pb(14.0)
        .gap(10.0)
        .child(row().child(modes))
        .child(fields)
        .children(kinds)
        .child(preview(b, p))
        .child(footer);
    Dialog::new("bulk", format!("Edit properties of {}", plural(b.count(), "album")))
        .open(true)
        .width(660.0)
        .fit()
        .click_outside(false)
        .on_close(App::close_bulk)
        .child(body)
        .build(kit, layer);
    layer.extend(dropdown(s, b, p, kit));
}

fn accept_name(s: &mut App, tx: &mut Tx) {
    if s.accept_bulk_property() {
        let removing = s.bulk.as_ref().is_some_and(|b| b.mode == BulkMode::RemoveProperty);
        tx.focus(if removing { "bulk-apply" } else { "bulk-value" }, true);
    }
}

fn accept_value(s: &mut App, tx: &mut Tx) {
    let picked = s.bulk.as_ref().and_then(|b| b.highlighted).and_then(|i| s.bulk_value_matches().get(i).cloned());
    // Enter never applies: it moves on to the button, past the preview.
    if !s.accept_bulk_value(picked) {
        tx.focus("bulk-apply", true);
    }
}

fn name_field(b: &Bulk, kit: &Kit) -> El {
    TextInput::new(&b.name)
        .label("Property")
        .placeholder("Property")
        .width(None)
        .height(30.0)
        .on_edit(App::bulk_name_input)
        .on_change(|s: &mut App, _| s.bulk_name_changed())
        .on_focus_change(|s: &mut App, focused, _| slot(s, Slot::Property, focused))
        .on_key(|s: &mut App, ev, tx| match ev.key {
            Key::Tab if !ev.mods.shift => {
                accept_name(s, tx);
                s.bulk.as_ref().is_some_and(|b| b.kind().is_some())
            }
            _ => {
                let keys = s.bulk_property_matches().into_iter().map(|(f, _)| format!("bulk-property-{}", f.id)).collect();
                arrows(s, ev, keys, tx)
            }
        })
        .on_submit(accept_name)
        .build(kit)
        .key("bulk-name")
}

fn value_field(b: &Bulk, kit: &Kit) -> El {
    let kind = b.kind();
    let placeholder = match (b.mode, kind) {
        (_, None) => "Value",
        (BulkMode::RemoveItems, _) => "Items to remove…",
        (_, Some(Kind::List)) => "Items to add…",
        (_, Some(kind)) => kind.placeholder(),
    };
    TextInput::new(&b.value)
        .label("Value")
        .placeholder(placeholder)
        .width(None)
        .height(30.0)
        .disabled(kind.is_none())
        .on_edit(App::bulk_value_input)
        .on_change(|s: &mut App, _| {
            if let Some(b) = &mut s.bulk {
                b.highlighted = None;
                b.open = Some(Slot::Value);
            }
            s.refresh_bulk();
        })
        .on_focus_change(|s: &mut App, focused, _| slot(s, Slot::Value, focused))
        .on_key(|s: &mut App, ev, tx| {
            let keys = (0..s.bulk_value_matches().len()).map(|i| format!("bulk-choice-{i}")).collect();
            arrows(s, ev, keys, tx)
        })
        .on_submit(accept_value)
        .build(kit)
        .key("bulk-value")
}

/// A field's dropdown opens with its focus and closes with it.
fn slot(s: &mut App, slot: Slot, focused: bool) {
    if let Some(b) = &mut s.bulk {
        if focused {
            b.open = Some(slot);
        } else if b.open == Some(slot) {
            b.open = None;
        }
        b.highlighted = None;
    }
}

/// Moves through the dropdown's options; Escape closes it before it would close the form.
fn arrows(s: &mut App, ev: &rune::KeyEvent, keys: Vec<String>, tx: &mut Tx) -> bool {
    let Some(b) = &mut s.bulk else { return false };
    let len = keys.len();
    match ev.key {
        Key::Escape if b.open.is_some() && len > 0 => b.open = None,
        Key::Down | Key::Up if len > 0 => {
            let i = match (&ev.key, b.highlighted) {
                (Key::Down, i) => i.map_or(0, |i| (i + 1) % len),
                (_, i) => i.map_or(len - 1, |i| (i + len - 1) % len),
            };
            b.highlighted = Some(i);
            tx.scroll_into_view(keys[i].clone());
        }
        _ => return false,
    }
    true
}

fn dropdown(s: &App, b: &Bulk, p: &Palette, kit: &Kit) -> Option<El> {
    match b.open? {
        Slot::Property => {
            let matches = s.bulk_property_matches();
            let create = s.bulk_can_create() && !b.creating;
            if matches.is_empty() && !create {
                return None;
            }
            let mut rows = col().w_full();
            if create {
                let label = format!("+  Create “{}”", b.name.text.trim());
                rows = rows.child(properties::option("bulk-create".into(), &label, b.highlighted.is_none(), p).on_press(|s: &mut App, tx: &mut Tx| {
                    s.create_bulk_property();
                    tx.focus("bulk-value", true);
                }));
            }
            for (i, (f, name)) in matches.into_iter().enumerate() {
                rows = rows.child(
                    properties::option(format!("bulk-property-{}", f.id), &name, b.highlighted == Some(i), p)
                        .child(text(f.type_label()).font(SMALL).color(p.tx3))
                        .on_press(move |s: &mut App, tx: &mut Tx| {
                            s.pick_bulk_property(f);
                            accept_name(s, tx);
                        }),
                );
            }
            Some(properties::menu(rows, "bulk-name", 240.0, kit))
        }
        Slot::Value => {
            let matches = s.bulk_value_matches();
            if matches.is_empty() {
                return None;
            }
            let rows = col().w_full().children(matches.into_iter().enumerate().map(|(i, v)| {
                let value = v.clone();
                properties::option(format!("bulk-choice-{i}"), &v, b.highlighted == Some(i), p).on_press(move |s: &mut App| {
                    s.accept_bulk_value(Some(value.clone()));
                })
            }));
            Some(properties::menu(rows, "bulk-value", 260.0, kit))
        }
    }
}

// Preview

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Plain,
    Added,
    Removed,
}

fn pill(value: &str, tone: Tone, p: &Palette) -> El {
    let shown = excerpt(value);
    let (ink, fill) = match tone {
        Tone::Plain => (p.tx2, p.ui.alpha(0.5)),
        Tone::Added => (p.selected, p.selected.alpha(0.16)),
        Tone::Removed => (p.red, p.red.alpha(0.12)),
    };
    let label = text(shown.clone()).font(SMALL).color(ink).truncate().shrink();
    let label = if tone == Tone::Removed { label.strike(0, shown.len(), None) } else { label };
    row().px(7.0).py(2.0).radius(4.0).center_y().shrink().min_w(0.0).fill(fill).child(label)
}

/// A preview line: a group's heading, or an album by its place in `Bulk::preview`.
#[derive(Clone, Copy)]
enum Line {
    Head(Effect),
    Album(usize),
}

fn lines(b: &Bulk) -> Vec<Line> {
    let mut lines = Vec::with_capacity(b.preview.len() + 5);
    let mut last = None;
    for (i, r) in b.preview.iter().enumerate() {
        if last != Some(r.effect) {
            lines.push(Line::Head(r.effect));
            last = Some(r.effect);
        }
        lines.push(Line::Album(i));
    }
    lines
}

fn heading(b: &Bulk, effect: Effect, p: &Palette) -> El {
    let list = b.kind() == Some(Kind::List);
    let (label, ink) = match (effect, b.mode) {
        _ if !b.ready => ("Now", p.tx2),
        (Effect::Replace, _) => ("Replaces the current value", p.red),
        (Effect::Remove, _) => ("Removes", p.red),
        (Effect::Add, _) if list => ("Adds, keeping what’s there", p.selected),
        (Effect::Add, _) => ("Adds a value where there’s none", p.selected),
        (Effect::Kept, _) => ("Keeps the current value", p.tx2),
        (Effect::Same, BulkMode::Set) => ("Already has it", p.tx2),
        (Effect::Same, _) => ("Doesn’t have it", p.tx2),
    };
    row()
        .w_full()
        .h(ROW)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .child(text(label).font(GROUP).color(ink))
        .child(text(plural(b.tally(effect), "album")).font(SMALL).color(p.tx3))
}

fn album_line(r: &PreviewRow, p: &Palette) -> El {
    let before = r.change.before.as_deref().unwrap_or_default();
    let after = r.change.after.as_deref().unwrap_or_default();
    let removed = before.iter().filter(|v| !after.contains(v)).map(|v| pill(v, Tone::Removed, p));
    let kept = after.iter().filter(|v| before.contains(v)).map(|v| pill(v, Tone::Plain, p));
    let added = after.iter().filter(|v| !before.contains(v)).map(|v| pill(v, Tone::Added, p));
    let mut values = row().gap(4.0).center_y().grow(1.0).shrink().min_w(0.0).clip_soft(0.0);
    if r.effect == Effect::Replace {
        values = values.children(removed).child(text("→").font(SMALL).color(p.tx3)).children(kept).children(added);
    } else {
        values = values.children(removed).children(kept).children(added);
    }
    if before.is_empty() && after.is_empty() {
        let label = match (&r.change.before, &r.change.after) {
            (None, _) => "Not on this album",
            (Some(_), None) => "Empty row",
            _ => "Empty",
        };
        values = values.child(text(label).font(SMALL).color(p.tx3));
    }
    row()
        .w_full()
        .h(ROW)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .border_bottom(p)
        .child(
            row()
                .w(250.0)
                .gap(6.0)
                .center_y()
                .child(text(r.title.clone()).font(BODY).color(if r.change.changes() { p.tx } else { p.tx2 }).truncate().shrink())
                .child(text(r.artist.clone()).font(SMALL).color(p.tx3).truncate().shrink()),
        )
        .child(values)
}

/// Every selected album with what happens to it, losses first. Long selections only build the
/// lines on screen.
fn preview(b: &Bulk, p: &Palette) -> El {
    let frame = col().key("bulk-preview").w_full().grow(1.0).min_h(0.0).radius(5.0).border(1.0, p.ui);
    if let Some(error) = &b.error {
        return frame.padding(12.0).child(text(error.clone()).key("bulk-error").role("alert").font(BODY).color(p.red).wrap());
    }
    if b.preview.is_empty() {
        let hint = match (b.kind(), b.mode) {
            (None, BulkMode::Set) => "Choose a property to see what these albums have now.",
            (None, _) => "Choose one of the properties these albums have.",
            _ => "Enter a value to preview the change.",
        };
        return frame.center().child(text(hint).font(BODY).color(p.tx3));
    }
    let p = *p;
    let lines = std::rc::Rc::new(lines(b));
    let keys = lines.clone();
    let rows = col()
        .key("bulk-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            lines.len(),
            ROW,
            move |_: &App, n| match keys[n] {
                Line::Head(e) => format!("bulk-head-{e:?}").into(),
                Line::Album(i) => format!("bulk-row-{i}").into(),
            },
            move |s: &App, n| match (&s.bulk, lines[n]) {
                (Some(b), Line::Head(e)) => heading(b, e, &p),
                (Some(b), Line::Album(i)) if i < b.preview.len() => album_line(&b.preview[i], &p),
                _ => el(),
            },
        )
        .virtual_rows_version(b.version);
    frame.child(col().key("bulk-list").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows))
}
