//! Selecting albums and editing their properties together, driven headlessly.

use rune::{Env, Key, KeyEvent, Mods, PhysicalInput, Runtime};

use crate::app::bulk::Effect;
use crate::app::{App, Output, Page};
use crate::properties::{Change, Field};
use crate::query::property::{Kind, Property};
use crate::query::store::Store;
use crate::query::view::{GroupBy, Direction};
use crate::view::view;

/// The album grid, with Season: Winter on album 0, Season: Summer on 1, and Live tagging 0.
fn runtime() -> (Runtime<App>, Field, Field) {
    let mut app = App::new(Output::Silent, Store::memory());
    crate::scene_library(&mut app);
    let season = app.properties.define(None, "Season", Kind::Text).unwrap();
    let tags = app.named_property("Tags").unwrap();
    for (a, field, value) in [(0, season, "Winter"), (1, season, "Summer"), (0, tags, "Live")] {
        app.properties.change(&app.albums()[a].id(), field, Change::Set(value)).unwrap();
    }
    app.set_library(crate::demo_tracks(), false);
    let mut rt = Runtime::new(app, view, (1100.0, 760.0), Env::new(true, 1.0));
    rt.on_key = Some(crate::app::on_key);
    rt.poll = Some(crate::app::poll);
    rt.frame(0.0);
    settle(&mut rt);
    click(&mut rt, "mode/albums");
    (rt, season, tags)
}

fn settle(rt: &mut Runtime<App>) {
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
}

fn click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn click_with(rt: &mut Runtime<App>, key: &str, mods: Mods) {
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.frame(0.0);
    click(rt, key);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.0);
}

fn ctrl() -> Mods {
    Mods { ctrl: true, ..Mods::default() }
}

fn shift() -> Mods {
    Mods { shift: true, ..Mods::default() }
}

fn press(rt: &mut Runtime<App>, key: Key) {
    rt.key(key.into());
    settle(rt);
}

fn type_text(rt: &mut Runtime<App>, text: &str) {
    for c in text.chars() {
        rt.key(Key::Text(c.to_string()).into());
    }
    settle(rt);
}

fn selected(rt: &Runtime<App>) -> Vec<usize> {
    (0..rt.state.albums().len()).filter(|&a| rt.state.is_selected(a)).collect()
}

fn value(rt: &Runtime<App>, a: usize, field: Field) -> Vec<String> {
    rt.state.albums()[a].properties.get(field).to_vec()
}

fn text_of(rt: &Runtime<App>, key: &str) -> Option<String> {
    let path = format!("/{key}");
    let all = rt.elements();
    all.iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.text.clone().or_else(|| e.label.clone())).or_else(|| {
        all.iter().find(|e| e.path.contains(&path)).and_then(|e| e.text.clone())
    })
}

#[test]
fn albums_are_selected_with_ctrl_shift_the_checkbox_and_the_button() {
    let (mut rt, ..) = runtime();
    let order = rt.state.shown_albums.clone();
    let card = |n: usize| format!("a{}", order[n]);
    click_with(&mut rt, &card(0), ctrl());
    assert_eq!(rt.state.page, Page::Library, "Ctrl+click doesn't open the album");
    assert_eq!(selected(&rt), [order[0]]);
    assert_eq!(text_of(&rt, "selection-count").as_deref(), Some("1 album selected"));
    click_with(&mut rt, &card(2), shift());
    let mut range = order[..3].to_vec();
    range.sort_unstable();
    assert_eq!(selected(&rt), range);
    // With a selection started, a plain press selects too.
    click(&mut rt, &card(1));
    assert_eq!(selected(&rt).len(), 2);
    assert_eq!(rt.state.page, Page::Library);
    press(&mut rt, Key::Escape);
    assert!(rt.state.selecting.is_none() && rt.find("selection-bar").is_none());
    click(&mut rt, &card(1));
    assert!(matches!(rt.state.page, Page::Album(_)), "presses open albums again");
    press(&mut rt, Key::Escape);

    click(&mut rt, &format!("select{}", order[3]));
    assert_eq!(selected(&rt), [order[3]], "the box beside the title");
    click(&mut rt, "select-done");
    assert!(rt.state.selecting.is_none());
    rt.key(KeyEvent { key: Key::Command('a'), mods: ctrl() });
    settle(&mut rt);
    assert_eq!(selected(&rt).len(), order.len());
    click(&mut rt, "mode/songs");
    assert!(rt.state.selecting.is_none(), "songs aren't selected this way");
}

