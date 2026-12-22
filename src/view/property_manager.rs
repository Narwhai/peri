//! Library-wide property editor. Filtering never renumbers the manager's sorted rows:
//! the value name, both usage counts and all actions share the same index.
use super::*;
use crate::app::property_manager::{Action, Manager, Sort};
use crate::properties::{Field, TYPES, comparison_key, excerpt};
use crate::query::property::{Kind, Property};
use rune::{Key, ScrollSpec, Tx};
use rune_kit::Dialog;

const ALBUMS: f32 = 80.0;
const VIEWS: f32 = 68.0;
const MORE: f32 = 32.0;

pub(super) fn dialog(s: &App, p: &Palette, kit: &Kit, layer: &mut Vec<El>, height: f32) {
    let Some(m) = &s.property_manager else { return };
    let mut pane = col().grow(1.0).shrink().min_w(0.0).px(14.0).gap(8.0);
    if let Some(error) = &m.error {
        pane = pane.child(text(error.clone()).key("manager-error").role("alert").font(BODY).color(p.red).wrap());
    }
    let pane = if let Action::NewField(kind) = m.action {
        pane.child(new_field(m, kind, p, kit))
    } else if let Some(field) = m.field {
        let name = s.properties.label(Property::Custom(field));
        pane = pane.child(heading(m, field, name, p, kit));
        match m.action {
            Action::DeleteField => pane.child(delete_field(m, name, p)),
            Action::ChangeType(kind) => pane.child(change_type(m, field, name, kind, p)),
            Action::FieldAlbums => pane.child(scroll("manager-field-usage").child(usage("Albums with", name, &m.albums, p))),
            Action::FieldViews => pane.child(scroll("manager-field-usage").child(usage("Views using", name, &m.uses, p))),
            _ => pane.child(search(m, field, p, kit)).child(values(m, field, p, kit)),
        }
    } else {
        pane.center().child(text("Add a property to get started.").font(BODY).color(p.tx2))
    };
    let body = row()
        .w_full()
        .h((height - 100.0).clamp(300.0, 500.0))
        .shrink()
        .min_h(0.0)
        .pb(14.0)
        .child(sidebar(s, m, p))
        .child(el().w(1.0).fill(p.ui))
        .child(pane)
        .on_key_preview(|s: &mut App, ev, _| {
            if ev.key == Key::Escape && s.property_manager.as_ref().is_some_and(|m| m.action != Action::Idle) {
                s.manage(Action::Idle);
                return true;
            }
            false
        });
    Dialog::new("property-manager", "Manage properties")
        .open(true)
        .width(768.0)
        .fit()
        .on_close(|s: &mut App| s.close_property_manager())
        .child(body)
        .build(kit, layer);
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

fn scroll(key: &'static str) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false })
}

fn button(key: impl Into<String>, label: impl Into<String>, p: &Palette) -> El {
    row()
        .key(key.into())
        .role("button")
        .focusable(true)
        .label(label)
        .cursor(Cursor::Pointer)
        .center_y()
        .h(30.0)
        .radius(5.0)
        .hover(p.ui.alpha(0.55))
        .press(p.ui)
}

fn command(key: impl Into<String>, label: &'static str, ink: Color, p: &Palette) -> El {
    button(key, label, p).px(10.0).child(text(label).font(TITLE).color(ink))
}

fn cancel(p: &Palette) -> El {
    command("manager-cancel", "Cancel", p.tx2, p).on_press(|s: &mut App| s.manage(Action::Idle))
}

fn save(label: &'static str, p: &Palette) -> El {
    command("manager-submit", label, p.on_accent, p).fill(p.accent).hover(p.accent.alpha(0.88)).on_press(submit)
}

fn confirm(label: &'static str, danger: bool, p: &Palette) -> El {
    let ink = if danger { p.red } else { p.selected };
    command("manager-confirm", label, ink, p).fill(ink.alpha(0.12)).hover(ink.alpha(0.2)).on_press(submit)
}

fn edit(s: &mut App, tx: &mut Tx, action: Action) {
    s.manage(action);
    tx.focus("manager-input", true);
    tx.scroll_into_view("manager-input");
}

fn submit(s: &mut App, tx: &mut Tx) {
    s.submit_managed();
    let Some(m) = &s.property_manager else { return };
    match m.action {
        // Renaming to another label and replacing a scalar both need a second step.
        Action::Confirm { .. } => reveal_confirmation(tx),
        Action::Idle => {
            if let Some(f) = m.field {
                tx.scroll_into_view_in("manager-fields", format!("manager-field-{}", f.id));
            }
        }
        Action::DeleteField => tx.focus("manager-cancel", false),
        _ => {
            tx.focus("manager-input", true);
            tx.scroll_into_view("manager-input");
        }
    }
}

fn reveal_confirmation(tx: &mut Tx) {
    tx.focus("manager-cancel", false);
    tx.scroll_into_view_in("manager-list", "manager-detail");
}

fn input(m: &Manager, placeholder: &'static str, kit: &Kit) -> El {
    TextInput::new(&m.input)
        .width(None)
        .height(30.0)
        .label(placeholder)
        .placeholder(placeholder)
        .on_edit(App::managed_input)
        .on_change(|s: &mut App, _| {
            if let Some(m) = &mut s.property_manager {
                m.error = None;
            }
        })
        .on_submit(submit)
        .build(kit)
        .key("manager-input")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
}

fn sidebar(s: &App, m: &Manager, p: &Palette) -> El {
    let adding = matches!(m.action, Action::NewField(_));
    let items = s.properties.definitions.iter().map(|d| {
        let f = d.field;
        let active = !adding && m.field == Some(f);
        let item = button(format!("manager-field-{}", f.id), d.name.clone(), p)
            .w_full()
            .h(34.0)
            .gap(6.0)
            .px(8.0)
            .help(format!("{} · {}", d.name, f.type_label()))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.select_managed_field(f);
                tx.scroll_to_y("manager-list", 0.0);
            })
            .child(text(d.name.clone()).font(TITLE).color(if active { p.selected } else { p.tx }).truncate().grow(1.0).shrink())
            .child(text(f.type_label()).font(SMALL).color(if active { p.selected } else { p.tx2 }));
        if active { item.fill(p.selected.alpha(0.14)) } else { item }
    });
    col()
        .w(186.0)
        .px(10.0)
        .gap(6.0)
        .child(text("Properties").font(GROUP).color(p.tx2).px(8.0).py(6.0))
        .child(scroll("manager-fields").gap(2.0).children(items))
        .child(toolbar::divider(p))
        .child(add_button("manager-new-field", "Add property", p).on_press(|s: &mut App, tx: &mut Tx| {
            edit(s, tx, Action::NewField(Kind::List));
        }))
}