#[test]
fn a_selection_outlasts_a_search_and_ranges_within_a_grouped_view() {
    let (mut rt, season, _) = runtime();
    let first = rt.state.shown_albums[0];
    click(&mut rt, &format!("select{first}"));
    click(&mut rt, "select-all");
    let all = selected(&rt).len();
    click(&mut rt, "view-search");
    type_text(&mut rt, "Laraaji");
    let shown = rt.state.shown_albums.len();
    assert!(shown > 0 && shown < all);
    assert_eq!(rt.state.selection_count(), (all, all - shown));
    assert!(text_of(&rt, "selection-hidden").unwrap().contains(&format!("{} not in this view", all - shown)));
    rt.update(|s, _| {
        s.clear_view_search();
        s.clear_selection();
        s.views.active_mut().group_by = Some(GroupBy { property: Property::Custom(season), direction: Direction::Asc });
        s.views_changed();
        // From Summer's only album to the first one without a season, past Winter's.
        s.select_album(1, Some(0), false);
        let last = s.sections.len() - 1;
        let a = s.sections[last].items[0];
        s.select_album(a, Some(last), true);
        assert!(s.is_selected(0) && s.is_selected(1) && s.is_selected(a));
        assert_eq!(s.selection_count().0, 3);
    });
}

#[test]
fn a_value_is_previewed_then_applied_and_undone() {
    let (mut rt, season, _) = runtime();
    rt.update(|s, _| (0..3).for_each(|a| s.select_album(a, None, false)));
    settle(&mut rt);
    click(&mut rt, "bulk-edit");
    type_text(&mut rt, "sea");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    let b = rt.state.bulk.as_ref().unwrap();
    assert_eq!((b.field, b.ready, b.preview.len(), b.changes()), (Some(season), false, 3, 0), "what they have now");
    type_text(&mut rt, "summer");
    let b = rt.state.bulk.as_ref().unwrap();
    let seen: Vec<_> = b.preview.iter().map(|r| (r.effect, r.change.before.clone().unwrap_or_default(), r.change.after.clone().unwrap_or_default())).collect();
    let summer = vec!["Summer".to_owned()];
    assert_eq!(seen, [(Effect::Replace, vec!["Winter".into()], summer.clone()), (Effect::Add, vec![], summer.clone()), (Effect::Same, summer.clone(), summer.clone())]);
    press(&mut rt, Key::Enter);
    assert!(rt.state.bulk.is_some());
    assert_eq!(value(&rt, 0, season), ["Winter"], "Enter in the field only moves to the button");
    assert_eq!(text_of(&rt, "bulk-apply").as_deref(), Some("Apply to 2 albums"));

    click(&mut rt, "keep");
    assert_eq!(text_of(&rt, "bulk-apply").as_deref(), Some("Apply to 1 album"));
    click(&mut rt, "replace");
    click(&mut rt, "bulk-apply");
    assert!(rt.state.bulk.is_none());
    for a in 0..3 {
        assert_eq!(value(&rt, a, season), ["Summer"]);
    }
    assert!(value(&rt, 3, season).is_empty(), "only the selection");
    let track = rt.state.albums()[0].tracks[0];
    assert_eq!(rt.state.tracks()[track].album_properties.get(season), ["Summer"]);
    assert_eq!(text_of(&rt, "bulk-message").as_deref(), Some("Set Season to Summer on 2 albums"));
    click(&mut rt, "bulk-undo");
    assert_eq!((value(&rt, 0, season), value(&rt, 2, season)), (vec!["Winter".to_owned()], vec![]));
    assert!(rt.find("bulk-undo").is_none());
}

#[test]
fn list_items_are_appended_and_removed_and_cancel_writes_nothing() {
    let (mut rt, _, tags) = runtime();
    rt.update(|s, _| (0..2).for_each(|a| s.select_album(a, None, false)));
    settle(&mut rt);
    click(&mut rt, "bulk-edit");
    click(&mut rt, &format!("bulk-property-{}", tags.id));
    type_text(&mut rt, "Late");
    press(&mut rt, Key::Enter);
    type_text(&mut rt, "Loud");
    let b = rt.state.bulk.as_ref().unwrap();
    assert_eq!((b.tally(Effect::Add), b.tally(Effect::Replace)), (2, 0), "text not yet entered counts too");
    assert!(rt.find("bulk-existing").is_none(), "nothing is replaced");
    click(&mut rt, "bulk-cancel");
    assert_eq!(value(&rt, 0, tags), ["Live"]);
    assert!(rt.state.properties.value_id(tags, "Late").is_none());

    click(&mut rt, "bulk-edit");
    click(&mut rt, &format!("bulk-property-{}", tags.id));
    type_text(&mut rt, "Late");
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Enter);
    assert_eq!(value(&rt, 0, tags), ["Late", "Live"], "Enter, Enter, then Enter on the button");
    assert_eq!(value(&rt, 1, tags), ["Late"]);

    click(&mut rt, "bulk-edit");
    click(&mut rt, "items");
    click(&mut rt, "bulk-name");
    click(&mut rt, &format!("bulk-property-{}", tags.id));
    assert_eq!(rt.state.bulk_value_matches(), ["Late", "Live"]);
    type_text(&mut rt, "live");
    assert_eq!(rt.state.bulk.as_ref().unwrap().changes(), 1);
    click(&mut rt, "bulk-apply");
    assert_eq!(value(&rt, 0, tags), ["Late"]);
}

#[test]
fn a_new_property_can_be_made_for_the_selection_and_undo_takes_it_away() {
    let (mut rt, ..) = runtime();
    rt.update(|s, _| s.select_all_albums());
    settle(&mut rt);
    click(&mut rt, "bulk-edit");
    type_text(&mut rt, "Rating");
    press(&mut rt, Key::Enter);
    assert!(rt.state.named_property("Rating").is_none(), "not before it's applied");
    rt.update(|s, _| s.set_bulk_kind(Kind::Number));
    settle(&mut rt);
    click(&mut rt, "bulk-value");
    type_text(&mut rt, "high");
    assert!(rt.find("bulk-error").is_some());
    for _ in 0..4 {
        press(&mut rt, Key::Backspace);
    }
    type_text(&mut rt, "8");
    click(&mut rt, "bulk-apply");
    let rating = rt.state.named_property("Rating").unwrap();
    assert_eq!(rating.kind, Kind::Number);
    assert!((0..rt.state.albums().len()).all(|a| value(&rt, a, rating) == ["8"]));
    click(&mut rt, "bulk-undo");
    assert!(rt.state.named_property("Rating").is_none());

    // Removing a property from the selection leaves it on the others.
    let season = rt.state.named_property("Season").unwrap();
    rt.update(|s, _| {
        s.clear_selection();
        s.select_album(0, None, false);
        s.open_bulk();
        s.set_bulk_mode(crate::app::bulk::BulkMode::RemoveProperty);
        s.pick_bulk_property(season);
        assert_eq!(s.bulk.as_ref().unwrap().tally(Effect::Remove), 1);
        s.apply_bulk();
    });
    assert!(!rt.state.albums()[0].properties.fields().any(|f| f == season));
    assert_eq!(value(&rt, 1, season), ["Summer"]);
}

#[test]
fn checkboxes_stay_clear_of_the_covers_in_both_layouts() {
    let (mut rt, ..) = runtime();
    let rect = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect;
    let a = rt.state.shown_albums[0];
    let before = rect(&rt, &format!("a{a}"));
    click(&mut rt, &format!("select{a}"));
    assert_eq!(selected(&rt), [a]);
    assert_eq!(rect(&rt, &format!("a{a}")), before, "starting to select moves nothing");
    let (cover, tick) = (rect(&rt, &format!("cover{a}")), rect(&rt, &format!("select{a}")));
    assert!(tick[1] >= cover[1] + cover[3], "under the cover: {tick:?} {cover:?}");
    assert!((tick[0] + tick[2] - cover[0] - cover[2]).abs() < 5.0, "at the card's right edge");
    click(&mut rt, "list");
    let (cover, tick, card) = (rect(&rt, &format!("cover{a}")), rect(&rt, &format!("select{a}")), rect(&rt, &format!("a{a}")));
    assert!(tick[0] > cover[0] + cover[2] && card[0] + card[2] - tick[0] - tick[2] < 20.0, "the card's right: {tick:?} {card:?}");
    assert!(tick[1] - card[1] < 20.0, "and top");
    click(&mut rt, &format!("select{a}"));
    assert!(selected(&rt).is_empty());
    // Anywhere on the header works, not just the box.
    let head = rect(&rt, &format!("album{a}-head"));
    let (x, y) = (head[0] + head[2] * 0.7, head[1] + head[3] * 0.6);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(selected(&rt), [a]);
}

#[test]
fn a_grid_cards_play_button_is_centred_on_its_cover() {
    let (mut rt, ..) = runtime();
    let a = rt.state.shown_albums[0];
    let all = rt.elements();
    let cover = all.iter().find(|e| e.key.as_deref() == Some(&format!("cover{a}"))).unwrap().rect;
    let play = all.iter().find(|e| e.key.as_deref() == Some("play") && e.path.contains(&format!("/cover{a}/"))).unwrap().rect;
    for i in [0, 1] {
        assert!((play[i] + play[i + 2] / 2.0 - cover[i] - cover[i + 2] / 2.0).abs() < 0.5, "{play:?} {cover:?}");
    }
    // Beside the button the cover still opens the album.
    let (x, y) = (cover[0] + 8.0, cover[1] + 8.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.state.current.is_none() && matches!(rt.state.page, Page::Album(_)));
}