fn add_button(key: &'static str, label: &'static str, p: &Palette) -> El {
    button(key, label, p).gap(6.0).px(8.0).child(icon(&icons::PLUS, 15.0).color(p.selected)).child(text(label).font(TITLE).color(p.selected))
}

/// A button per type; `pick` takes the one pressed.
fn kinds(selected: Kind, p: &Palette, pick: impl Fn(&mut App, &mut Tx, Kind) + Copy + 'static) -> impl Iterator<Item = El> {
    TYPES.into_iter().map(move |(id, label, kind)| {
        let active = selected == kind;
        button(format!("manager-kind/{id}"), label, p)
            .h(34.0)
            .center()
            .fill(if active { p.selected.alpha(0.14) } else { p.ui.alpha(0.3) })
            .on_press(move |s: &mut App, tx: &mut Tx| pick(s, tx, kind))
            .child(text(label).font(TITLE).color(if active { p.selected } else { p.tx2 }))
    })
}

/// Picks another type and says what it would do before anything changes.
fn change_type(m: &Manager, field: Field, name: &str, kind: Kind, p: &Palette) -> El {
    let to = Field { kind, ..field }.type_label();
    let (title, note, ink) = match &m.plan {
        _ if kind == field.kind => (format!("“{name}” is {}", field.type_label()), "Choose the type it should be.", p.tx2),
        Ok(note) => (format!("Change “{name}” from {} to {to}?", field.type_label()), note.as_str(), p.tx2),
        Err(why) => (format!("Can’t change “{name}” to {to}"), why.as_str(), p.red),
    };
    let ready = kind != field.kind && m.plan.is_ok();
    scroll("manager-type-change")
        .gap(10.0)
        .px(4.0)
        .child(text("Type").font(GROUP).color(p.tx2).mt(4.0))
        .child(el().equal_columns(3).gap(6.0).children(kinds(kind, p, |s, _, kind| s.manage(Action::ChangeType(kind)))))
        .child(text(title).font(TITLE).color(p.tx).wrap().mt(4.0))
        .child(text(note.to_owned()).key("manager-type-note").font(BODY).color(ink).wrap())
        .child(row().justify_end().gap(6.0).child(cancel(p)).children(ready.then(|| confirm("Change type", false, p))))
}

fn new_field(m: &Manager, selected: Kind, p: &Palette, kit: &Kit) -> El {
    let choices = kinds(selected, p, |s, tx, kind| {
        if let Some(m) = &mut s.property_manager {
            m.action = Action::NewField(kind);
            m.error = None;
            tx.focus("manager-input", true);
        }
    });
    scroll("manager-create")
        .gap(10.0)
        .px(4.0)
        .child(text("Add property").font(HEADING).color(p.tx).py(4.0))
        .child(row().child(input(m, "Property name", kit)))
        .child(text("Type").font(GROUP).color(p.tx2).mt(4.0))
        .child(el().equal_columns(3).gap(6.0).children(choices))
        .child(row().gap(6.0).mt(6.0).justify_end().child(cancel(p)).child(save("Add property", p)))
}

fn heading(m: &Manager, field: Field, name: &str, p: &Palette, kit: &Kit) -> El {
    let line = row().w_full().center_y().gap(6.0);
    let line = if m.action == Action::RenameField {
        line.child(input(m, "Property name", kit)).child(cancel(p)).child(save("Save", p))
    } else {
        line.child(
            button("manager-name", format!("Rename {name}"), p)
                .px(5.0)
                .gap(7.0)
                .shrink()
                .min_w(0.0)
                .cursor(Cursor::Text)
                .help(format!("Rename “{name}” across the library"))
                .on_press(|s: &mut App, tx: &mut Tx| edit(s, tx, Action::RenameField))
                .child(text(name.to_owned()).font(HEADING).color(p.tx).truncate().shrink())
                .child(icon(&icons::EDIT, 13.0).color(p.tx3)),
        )
        .child(
            button("manager-type", format!("Type: {}. Change type", field.type_label()), p)
                .h(22.0)
                .px(7.0)
                .gap(5.0)
                .fill(p.ui.alpha(0.5))
                .help("Change type")
                .on_press(move |s: &mut App| s.manage(Action::ChangeType(field.kind)))
                .child(text(field.type_label()).font(SMALL).color(p.tx2))
                .child(icon(&icons::EXPAND, 11.0).color(p.tx3)),
        )
        .child(el().grow(1.0))
        .child(
            toolbar::small_icon_button("manager-delete-field".into(), &icons::TRASH, "Delete property", p)
                .role("button")
                .focusable(true)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    s.manage(Action::DeleteField);
                    tx.focus("manager-cancel", false);
                }),
        )
    };
    let inspect = |key, action: Action, label: String| {
        let active = m.action == action;
        button(key, label.clone(), p)
            .h(20.0)
            .px(5.0)
            .child(text(label).font(SMALL).color(p.selected))
            .on_press(move |s: &mut App| s.manage(if active { Action::Idle } else { action.clone() }))
    };
    let summary = row()
        .center_y()
        .child(inspect("manager-assigned", Action::FieldAlbums, count(m.albums.len(), "album")))
        .child(text(format!(" ·  {}  · ", count(m.rows.len(), if field.kind == Kind::Notes { "note" } else { "value" }))).font(SMALL).color(p.tx2))
        .child(inspect("manager-used-by", Action::FieldViews, count(m.uses.len(), "view")));
    col().gap(2.0).pb(3.0).child(line).child(summary)
}

fn delete_field(m: &Manager, name: &str, p: &Palette) -> El {
    let unused = m.albums.is_empty() && m.uses.is_empty();
    let message = if !unused {
        "Remove this property from albums and saved views before deleting it. Empty album rows also count.".to_owned()
    } else if m.rows.is_empty() {
        format!("Delete “{name}” from the library?")
    } else {
        format!("Delete “{name}” and {} from the library?", count(m.rows.len(), "unused value"))
    };
    scroll("manager-delete")
        .gap(6.0)
        .child(text(message).font(BODY).color(p.tx).wrap().px(5.0))
        .child(row().justify_end().gap(6.0).child(cancel(p)).children(unused.then(|| confirm("Delete property", true, p))))
        .children(m.uses.iter().map(|name| text(name.clone()).font(BODY).color(p.tx2).wrap().px(5.0)))
}

fn search(m: &Manager, field: Field, p: &Palette, kit: &Kit) -> El {
    let bar = row().w_full().gap(6.0).center_y();
    if m.action == Action::NewValue {
        return bar.child(input(m, "New value", kit)).child(cancel(p)).child(save("Add value", p));
    }
    let search = TextInput::new(&m.search)
        .label("Search values")
        .placeholder("Search values…")
        .width(None)
        .height(30.0)
        .on_edit(App::managed_search)
        .on_change(|s: &mut App, tx| {
            s.manage(Action::Idle);
            tx.scroll_to_y("manager-list", 0.0);
        })
        .build(kit)
        .key("manager-search")
        .grow(1.0)
        .shrink();
    bar.child(search).children(
        field.vocabulary().then(|| add_button("manager-new-value", "Add value", p).on_press(|s: &mut App, tx: &mut Tx| edit(s, tx, Action::NewValue))),
    )
}

fn values(m: &Manager, field: Field, p: &Palette, kit: &Kit) -> El {
    let needle = comparison_key(&m.search.text);
    let mut list = scroll("manager-list");
    let mut shown = false;
    for (i, entry) in m.rows.iter().enumerate() {
        if needle.is_empty() || comparison_key(&entry.label).contains(&needle) {
            shown = true;
            list = list.child(value_row(m, field, i, p, kit));
        }
    }
    if !shown {
        let message = if !needle.is_empty() {
            "No matching values."
        } else if field.vocabulary() {
            "Add a value here or enter one on an album."
        } else {
            "Enter a value on an album to see it here."
        };
        list = list.child(text(message).font(BODY).color(p.tx2).px(8.0).py(18.0));
    }
    let headers = row()
        .w_full()
        .h(28.0)
        .center_y()
        .radius(5.0)
        .fill(p.ui.alpha(0.42))
        .child(sort_button(m, Sort::Name, p).grow(1.0))
        .child(sort_button(m, Sort::Albums, p).w(ALBUMS).justify_end())
        .child(sort_button(m, Sort::Views, p).w(VIEWS).justify_end().help("Saved views with exact filters for this value"))
        .child(el().w(MORE));
    col().grow(1.0).min_h(0.0).child(headers).child(list)
}

fn sort_button(m: &Manager, sort: Sort, p: &Palette) -> El {
    let (key, label) = match sort {
        Sort::Name => ("manager-sort-name", "Value"),
        Sort::Albums => ("manager-sort-albums", "Albums"),
        Sort::Views => ("manager-sort-views", "Views"),
    };
    let arrow = if m.sort != sort {
        ""
    } else if m.descending {
        " ↓"
    } else {
        " ↑"
    };
    button(key, format!("Sort by {label}"), p)
        .h(28.0)
        .px(7.0)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.sort_managed(sort);
            tx.scroll_to_y("manager-list", 0.0);
        })
        .child(text(format!("{label}{arrow}")).font(GROUP).color(p.tx2))
}

fn value_row(m: &Manager, field: Field, i: usize, p: &Palette, kit: &Kit) -> El {
    let entry = &m.rows[i];
    let label = &excerpt(&entry.label);
    let mut line = row().w_full().h(38.0).center_y();
    if m.action == Action::Rename(i) {
        line = line
            .gap(6.0)
            .child(input(m, field.kind.placeholder(), kit))
            .child(cancel(p))
            .child(save(if field.vocabulary() { "Rename" } else { "Replace…" }, p));
    } else {
        let edit_label = if field.vocabulary() { "Rename" } else { "Replace" };
        let shown = text(label.clone()).font(BODY).color(p.tx).truncate().shrink();
        let name = button(format!("manager-value-{i}"), format!("{edit_label} {label}"), p)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .px(7.0)
            .cursor(Cursor::Text)
            .help(format!("{edit_label} “{label}” across the library"))
            .on_press(move |s: &mut App, tx: &mut Tx| edit(s, tx, Action::Rename(i)))
            .child(shown.clone());
        // A note is its own album's writing: listed here, edited there.
        let name = if field.kind == Kind::Notes { row().grow(1.0).shrink().min_w(0.0).px(7.0).child(shown) } else { name };
        let albums = disclosure(m, Action::Albums(i), format!("manager-albums-{i}"), format!("Albums using {label}"), p)
            .w(ALBUMS)
            .justify_end()
            .px(7.0)
            .child(text(entry.albums.len().to_string()).font(NUM).color(p.selected));
        let views = disclosure(m, Action::Views(i), format!("manager-views-{i}"), format!("Exact filters using {label}"), p)
            .w(VIEWS)
            .justify_end()
            .px(7.0)
            .child(text(entry.views.len().to_string()).font(NUM).color(if entry.views.is_empty() { p.tx2 } else { p.selected }));
        let more = disclosure(m, Action::Menu(i), format!("manager-menu-{i}"), format!("Actions for {label}"), p)
            .w(MORE)
            .center()
            .help("Value actions")
            .child(text("⋯").font(HEADING).color(p.tx2));
        line = line.child(name).child(albums).child(views).child(more);
    }
    let detail = match &m.action {
        Action::Menu(index) if i == *index => Some(actions(m, i, field, p)),
        Action::Albums(index) if i == *index => Some(usage("Albums using", label, &entry.albums, p)),
        Action::Views(index) if i == *index => Some(usage("Exact filters using", label, &entry.views, p)),
        Action::Merge(index) if i == *index => Some(destinations(m, i, p)),
        Action::Confirm { index, target, overlap } if i == *index => Some(impact(m, field, i, target.as_deref(), *overlap, p)),
        _ => None,
    };
    col()
        .key(format!("manager-row-{i}"))
        .w_full()
        .child(line)
        .children(detail.map(|panel| panel.key("manager-detail").w_full().radius(5.0).fill(p.ui.alpha(0.32)).padding(8.0)))
        .child(toolbar::divider(p))
}

fn disclosure(m: &Manager, action: Action, key: String, label: String, p: &Palette) -> El {
    let active = m.action == action;
    let item = button(key, label, p).on_press(move |s: &mut App, tx: &mut Tx| {
        if active {
            s.manage(Action::Idle);
        } else {
            s.manage(action.clone());
            if matches!(action, Action::Menu(_)) {
                tx.scroll_into_view_in("manager-list", "manager-detail");
            } else {
                tx.scroll_center_in_instant("manager-list", "manager-detail-title");
            }
        }
    });
    if active { item.fill(p.selected.alpha(0.14)) } else { item }
}

fn actions(m: &Manager, i: usize, field: Field, p: &Palette) -> El {
    let vocab = field.vocabulary();
    let edit_label = if vocab { "Rename" } else { "Replace…" };
    let delete_label = if vocab { "Delete…" } else { "Clear…" };
    row()
        .justify_end()
        .center_y()
        .gap(4.0)
        .children((field.kind != Kind::Notes).then(|| {
            command(format!("manager-rename-{i}"), edit_label, p.tx, p).on_press(move |s: &mut App, tx: &mut Tx| edit(s, tx, Action::Rename(i)))
        }))
        .children((vocab && m.rows.len() > 1).then(|| merge_button(i, p)))
        .child(command(format!("manager-delete-{i}"), delete_label, p.red, p).on_press(move |s: &mut App, tx: &mut Tx| {
            s.confirm_managed_change(i, None);
            reveal_confirmation(tx);
        }))
}

fn merge_button(i: usize, p: &Palette) -> El {
    command(format!("manager-merge-{i}"), "Merge into…", p.selected, p).on_press(move |s: &mut App, tx: &mut Tx| {
        s.manage(Action::Merge(i));
        tx.focus("manager-cancel", false);
        tx.scroll_center_in_instant("manager-list", "manager-detail-title");
    })
}

fn detail_title(title: String, close: El, p: &Palette) -> El {
    row()
        .key("manager-detail-title")
        .center_y()
        .gap(6.0)
        .child(text(title.clone()).font(TITLE).color(p.tx).truncate().grow(1.0).shrink().help(title))
        .child(close)
}

fn usage(title: &str, label: &str, names: &[String], p: &Palette) -> El {
    let close = command("manager-cancel", "Close", p.selected, p).on_press(|s: &mut App| s.manage(Action::Idle));
    col()
        .gap(4.0)
        .child(detail_title(format!("{title} “{label}”"), close, p))
        .children(names.is_empty().then(|| text("None").font(SMALL).color(p.tx2)))
        .children(names.iter().map(|name| text(name.clone()).font(BODY).color(p.tx2).wrap().py(3.0)))
}

fn destinations(m: &Manager, i: usize, p: &Palette) -> El {
    // Include destinations hidden by the source's search filter.
    let targets = m.rows.iter().enumerate().filter(|(j, _)| i != *j).map(|(j, target)| {
        let label = target.label.clone();
        button(format!("manager-target-{j}"), format!("Merge into {label}"), p)
            .px(6.0)
            .gap(6.0)
            .help(label.clone())
            .child(text(label.clone()).font(TITLE).color(p.selected).truncate().grow(1.0).shrink())
            .child(text(count(target.albums.len(), "album")).font(SMALL).color(p.tx2))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.confirm_managed_change(i, Some(label.clone()));
                reveal_confirmation(tx);
            })
    });
    col().gap(2.0).child(detail_title(format!("Merge “{}” into…", m.rows[i].label), cancel(p), p)).children(targets)
}

fn impact(m: &Manager, field: Field, i: usize, target: Option<&str>, overlap: usize, p: &Palette) -> El {
    let entry = &m.rows[i];
    let from = &excerpt(&entry.label);
    let albums = count(entry.albums.len(), "album");
    let views = count(entry.views.len(), "saved view");
    let blocked = field.vocabulary() && target.is_none() && !entry.views.is_empty();
    let (question, note, button) = match (field.vocabulary(), target) {
        (true, Some(to)) => {
            let already = m.rows.iter().find(|r| r.label == to).map_or(0, |r| r.albums.len());
            let total = count((already + entry.albums.len()).saturating_sub(overlap), "album");
            let note =
                format!("{albums} affected · {overlap} with both values · {total} after merging. No duplicates. {views} will follow the merge.");
            (format!("Merge “{from}” into “{to}”?"), note, "Merge")
        }
        (true, None) if blocked => {
            let note = format!("Used on {albums} and in {views}. Update the exact filters or merge this value before deleting it.");
            (format!("Can’t delete “{from}”"), note, "Delete value")
        }
        (true, None) => {
            let note = format!("Removes this value from {albums}. Other values and empty property rows will be kept.");
            (format!("Delete “{from}”?"), note, "Delete value")
        }
        (false, Some(to)) => {
            (format!("Replace “{from}” with “{to}” on {albums}?"), "Saved filters will keep their original values.".to_owned(), "Replace")
        }
        (false, None) => {
            (format!("Clear “{from}” from {albums}?"), "Empty property rows will be kept. Saved filters won’t change.".to_owned(), "Clear value")
        }
    };
    let buttons = row()
        .justify_end()
        .gap(6.0)
        .child(cancel(p))
        .children((blocked && m.rows.len() > 1).then(|| merge_button(i, p)))
        .children((!blocked).then(|| confirm(button, target.is_none(), p)));
    col().gap(5.0).child(text(question).font(TITLE).color(p.tx).wrap()).child(text(note).font(BODY).color(p.tx2).wrap()).child(buttons)
}
