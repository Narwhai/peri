//! The toolbar driven headlessly: views, sort, group and filter popovers.

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::app::{App, Output, Row, header_key, row_key};
use crate::query::filter::{Conjunction, Node, Operator};
use crate::query::property::Property;
use crate::query::store::Store;
use crate::query::view::{Direction, View};
use crate::view::view;

fn runtime() -> Runtime<App> {
    let mut app = App::new(Output::Silent, Store::memory());
    crate::scene_library(&mut app);
    let mut rt = Runtime::new(app, view, (980.0, 640.0), Env::new(true, 1.0));
    rt.on_key = Some(crate::app::on_key);
    rt.poll = Some(crate::app::poll);
    rt.frame(0.0);
    settle(&mut rt);
    rt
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

/// Drags the element keyed `key` by `dy` points, in steps as a hand moves.
fn drag_down(rt: &mut Runtime<App>, key: &str, dy: f32) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.pointer_down(x, y);
    for step in 1..=4 {
        rt.pointer_move(x, y + dy * step as f32 / 4.0);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x, y + dy);
    settle(rt);
}

fn type_text(rt: &mut Runtime<App>, text: &str) {
    for c in text.chars() {
        rt.key(KeyEvent { key: Key::Text(c.to_string()), mods: Mods::default() });
    }
    settle(rt);
}

/// Picks `option` from the select keyed `key`, scrolling the listbox to it first.
fn choose(rt: &mut Runtime<App>, key: &str, option: &str) {
    click(rt, &format!("{key}-trigger"));
    let find = |rt: &Runtime<App>| {
        rt.elements()
            .into_iter()
            .find(|e| e.role == "option" && e.label.as_deref() == Some(option) && e.path.contains(&format!("{key}-content")))
            .unwrap_or_else(|| panic!("{key} has no option {option}"))
    };
    let row = find(rt);
    if row.visible[3] < row.rect[3] {
        let [x, y, w, _] = row.rect;
        let list = rt.elements().into_iter().find(|e| e.path.ends_with(&format!("{key}-content"))).expect("the listbox");
        rt.wheel(x + w / 2.0, list.rect[1] + 10.0, -(y - list.rect[1]));
        settle(rt);
    }
    let row = find(rt);
    let [x, y, w, h] = row.visible;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    settle(rt);
}

fn titles(rt: &Runtime<App>) -> Vec<String> {
    rt.state.filtered.iter().map(|&i| rt.state.tracks()[i].title.clone()).collect()
}

#[test]
fn building_a_filter_from_the_popover_narrows_the_list() {
    let mut rt = runtime();
    click(&mut rt, "filter");
    click(&mut rt, "add-filter");
    // A new condition starts as `Genre has …`, matching everything until it has a value.
    assert_eq!(rt.state.filtered.len(), 13);
    click(&mut rt, "cond-0-value");
    type_text(&mut rt, "ambient");
    assert_eq!(rt.state.filtered.len(), 7, "Laraaji and Nils Frahm are ambient");
    choose(&mut rt, "cond-0-prop", "Year");
    assert_eq!(rt.state.filtered.len(), 13, "a year can't be `ambient`, so the filter waits");
    choose(&mut rt, "cond-0-op", "≥");
    click(&mut rt, "cond-0-value");
    rt.update(|s, _| {
        let edit = s.filter_edits.get_mut(&vec![0]).expect("the value editor");
        edit.text.clear();
        edit.anchor = 0;
        edit.focus = 0;
    });
    type_text(&mut rt, "2020");
    let Node::Condition(c) = &rt.state.views.active().filter.children[0] else { panic!("a condition") };
    assert_eq!((c.property, c.op, c.value.as_str()), (Property::Year, Operator::Ge, "2020"));
    assert_eq!(titles(&rt), ["Mary", "Change", "New Jeans", "Super Shy", "ETA", "Cool With You"]);
    assert_eq!(rt.elements().into_iter().find(|e| e.key.as_deref() == Some("filter")).and_then(|e| e.label).as_deref(), Some("1 filter"));
    assert_eq!(result_count(&rt), "6 Songs");
}

fn result_count(rt: &Runtime<App>) -> String {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some("result-count")).and_then(|e| e.text).expect("the result count")
}

#[test]
fn the_toolbar_counts_the_views_songs_or_releases() {
    let mut rt = runtime();
    assert_eq!(result_count(&rt), "13 Songs");
    click(&mut rt, "albums");
    assert_eq!(result_count(&rt), format!("{} Releases", rt.state.shown_albums.len()));
}

#[test]
fn play_queues_the_views_songs_in_order_including_collapsed_groups() {
    let mut rt = runtime();
    click(&mut rt, "group");
    click(&mut rt, "add-group");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    click(&mut rt, &header_key(0));
    let order = rt.state.filtered.clone();
    rt.state.shuffle = true;
    click(&mut rt, "play-view");
    assert_eq!(rt.state.current, Some(order[0]), "the view's first song, even though its group is collapsed");
    assert!(!rt.state.shuffle, "Play plays in order");
    let mut played = vec![order[0]];
    for _ in 1..order.len() {
        click(&mut rt, "next");
        played.push(rt.state.current.expect("playing"));
    }
    assert_eq!(played, order, "every song of the view, once, in its order");
}

#[test]
fn play_in_an_album_view_queues_its_albums_songs() {
    let mut rt = runtime();
    click(&mut rt, "albums");
    click(&mut rt, "play-view");
    let first_album = rt.state.shown_albums[0];
    assert_eq!(rt.state.current, rt.state.albums()[first_album].tracks.first().copied());
}

#[test]
fn play_is_disabled_while_the_view_is_empty() {
    let mut rt = runtime();
    click(&mut rt, "filter");
    click(&mut rt, "add-filter");
    choose(&mut rt, "cond-0-prop", "Year");
    click(&mut rt, "cond-0-value");
    type_text(&mut rt, "1000");
    choose(&mut rt, "cond-0-op", "<");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    assert!(rt.state.filtered.is_empty());
    assert_eq!(result_count(&rt), "0 Songs");
    assert!(rt.find("play-view").is_some(), "shown, though disabled");
    click(&mut rt, "play-view");
    assert_eq!(rt.state.current, None);
}

#[test]
fn the_views_menu_plays_a_view_without_opening_it() {
    let mut rt = runtime();
    rt.update(|s, _| {
        let mut short = crate::query::view::View::new("Reversed".to_string());
        short.sorts.push(crate::query::view::Sort { property: Property::Title, direction: Direction::Desc });
        s.views.list.push(short);
    });
    let expected = rt.state.view_songs(1);
    click(&mut rt, "views");
    click(&mut rt, "play-view1");
    assert_eq!(rt.state.views.active, 0, "the open view stays open");
    assert_eq!(rt.state.panel, None, "the menu closes");
    assert_eq!(rt.state.current, Some(expected[0]));
    click(&mut rt, "next");
    assert_eq!(rt.state.current, Some(expected[1]), "Next follows the played view, not the open one");
}

#[test]
fn a_narrow_window_shows_the_toolbar_buttons_as_icons_with_their_labels_as_tooltips() {
    let mut rt = runtime();
    rt.set_viewport((1240.0, 640.0), 1.0);
    settle(&mut rt);
    let shows_label = |rt: &Runtime<App>| rt.elements().into_iter().any(|e| e.path.contains("sort") && e.key.as_deref() == Some("label"));
    assert!(shows_label(&rt), "1240 wide: Sort shows its label");
    rt.set_viewport((720.0, 640.0), 1.0);
    settle(&mut rt);
    assert!(!shows_label(&rt), "720 wide: Sort is an icon");
    let sort = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("sort")).expect("Sort");
    assert_eq!((sort.label.as_deref(), sort.help.as_deref()), (Some("Sort"), Some("Sort")));
    for key in ["play-view", "filter", "sort", "group", "columns"] {
        let [x, _, w, _] = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).expect(key).rect;
        assert!(x + w <= 720.5, "{key} stays in the window");
    }
}

#[test]
fn nested_groups_are_added_switched_and_removed() {
    let mut rt = runtime();
    click(&mut rt, "filter");
    click(&mut rt, "add-group");
    assert!(matches!(&rt.state.views.active().filter.children[0], Node::Group(g) if g.conjunction == Conjunction::Or));
    choose(&mut rt, "conj-0", "None of the following are true");
    click(&mut rt, "cond-0-0-value");
    type_text(&mut rt, "pop");
    assert!(titles(&rt).iter().all(|t| !["New Jeans", "ETA"].contains(&t.as_str())), "none of: genre has pop");
    assert_eq!(rt.state.filtered.len(), 9);
    click(&mut rt, "group-0-remove");
    assert!(rt.state.views.active().filter.children.is_empty());
    assert_eq!(rt.state.filtered.len(), 13);
}

#[test]
fn grouping_shows_sticky_headers_that_collapse_and_next_follows_the_view() {
    let mut rt = runtime();
    click(&mut rt, "group");
    click(&mut rt, "add-group");
    choose(&mut rt, "group-prop", "Genre");
    click(&mut rt, "group-dir");
    assert_eq!(rt.state.views.active().group_by.map(|g| g.direction), Some(Direction::Desc));
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    assert_eq!(rt.state.panel, None, "Escape closes the popover");
    let titles: Vec<&str> = rt.state.sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Pop", "New Age", "K-Pop", "Folk", "Electronic", "Ambient"]);

    // Collapse Pop: its songs leave the list, the header stays.
    click(&mut rt, &header_key(0));
    assert!(rt.state.rows.iter().all(|r| !matches!(r, Row::Track { section: Some(0), .. })));
    assert!(rt.find(&header_key(0)).is_some());

    // Play the first New Age song; Next walks the view's order: the rest of New Age, then K-Pop.
    let first = rt.state.sections[1].items[0];
    rt.update(|s, tx| s.play_index(first, tx));
    let mut played = vec![rt.state.tracks()[first].title.clone()];
    for _ in 0..3 {
        click(&mut rt, "next");
        played.push(rt.state.tracks()[rt.state.current.expect("playing")].title.clone());
    }
    // The K-Pop songs already played in Pop, so the next song is Folk's first.
    assert_eq!(played, ["The Dance #1", "The Dance #2", "Meditation #1", "Mary"], "a song plays once, in its first group");
    assert!(rt.find(&row_key(first, Some(1))).is_some());
}

#[test]
fn sorts_are_added_reordered_and_flipped_from_the_popover() {
    let mut rt = runtime();
    click(&mut rt, "sort");
    click(&mut rt, "add-sort");
    choose(&mut rt, "sort0-prop", "Duration");
    assert_eq!(titles(&rt)[0], "New Jeans", "shortest first");
    click(&mut rt, "sort0-dir");
    assert_eq!(titles(&rt)[0], "Meditation #1", "longest first");
    click(&mut rt, "add-sort");
    choose(&mut rt, "sort1-prop", "Year");
    drag_down(&mut rt, "sort1-handle", -36.0);
    let sorts = &rt.state.views.active().sorts;
    assert_eq!((sorts[0].property, sorts[1].property), (Property::Year, Property::Duration));
    assert_eq!(titles(&rt)[0], "Meditation #1", "1980 first, then the longest of them");
    click(&mut rt, "sort0-remove");
    click(&mut rt, "sort0-remove");
    assert_eq!(rt.state.filtered, (0..13).collect::<Vec<_>>(), "no sorts: library order");
}

#[test]
fn views_are_created_renamed_switched_duplicated_and_deleted() {
    let mut rt = runtime();
    click(&mut rt, "group");
    click(&mut rt, "add-group");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);

    click(&mut rt, "views");
    click(&mut rt, "add-view");
    assert_eq!(rt.state.views.active, 1);
    assert!(rt.state.views.active().group_by.is_none(), "a new view starts flat");
    assert!(rt.state.sections.is_empty());
    // The new view's name is selected for renaming: typing replaces it.
    type_text(&mut rt, "Short songs");
    rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
    settle(&mut rt);
    assert_eq!(rt.state.views.list[1].name, "Short songs");

    click(&mut rt, "view0");
    assert_eq!(rt.state.views.active, 0);
    assert!(!rt.state.sections.is_empty(), "back to the grouped view");

    click(&mut rt, "views");
    click(&mut rt, "duplicate0");
    assert_eq!(rt.state.views.list.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["All songs", "All songs copy", "Short songs"]);
    assert!(rt.state.views.list[1].group_by.is_some());
    click(&mut rt, "delete0");
    assert_eq!(rt.state.views.list.len(), 2);
    assert_eq!(rt.state.views.active().name, "All songs copy", "deleting the active view moves to its neighbour");
}

#[test]
fn views_save_as_they_change_and_load_on_the_next_launch() {
    let dir = std::env::temp_dir().join(format!("peri-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("prefs.json");
    let mut app = App::new(Output::Silent, Store::at(&file));
    crate::scene_library(&mut app);
    let mut rt = Runtime::new(app, view, (980.0, 640.0), Env::new(true, 1.0));
    rt.frame(0.0);
    click(&mut rt, "group");
    click(&mut rt, "add-group");
    choose(&mut rt, "group-prop", "Year");

    let mut next = App::new(Output::Silent, Store::at(&file));
    crate::scene_library(&mut next);
    assert_eq!(next.views.active().group_by.map(|g| g.property), Some(Property::Year));
    assert_eq!(next.sections.first().map(|s| s.title.as_str()), Some("1980"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn slash_focuses_search_and_then_types_in_it() {
    let mut rt = runtime();
    type_text(&mut rt, "/");
    assert!(rt.state.search.focused, "/ focuses the search field");
    assert_eq!(rt.state.search.text, "", "the / that focused it isn't typed");
    type_text(&mut rt, "a/b");
    assert_eq!(rt.state.search.text, "a/b", "in the field, / types");
}

/// Types `query` into the view search box, focusing it first.
fn search_view(rt: &mut Runtime<App>, query: &str) {
    click(rt, "view-search");
    type_text(rt, query);
}

fn sorted(mut titles: Vec<String>) -> Vec<String> {
    titles.sort();
    titles
}

#[test]
fn the_view_search_narrows_songs_by_title_and_shown_columns_and_play_plays_them() {
    let mut rt = runtime();
    search_view(&mut rt, "laraaji");
    assert_eq!(sorted(titles(&rt)), ["Change", "Mary", "Meditation #1", "The Dance #1", "The Dance #2"], "artist is a shown column");
    assert_eq!(result_count(&rt), "5 Songs");
    let expected = rt.state.filtered.clone();
    click(&mut rt, "play-view");
    let mut played = vec![rt.state.current.expect("playing")];
    for _ in 1..expected.len() {
        click(&mut rt, "next");
        played.push(rt.state.current.expect("playing"));
    }
    assert_eq!(played, expected, "Play plays only the matching songs");
}

#[test]
fn the_view_search_ignores_properties_not_in_the_columns_until_they_are_shown() {
    let mut rt = runtime();
    search_view(&mut rt, "ambient");
    assert!(rt.state.filtered.is_empty(), "Genre isn't a shown column");
    assert_eq!(result_count(&rt), "0 Songs");
    rt.update(|s, _| {
        s.views.active_mut().columns.push(Property::Genre);
        s.refilter();
    });
    assert_eq!(rt.state.filtered.len(), 7, "Laraaji and Nils Frahm are ambient");
}

#[test]
fn the_view_search_ands_words_across_fields_and_ignores_case() {
    let mut rt = runtime();
    search_view(&mut rt, "DANCE   laraaji");
    assert_eq!(titles(&rt), ["The Dance #1", "The Dance #2"], "title and artist");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    search_view(&mut rt, "dance nils");
    assert!(rt.state.filtered.is_empty(), "no song is a Dance by Nils Frahm");
}

/// Every control in the toolbar, left to right, without overlapping or leaving the window; and
/// how far the view search's middle is from the window's.
fn toolbar_spread(rt: &Runtime<App>, width: f32, keys: &[&str]) -> f32 {
    let elements = rt.elements();
    let bar = elements.iter().find(|e| e.key.as_deref() == Some("toolbar")).expect("the toolbar");
    let rect = |key: &str| elements.iter().find(|e| e.key.as_deref() == Some(key) && e.path.starts_with(&bar.path)).unwrap_or_else(|| panic!("no {key} at {width}")).rect;
    let mut end = 0.0;
    for key in keys {
        let [x, _, w, _] = rect(key);
        assert!(x >= end - 0.5, "{key} starts at {x}, over what ends at {end}, {width} wide");
        end = x + w;
    }
    assert!(end <= width + 0.5, "the toolbar ends at {end} of {width}");
    let [x, _, w, _] = rect("view-search");
    (x + w / 2.0 - width / 2.0).abs()
}

#[test]
fn the_view_search_is_centred_between_the_view_and_the_tools_that_shape_it() {
    let songs = ["views", "mode", "play-view", "view-search", "filter", "sort", "group", "columns"];
    let list = [&songs[..], &["layout"]].concat();
    let grid = [&songs[..7], &["card-size-control", "layout"]].concat();
    for width in [720.0, 860.0, 980.0, 1199.0, 1240.0, 1440.0, 1900.0] {
        let mut rt = runtime();
        rt.set_viewport((width, 640.0), 1.0);
        settle(&mut rt);
        let mut off = vec![toolbar_spread(&rt, width, &songs)];
        click(&mut rt, "albums");
        off.push(match width {
            w if w < 860.0 => toolbar_spread(&rt, width, &[&songs[..7], &["layout"]].concat()),
            _ => toolbar_spread(&rt, width, &grid),
        });
        assert!(rt.find("columns").is_none(), "a grid has no columns");
        click(&mut rt, "layout/list");
        off.push(toolbar_spread(&rt, width, &list));
        assert!(rt.find("card-size-control").is_none(), "a list has no card size");
        if width >= 980.0 {
            assert!(off.iter().all(|o| *o < 1.0), "centred at {width}: {off:?}");
        }
    }
}

#[test]
fn the_view_search_narrows_to_stay_centred_at_the_default_window_size() {
    let mut rt = runtime();
    rt.update(|s, _| {
        s.views.active_mut().name = "All my albums".into();
        s.views.active_mut().set_mode(crate::query::property::Mode::Albums);
        s.set_card_size(200.0, true);
        s.views_changed();
    });
    settle(&mut rt);
    assert!(rt.find("card-size-default").is_some(), "the default button shows");
    let off = toolbar_spread(&rt, 980.0, &["views", "mode", "play-view", "view-search", "filter", "sort", "group", "card-size-control", "layout"]);
    let search = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("view-search")).unwrap().rect;
    assert!(off < 1.0, "{off} off centre, {search:?}");
    assert!((130.0..180.0).contains(&search[2]), "narrowed: {search:?}");
}

#[test]
fn long_names_and_labels_give_way_before_the_toolbar_overflows() {
    use crate::query::view::{GroupBy, Sort};
    for width in [720.0, 860.0, 980.0, 1200.0, 1320.0, 1400.0, 1450.0, 1900.0] {
        let mut rt = runtime();
        rt.set_viewport((width, 640.0), 1.0);
        rt.update(|s, _| {
            let view = s.views.active_mut();
            view.name = "Everything I still mean to listen to properly".into();
            view.set_mode(crate::query::property::Mode::Albums);
            view.sorts = vec![Sort { property: Property::OriginalReleaseDate, direction: Direction::Asc }];
            view.group_by = Some(GroupBy { property: Property::OriginalReleaseDate, direction: Direction::Asc });
            s.views_changed();
            // Its own card size brings up "Set as default".
            s.set_card_size(300.0, true);
        });
        settle(&mut rt);
        toolbar_spread(&rt, width, &["views", "mode", "play-view", "view-search", "filter", "sort", "group", "layout"]);
        click(&mut rt, "layout/list");
        toolbar_spread(&rt, width, &["views", "mode", "play-view", "view-search", "filter", "sort", "group", "columns", "layout"]);
    }
}

#[test]
fn a_new_card_size_doesnt_move_the_slider_being_dragged() {
    let mut rt = runtime();
    rt.set_viewport((1440.0, 640.0), 1.0);
    click(&mut rt, "albums");
    let at = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("card-size")).expect("the slider").rect;
    let before = at(&rt);
    click(&mut rt, "card-size");
    assert!(rt.find("card-size-default").is_some());
    let after = at(&rt);
    assert!((after[0] - before[0]).abs() < 0.5 && after[2] == before[2], "{before:?} to {after:?}");
}

#[test]
fn the_view_search_filters_albums_in_the_album_grid() {
    let mut rt = runtime();
    click(&mut rt, "albums");
    search_view(&mut rt, "laraaji");
    let album = |rt: &Runtime<App>, title: &str| rt.state.albums().iter().position(|a| a.title == title).expect("the album");
    let mut shown = rt.state.shown_albums.clone();
    shown.sort();
    let mut expected = vec![album(&rt, "Day of Radiance"), album(&rt, "Live Sessions")];
    expected.sort();
    assert_eq!(shown, expected, "albums by Laraaji, or with him in their artists");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    search_view(&mut rt, "live");
    assert_eq!(rt.state.shown_albums, [album(&rt, "Live Sessions")]);
}

#[test]
fn switching_views_or_modes_clears_the_view_search() {
    let mut rt = runtime();
    rt.update(|s, _| s.views.list.push(View::new("Other")));
    search_view(&mut rt, "laraaji");
    click(&mut rt, "views");
    click(&mut rt, "view1");
    assert_eq!(rt.state.view_search.text, "", "a new view starts unsearched");
    assert_eq!(rt.state.filtered.len(), 13);

    search_view(&mut rt, "laraaji");
    click(&mut rt, "albums");
    assert_eq!(rt.state.view_search.text, "", "switching modes clears it");
    assert_eq!(rt.state.shown_albums.len(), rt.state.albums().len());
}

#[test]
fn the_view_search_is_absent_off_the_library_page() {
    let mut rt = runtime();
    assert!(rt.find("view-search").is_some());
    rt.update(|s, tx| s.show_album(0, tx));
    settle(&mut rt);
    assert!(rt.find("view-search").is_none(), "an album page has no view search");
    assert!(rt.find("play-view").is_none());
}

/// The keys of the song rows in the album card for album `title`, in order.
fn card_track_keys(rt: &Runtime<App>, title: &str) -> Vec<String> {
    let album = rt.state.albums().iter().position(|a| a.title == title).expect("the album");
    let card = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(&crate::app::album_key(album, None))).expect("the album's card");
    let mut keys: Vec<(f32, String)> = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with('t') && k[1..].parse::<usize>().is_ok()) && e.path.starts_with(&card.path))
        .map(|e| (e.rect[1], e.key.unwrap_or_default()))
        .collect();
    keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    keys.into_iter().map(|(_, k)| k).collect()
}

#[test]
fn the_view_search_in_an_album_list_shows_only_albums_with_matching_songs_and_their_matching_songs() {
    let mut rt = runtime();
    click(&mut rt, "albums");
    click(&mut rt, "list");
    search_view(&mut rt, "dance");
    let dance = rt.state.albums().iter().position(|a| a.title == "Day of Radiance").expect("the album");
    assert_eq!(rt.state.shown_albums, [dance], "only the album with the Dance songs");
    assert_eq!(sorted(titles(&rt)), ["The Dance #1", "The Dance #2"], "filtered holds the matching songs only");
    assert_eq!(card_track_keys(&rt, "Day of Radiance"), [format!("t{}", rt.state.filtered[0]), format!("t{}", rt.state.filtered[1])]);
    assert_eq!(result_count(&rt), "1 Release");
    assert!(rt.find(&format!("t{}", rt.state.tracks().iter().position(|t| t.title == "Meditation #1").expect("a song"))).is_none(), "the other songs are unlisted");
}

#[test]
fn an_album_title_matches_nothing_in_an_album_list_until_album_is_a_column() {
    let mut rt = runtime();
    click(&mut rt, "albums");
    click(&mut rt, "list");
    // Album is a default column, so take it out first.
    rt.update(|s, _| {
        s.views.active_mut().columns.retain(|&c| c != Property::Album);
        s.refilter();
    });
    search_view(&mut rt, "radiance");
    assert!(rt.state.shown_albums.is_empty(), "Album isn't a column, so no song matches");
    assert!(rt.state.filtered.is_empty());
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    rt.update(|s, _| {
        s.views.active_mut().columns.push(Property::Album);
        s.refilter();
    });
    search_view(&mut rt, "radiance");
    assert_eq!(rt.state.shown_albums.len(), 1, "Day of Radiance");
    assert_eq!(card_track_keys(&rt, "Day of Radiance").len(), 3, "all of its songs match");
}

#[test]
fn clearing_the_view_search_restores_every_song_in_an_album_list() {
    let mut rt = runtime();
    click(&mut rt, "albums");
    click(&mut rt, "list");
    search_view(&mut rt, "dance");
    assert_eq!(card_track_keys(&rt, "Day of Radiance").len(), 2);
    click(&mut rt, "view-search");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    assert!(rt.state.view_matches.is_none());
    assert_eq!(card_track_keys(&rt, "Day of Radiance").len(), 3);
    assert_eq!(rt.state.shown_albums.len(), rt.state.albums().len());
}

#[test]
fn a_searched_album_cards_play_button_still_plays_the_whole_album() {
    let mut rt = runtime();
    click(&mut rt, "albums");
    click(&mut rt, "list");
    search_view(&mut rt, "dance");
    let album = rt.state.albums().iter().position(|a| a.title == "Day of Radiance").expect("the album");
    let whole = rt.state.albums()[album].tracks.clone();
    click(&mut rt, "play-album");
    assert_eq!(rt.state.current, whole.first().copied());
    let mut played = vec![rt.state.current.expect("playing")];
    for _ in 1..whole.len() {
        click(&mut rt, "next");
        played.push(rt.state.current.expect("playing"));
    }
    assert_eq!(played, whole, "all three songs, though only two match");
}

#[test]
fn album_properties_can_be_defined_edited_and_queried() {
    let mut rt = runtime();
    click(&mut rt, "mode/albums");
    click(&mut rt, "a1");
    click(&mut rt, "page-add-property");
    let enter = |rt: &mut Runtime<App>, value: &str| {
        click(rt, "property-input");
        type_text(rt, value);
        rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
        settle(rt);
    };
    assert!(rt.find("property-row-1").is_none());
    assert!(rt.find("add-row").is_some());
    click(&mut rt, "property-1");
    assert!(rt.find("property-row-2").is_none());
    enter(&mut rt, "Album of the year 2025");
    enter(&mut rt, "Favorite");
    enter(&mut rt, "favorite");
    click(&mut rt, "property-remove-1-1");
    click(&mut rt, "page-add-property");
    enter(&mut rt, "Season");
    enter(&mut rt, "Fall");
    click(&mut rt, "property-value-3");
    type_text(&mut rt, "Winter");
    press(&mut rt, Key::Enter);
    click(&mut rt, "page-add-property");
    click(&mut rt, "property-2");
    enter(&mut rt, "Melancholic");
    enter(&mut rt, "Reflective");
    click(&mut rt, "page-add-property");
    type_text(&mut rt, "Occasion");
    click(&mut rt, "property-type");
    click(&mut rt, "property-kind/list");
    enter(&mut rt, "Travel");
    enter(&mut rt, "Morning");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    assert!(rt.find("property-input").is_none());
    for (id, expected) in [
        ("1-0", "Album of the year 2025"), ("3", "Winter"), ("2-0", "Melancholic"), ("2-1", "Reflective"), ("4-0", "Morning"), ("4-1", "Travel"),
    ] {
        let key = format!("fact-property-{id}");
        assert_eq!(rt.elements().iter().find(|e| e.key.as_ref() == Some(&key)).and_then(|e| e.text.as_deref()), Some(expected));
    }
    click(&mut rt, "back");
    click(&mut rt, "group");
    click(&mut rt, "add-group");
    choose(&mut rt, "group-prop", "Occasion");
    assert_eq!(rt.state.sections.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Morning", "Travel", "No occasion"]);
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    click(&mut rt, "filter");
    click(&mut rt, "add-filter");
    choose(&mut rt, "cond-0-prop", "Tags");
    click(&mut rt, "cond-0-value");
    type_text(&mut rt, "album of the year 2025");
    assert_eq!(rt.state.shown_albums, [1]);
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    click(&mut rt, "mode/songs");
    assert_eq!(rt.state.filtered, rt.state.albums()[1].tracks, "the songs inherit their album's properties");
}

#[test]
fn song_views_sort_group_and_search_by_user_defined_album_columns() {
    use crate::app::property_editor::Edit;
    let mut rt = runtime();
    rt.update(|s, _| {
        let field = s.properties.define(None, "Occasion", crate::query::property::Kind::Text).unwrap();
        for (album, value) in [("Get Up", "Travel"), ("Spaces", "Morning")] {
            s.open_properties(s.albums().iter().position(|a| a.title == album).unwrap());
            s.edit_property(Edit::Values(field));
            s.change_property(value, false);
        }
        s.property_editor = None;
    });
    settle(&mut rt);
    click(&mut rt, "columns");
    let occasion = rt.state.named_property("Occasion").unwrap();
    click(&mut rt, &format!("column-custom-{}", occasion.id));
    let close = |rt: &mut Runtime<App>| {
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        settle(rt);
    };
    close(&mut rt);
    click(&mut rt, "sort");
    click(&mut rt, "add-sort");
    choose(&mut rt, "sort0-prop", "Occasion");
    assert_eq!(titles(&rt)[0], "An Aborted Beginning");
    click(&mut rt, "sort0-dir");
    assert_eq!(titles(&rt)[0], "New Jeans");
    close(&mut rt);
    click(&mut rt, "group");
    click(&mut rt, "add-group");
    choose(&mut rt, "group-prop", "Occasion");
    assert_eq!(rt.state.sections.iter().map(|g| (g.title.as_str(), g.items.len())).collect::<Vec<_>>(), [("Morning", 4), ("Travel", 4), ("No occasion", 5)]);
    close(&mut rt);
    search_view(&mut rt, "travel");
    assert_eq!(titles(&rt), ["New Jeans", "Super Shy", "ETA", "Cool With You"]);
}

#[test]
fn property_table_suggests_only_values_of_the_selected_field_and_removes_rows_per_album() {
    let mut rt = runtime();
    let mood = rt.state.properties.definitions[1].field;
    let season = rt.state.properties.define(None, "Season", crate::query::property::Kind::Text).unwrap();
    rt.update(|s, tx| {
        s.open_properties(0);
        s.add_property(season);
        s.change_property("Winter", false);
        s.add_property(mood);
        s.change_property("Wistful", false);
        s.show_album(1, tx);
    });
    settle(&mut rt);
    click(&mut rt, "page-add-property");
    click(&mut rt, "property-3");
    click(&mut rt, "property-input");
    type_text(&mut rt, "wi");
    assert_eq!(rt.state.property_editor.as_ref().unwrap().suggestions(), ["Winter"]);
    for key in [Key::Down, Key::Enter] {
        rt.key(KeyEvent { key, mods: Mods::default() });
        settle(&mut rt);
    }
    assert_eq!(rt.state.albums()[1].properties.get(season), ["Winter"]);
    click(&mut rt, "page-add-property");
    assert!(rt.find("property-3").is_none(), "already assigned");
    press(&mut rt, Key::Escape);
    click(&mut rt, "property-drop-3");
    click(&mut rt, "property-confirm");
    assert!(rt.find("property-row-3").is_none());
    assert_eq!(rt.state.albums()[0].properties.get(season), ["Winter"]);
    click(&mut rt, "page-add-property");
    type_text(&mut rt, "First heard");
    press(&mut rt, Key::Tab);
    click(&mut rt, "property-kind/datetime");
    type_text(&mut rt, "invalid");
    press(&mut rt, Key::Enter);
    assert!(rt.find("property-error").is_some());
    let f = rt.state.properties.definitions.last().unwrap().field;
    assert_eq!(f.kind, crate::query::property::Kind::DateTime);
    assert!(rt.state.albums()[1].properties.get(f).is_empty());
}

fn press(rt: &mut Runtime<App>, key: Key) {
    rt.key(key.into());
    settle(rt);
}

#[test]
fn both_default_properties_can_be_deleted_from_the_picker() {
    let mut rt = runtime();
    rt.update(|s, tx| s.show_album(0, tx));
    settle(&mut rt);
    for id in [1, 2] {
        click(&mut rt, "page-add-property");
        click(&mut rt, &format!("property-manage-{id}"));
        click(&mut rt, "manager-delete-field");
        click(&mut rt, "manager-confirm");
        rt.update(|s, _| s.close_property_manager());
        settle(&mut rt);
        assert!(!rt.state.properties.definitions.iter().any(|d| d.field.id == id));
    }
    click(&mut rt, "page-add-property");
    assert!(rt.find("property-menu").is_none());
    type_text(&mut rt, "Season");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.properties.definitions.len(), 1);
    assert_eq!(rt.state.properties.definitions[0].name, "Season");
}

#[test]
fn property_name_filters_and_advances_without_an_extra_click() {
    let mut rt = runtime();
    rt.update(|s, tx| s.show_album(1, tx));
    settle(&mut rt);
    click(&mut rt, "page-add-property");
    assert!(rt.find("property-1").is_some() && rt.find("property-2").is_some());
    assert!(rt.find("property-submit").is_none());
    type_text(&mut rt, "oO");
    assert!(rt.find("property-1").is_none() && rt.find("property-2").is_some());
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert!(rt.find("property-menu").is_none());
    type_text(&mut rt, "Calm");
    press(&mut rt, Key::Enter);
    let mood = rt.state.properties.definitions[1].field;
    assert_eq!(rt.state.albums()[1].properties.get(mood), ["Calm"]);

    click(&mut rt, "page-add-property");
    type_text(&mut rt, "mOOD");
    press(&mut rt, Key::Tab);
    assert_eq!(rt.state.albums()[1].properties.fields().count(), 1);
    assert_eq!(rt.state.properties.definitions.len(), 2);
    assert_eq!(rt.state.albums()[1].properties.get(mood), ["Calm"]);

    click(&mut rt, "page-add-property");
    type_text(&mut rt, "tAgS");
    press(&mut rt, Key::Tab);
    assert!(rt.find("property-type").is_none());
    type_text(&mut rt, "Favorites");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.albums()[1].properties.get(rt.state.properties.definitions[0].field), ["Favorites"]);
}

#[test]
fn property_creation_by_enter_or_tab_and_cancellation_are_inline() {
    use crate::query::property::Kind;
    let mut rt = runtime();
    rt.update(|s, tx| s.show_album(0, tx));
    settle(&mut rt);
    click(&mut rt, "page-add-property");
    press(&mut rt, Key::Tab);
    assert!(rt.find("property-error").is_some());
    type_text(&mut rt, "not/allowed");
    press(&mut rt, Key::Enter);
    assert!(rt.find("property-error").is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.find("page-add-property").is_some());
    assert_eq!(rt.state.properties.definitions.len(), 2);
    assert_eq!(rt.state.albums()[0].properties.fields().count(), 0);

    click(&mut rt, "page-add-property");
    type_text(&mut rt, "Source");
    press(&mut rt, Key::Enter);
    let source = rt.state.named_property("Source").unwrap();
    assert_eq!(source.kind, Kind::Text);
    assert!(rt.state.albums()[0].properties.fields().eq([source]));
    type_text(&mut rt, "Vinyl");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.albums()[0].properties.get(source), ["Vinyl"]);

    click(&mut rt, "page-add-property");
    type_text(&mut rt, "Occasion");
    press(&mut rt, Key::Tab);
    assert!(rt.find("property-kind/list").is_some());
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Tab);
    let occasion = rt.state.named_property("Occasion").unwrap();
    assert_eq!(occasion.kind, Kind::List);
    type_text(&mut rt, "Travel");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.albums()[0].properties.get(occasion), ["Travel"]);
    assert!(rt.find("property-type").is_none());

    click(&mut rt, "page-add-property");
    type_text(&mut rt, "Score");
    click(&mut rt, "property-next-value");
    type_text(&mut rt, "9.5");
    click(&mut rt, "property-type");
    click(&mut rt, "property-kind/number");
    press(&mut rt, Key::Enter);
    let score = rt.state.named_property("Score").unwrap();
    assert_eq!(score.kind, Kind::Number);
    assert_eq!(rt.state.albums()[0].properties.get(score), ["9.5"]);
}

/// Albums 0 and 1 are both tagged Live; album 1's page is open.
fn tagged_page() -> (Runtime<App>, crate::properties::Field) {
    let mut rt = runtime();
    let tags = rt.state.named_property("Tags").unwrap();
    rt.update(|s, tx| {
        for a in [0, 1] {
            s.open_properties(a);
            s.add_property(tags);
            s.change_property("Live", false);
        }
        s.show_album(1, tx);
    });
    settle(&mut rt);
    (rt, tags)
}

#[test]
fn typing_over_a_property_name_changes_the_row_not_the_property() {
    let (mut rt, tags) = tagged_page();
    let mood = rt.state.named_property("Mood").unwrap();
    let fields = |rt: &Runtime<App>, a: usize| rt.state.albums()[a].properties.fields().collect::<Vec<_>>();

    click(&mut rt, "property-name-1");
    assert!(rt.find("property-2").is_some(), "the other properties are offered before typing");
    type_text(&mut rt, "mood");
    press(&mut rt, Key::Enter);
    assert_eq!(fields(&rt, 1), [mood]);
    assert_eq!(rt.state.albums()[1].properties.get(mood), ["Live"], "its values come along");
    assert_eq!(rt.state.named_property("Tags"), Some(tags), "Tags keeps its name");
    assert_eq!(rt.state.albums()[0].properties.get(tags), ["Live"], "and its values on other albums");
    assert!(rt.find("property-input").is_none());

    click(&mut rt, "property-name-2");
    click(&mut rt, "property-1");
    assert_eq!(fields(&rt, 1), [tags], "a click in the list works too");

    click(&mut rt, "property-name-1");
    type_text(&mut rt, "Venue");
    press(&mut rt, Key::Tab);
    let venue = rt.state.named_property("Venue").unwrap();
    assert_eq!(venue.kind, tags.kind, "a new name keeps the type, so the values fit");
    assert_eq!(rt.state.albums()[1].properties.get(venue), ["Live"]);
    assert_eq!(rt.state.properties.definitions.len(), 3);
}

#[test]
fn changing_a_property_explains_what_does_not_fit_and_leaving_cancels() {
    let (mut rt, tags) = tagged_page();
    rt.state.properties.define(None, "Rating", crate::query::property::Kind::Number).unwrap();
    click(&mut rt, "property-name-1");
    type_text(&mut rt, "Rating");
    press(&mut rt, Key::Enter);
    assert!(rt.find("property-error").is_some());
    assert_eq!(rt.state.albums()[1].properties.get(tags), ["Live"]);
    press(&mut rt, Key::Escape);
    assert!(rt.find("property-error").is_none() && rt.state.open_album() == Some(1), "Escape closes the row, not the page");
    click(&mut rt, "property-name-1");
    type_text(&mut rt, "Half a na");
    click(&mut rt, "page-title");
    assert!(rt.find("property-input").is_none());
    assert_eq!(rt.state.properties.definitions.len(), 3, "a half-typed name is not a property");
}

/// Clicking away used to close the editor under a field that was still asked for its text.
#[test]
fn leaving_an_open_cell_never_reads_a_closed_editor() {
    for open in ["property-name-1", "property-value-1", "page-add-property"] {
        for leave in ["page-title", "page-add-property", "property-value-1", "manage-properties", "search", "back"] {
            if open == leave {
                continue;
            }
            let (mut rt, _) = tagged_page();
            click(&mut rt, open);
            type_text(&mut rt, "Mo");
            click(&mut rt, leave);
            type_text(&mut rt, "x");
            press(&mut rt, Key::Escape);
        }
    }
}

#[test]
fn leaving_a_value_saves_it_and_choosing_a_suggestion_does_not_save_the_typed_part() {
    let (mut rt, tags) = tagged_page();
    click(&mut rt, "property-value-1");
    type_text(&mut rt, "Loud");
    click(&mut rt, "page-title");
    assert_eq!(rt.state.albums()[1].properties.get(tags), ["Live", "Loud"]);
    assert!(rt.find("property-input").is_none());

    rt.update(|s, tx| s.show_album(0, tx));
    settle(&mut rt);
    click(&mut rt, "property-value-1");
    type_text(&mut rt, "lo");
    click(&mut rt, "property-choice-0");
    assert_eq!(rt.state.albums()[0].properties.get(tags), ["Live", "Loud"]);
    assert!(rt.state.properties.value_id(tags, "lo").is_none());
    type_text(&mut rt, "Late");
    press(&mut rt, Key::Enter);
    click(&mut rt, "property-remove-1-0");
    assert_eq!(rt.state.albums()[0].properties.get(tags), ["Live", "Loud"], "the field stays open between items");
    press(&mut rt, Key::Escape);
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.open_album(), Some(1), "with nothing open Escape goes back");
}

#[test]
fn clicking_the_page_closes_a_type_menu_and_a_removal_question() {
    let (mut rt, tags) = tagged_page();
    click(&mut rt, "page-add-property");
    type_text(&mut rt, "Venue");
    press(&mut rt, Key::Tab);
    assert!(rt.find("property-kind/list").is_some());
    click(&mut rt, "page-title");
    assert!(rt.find("property-kind/list").is_none() && rt.find("property-input").is_none());
    click(&mut rt, "property-drop-1");
    assert!(rt.find("property-confirm").is_some());
    click(&mut rt, "page-title");
    assert!(rt.find("property-confirm").is_none());
    assert_eq!(rt.state.albums()[1].properties.get(tags), ["Live"]);
}

#[test]
fn changing_a_type_in_the_manager_previews_and_keeps_values_and_views() {
    use crate::query::filter::Condition;
    use crate::query::property::Kind;
    let (mut rt, tags) = tagged_page();
    rt.update(|s, _| {
        let view = s.views.active_mut();
        view.columns.push(Property::Custom(tags));
        view.widths.insert(Property::Custom(tags), 140.0);
        view.filter.children = vec![Node::Condition(Condition { property: Property::Custom(tags), op: Operator::Has, value: "live".into(), value_id: None })];
        s.views_changed();
    });
    settle(&mut rt);
    let shown = rt.state.filtered.clone();
    assert!(!shown.is_empty());
    click(&mut rt, "manage-properties");
    click(&mut rt, "manager-type");
    assert!(rt.find("manager-confirm").is_none(), "nothing to confirm until another type is picked");
    click(&mut rt, "manager-kind/number");
    assert!(rt.find("manager-confirm").is_none(), "Live isn't a number");
    assert_eq!(rt.state.named_property("Tags"), Some(tags));
    click(&mut rt, "manager-kind/text");
    click(&mut rt, "manager-confirm");
    let text = rt.state.named_property("Tags").unwrap();
    assert_eq!((text.id, text.kind), (tags.id, Kind::Text));
    assert_eq!(rt.state.property_manager.as_ref().unwrap().field, Some(text));
    assert_eq!(rt.state.filtered, shown);
    let view = rt.state.views.active();
    assert!(view.columns.contains(&Property::Custom(text)) && !view.columns.contains(&Property::Custom(tags)));
    assert_eq!(view.widths[&Property::Custom(text)], 140.0);
    let Node::Condition(c) = &view.filter.children[0] else { panic!() };
    assert_eq!((c.property, c.op), (Property::Custom(text), Operator::Is));
    assert_eq!(rt.state.albums()[1].properties.get(text), ["Live"]);
    press(&mut rt, Key::Escape);
    assert!(rt.state.property_manager.is_none() && rt.state.open_album() == Some(1));
}

#[test]
fn manage_properties_from_an_album_and_reuse_an_unassigned_text_value() {
    let mut rt = runtime();
    rt.update(|s, tx| s.show_album(0, tx));
    settle(&mut rt);
    click(&mut rt, "manage-properties");
    click(&mut rt, "manager-new-field");
    type_text(&mut rt, "Season");
    click(&mut rt, "manager-kind/text");
    press(&mut rt, Key::Enter);
    let season = rt.state.named_property("Season").unwrap();
    assert_eq!(season.kind, crate::query::property::Kind::Text);
    for v in ["Autumn", "Winter"] {
        click(&mut rt, "manager-new-value");
        type_text(&mut rt, v);
        press(&mut rt, Key::Enter);
    }
    click(&mut rt, "manager-search");
    type_text(&mut rt, "WIN");
    assert!(rt.find("manager-value-0").is_none());
    click(&mut rt, "manager-value-1");
    type_text(&mut rt, "Spring");
    press(&mut rt, Key::Escape);
    assert!(rt.state.properties.value_id(season, "Winter").is_some());
    click(&mut rt, "manager-value-1");
    type_text(&mut rt, "Spring");
    press(&mut rt, Key::Enter);
    click(&mut rt, "manager-name");
    type_text(&mut rt, "Seasons");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.named_property("Seasons"), Some(season));
    press(&mut rt, Key::Escape);
    assert!(rt.state.property_manager.is_none());
    click(&mut rt, "page-add-property");
    click(&mut rt, "property-3");
    assert_eq!(rt.state.property_editor.as_ref().unwrap().suggestions(), ["Autumn", "Spring"]);
    click(&mut rt, "property-choice-1");
    assert_eq!(rt.state.albums()[0].properties.get(season), ["Spring"]);
}

#[test]
fn manage_from_settings_inspect_usage_and_confirm_a_list_merge() {
    use crate::app::property_manager::Action;
    let mut rt = runtime();
    rt.update(|s, _| {
        crate::scene_property_manager(s);
        s.close_property_manager();
        s.property_editor = None;
    });
    settle(&mut rt);
    click(&mut rt, "settings");
    rt.update(|_, tx| tx.scroll_into_view_in("settings-page", "settings-properties"));
    settle(&mut rt);
    click(&mut rt, "settings-properties");
    let tags = rt.state.named_property("Tags").unwrap();
    click(&mut rt, "manager-albums-1");
    assert!(rt.find("manager-detail").is_some());
    click(&mut rt, "manager-views-1");
    assert_eq!(rt.state.property_manager.as_ref().unwrap().rows[1].views, ["On heavy rotation"]);
    click(&mut rt, "manager-menu-1");
    click(&mut rt, "manager-delete-1");
    assert!(rt.find("manager-confirm").is_none(), "exact filter protects Favorite");
    click(&mut rt, "manager-merge-1");
    click(&mut rt, "manager-target-2");
    assert!(matches!(rt.state.property_manager.as_ref().unwrap().action, Action::Confirm { index: 1, overlap: 1, .. }));
    click(&mut rt, "manager-cancel");
    click(&mut rt, "manager-value-1");
    type_text(&mut rt, "FAVORITES");
    press(&mut rt, Key::Enter);
    assert!(rt.state.properties.value_id(tags, "Favorite").is_some());
    click(&mut rt, "manager-confirm");
    assert!(rt.state.properties.value_id(tags, "Favorite").is_none());
    assert_eq!(rt.state.albums()[1].properties.get(tags), ["Album of the year 1980", "Favorites"]);
    let m = rt.state.property_manager.as_ref().unwrap();
    assert_eq!(m.rows[1].label, "Favorites");
    assert_eq!(m.rows[1].views, ["On heavy rotation"]);
    click(&mut rt, "manager-delete-field");
    assert!(rt.find("manager-confirm").is_none());
    click(&mut rt, "manager-cancel");
    click(&mut rt, "manager-field-5");
    click(&mut rt, "manager-delete-field");
    click(&mut rt, "manager-confirm");
    assert!(rt.state.named_property("Occasion").is_none());
}

#[test]
fn manage_scalar_values_validates_and_confirms_without_rewriting_filters() {
    use crate::query::filter::Condition;
    let mut rt = runtime();
    rt.update(|s, _| {
        crate::scene_properties(s);
        let rating = s.named_property("Rating").unwrap();
        let mut c = Condition::new(Property::Custom(rating));
        c.value = "9.50".into();
        c.op = Operator::Is;
        s.views.active_mut().filter.children = vec![Node::Condition(c)];
        s.views_changed();
    });
    settle(&mut rt);
    click(&mut rt, "manage-properties");
    click(&mut rt, "manager-field-4");
    assert!(rt.find("manager-new-value").is_none());
    assert_eq!(rt.state.property_manager.as_ref().unwrap().rows[0].views.len(), 1);
    click(&mut rt, "manager-value-0");
    type_text(&mut rt, "NaN");
    press(&mut rt, Key::Enter);
    assert!(rt.find("manager-error").is_some());
    click(&mut rt, "manager-cancel");
    click(&mut rt, "manager-value-0");
    type_text(&mut rt, "10");
    press(&mut rt, Key::Enter);
    assert!(!rt.state.shown_albums.is_empty());
    click(&mut rt, "manager-confirm");
    assert!(rt.state.shown_albums.is_empty());
    assert_eq!(rt.state.property_manager.as_ref().unwrap().rows[0].label, "10");
    click(&mut rt, "manager-menu-0");
    click(&mut rt, "manager-delete-0");
    click(&mut rt, "manager-confirm");
    let rating = rt.state.named_property("Rating").unwrap();
    let values = &rt.state.albums()[rt.state.open_album().unwrap()].properties;
    assert!(values.fields().any(|f| f == rating));
    assert!(values.get(rating).is_empty());
}

#[test]
fn deleting_an_unassigned_property_with_a_vocabulary_requires_confirmation_even_in_the_picker() {
    let mut rt = runtime();
    let mood = rt.state.named_property("Mood").unwrap();
    rt.update(|s, tx| {
        s.properties.add_value(mood, "Calm").unwrap();
        s.show_album(0, tx);
    });
    settle(&mut rt);
    click(&mut rt, "page-add-property");
    click(&mut rt, "property-manage-2");
    click(&mut rt, "manager-delete-field");
    assert!(rt.state.properties.value_id(mood, "Calm").is_some());
    click(&mut rt, "manager-cancel");
    click(&mut rt, "manager-assigned");
    assert!(rt.find("manager-field-usage").is_some());
    click(&mut rt, "manager-used-by");
    click(&mut rt, "manager-cancel");
    click(&mut rt, "manager-delete-field");
    click(&mut rt, "manager-confirm");
    assert!(rt.state.named_property("Mood").is_none());
    assert!(rt.state.properties.value_id(mood, "Calm").is_none());
    press(&mut rt, Key::Escape);
    assert!(rt.find("page-add-property").is_some());
}

fn element_rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no element {key}")).rect
}

#[test]
fn property_fields_keep_their_place_and_size_from_name_to_type_to_value() {
    let (mut rt, _) = tagged_page();
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let name = element_rect(&rt, "property-name-1");
    let value = element_rect(&rt, "property-value-1");
    let button = element_rect(&rt, "page-add-property");
    assert!(button[1] > name[1] + name[3], "the button is below the rows");

    click(&mut rt, "property-value-1");
    let open = element_rect(&rt, "property-input");
    assert!(near(open[0], value[0]) && near(open[2], value[2]), "{open:?} {value:?}");
    press(&mut rt, Key::Escape);

    click(&mut rt, "page-add-property");
    let draft = element_rect(&rt, "property-input");
    assert!(near(draft[0], name[0]) && near(draft[2], name[2]) && near(draft[1], button[1]), "{draft:?} {name:?} {button:?}");
    type_text(&mut rt, "Venue");
    press(&mut rt, Key::Tab);
    let kind = element_rect(&rt, "property-type");
    assert!(near(element_rect(&rt, "property-name-3")[2], name[2]));
    assert!(near(element_rect(&rt, "property-value-3")[0], value[0]));
    press(&mut rt, Key::Enter);
    let open = element_rect(&rt, "property-input");
    assert!(near(open[0], value[0]) && near(open[2], value[2]), "the type sits inside the field: {open:?} {value:?}");
    assert!(near(open[1], draft[1]) && near(open[3], draft[3]));
    assert!((element_rect(&rt, "property-type")[0] - kind[0]).abs() < 10.0);
}

/// A list row is taller while open. Pressing something below it mustn't close it until the
/// pointer is up, or the target would move out from under the press.
#[test]
fn pressing_below_an_open_list_row_saves_it_and_still_lands() {
    let (mut rt, tags) = tagged_page();
    click(&mut rt, "property-value-1");
    type_text(&mut rt, "Loud");
    let (x, y) = rt.find("page-add-property").unwrap();
    rt.pointer_down(x, y);
    settle(&mut rt);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.albums()[1].properties.get(tags), ["Live", "Loud"]);
    assert!(rt.find("add-row").is_some());
}

#[test]
fn list_items_look_the_same_at_rest_and_their_remove_buttons_work_without_opening_the_field() {
    let (mut rt, tags) = tagged_page();
    rt.update(|s, _| {
        s.edit_album_property(1, crate::app::property_editor::Edit::Values(tags));
        s.change_property("Loud", false);
        s.property_editor = None;
    });
    settle(&mut rt);
    let places = |rt: &Runtime<App>| ["fact-property-1-0", "property-remove-1-0", "property-remove-1-1"].map(|k| element_rect(rt, k));
    let rest = places(&rt);
    click(&mut rt, "fact-property-1-0");
    assert!(rt.find("property-input").is_some(), "the item itself opens the cell");
    assert_eq!(places(&rt), rest, "opening it moves nothing");
    type_text(&mut rt, "La");
    click(&mut rt, "property-remove-1-1");
    assert_eq!(rt.state.albums()[1].properties.get(tags), ["Live"]);
    assert_eq!(rt.state.property_editor.as_ref().unwrap().input.text, "La", "typing carries on");
    press(&mut rt, Key::Escape);

    click(&mut rt, "property-remove-1-0");
    assert!(rt.state.albums()[1].properties.get(tags).is_empty());
    assert!(rt.find("property-input").is_none(), "removing at rest doesn't open the field");
    assert!(rt.find("property-row-1").is_some());
    assert_eq!(rt.state.albums()[0].properties.get(tags), ["Live"]);
}

#[test]
fn notes_take_several_lines_and_are_kept_however_they_are_left() {
    use crate::query::property::Kind;
    let (mut rt, _) = tagged_page();
    let read = |rt: &Runtime<App>| rt.state.albums()[1].properties.get(rt.state.named_property("Notes").unwrap()).to_vec();
    click(&mut rt, "page-add-property");
    type_text(&mut rt, "Notes");
    press(&mut rt, Key::Tab);
    click(&mut rt, "property-kind/notes");
    assert_eq!(rt.state.named_property("Notes").unwrap().kind, Kind::Notes);
    let id = rt.state.named_property("Notes").unwrap().id;
    type_text(&mut rt, "One");
    press(&mut rt, Key::Enter);
    type_text(&mut rt, "Two");
    press(&mut rt, Key::Escape);
    assert_eq!(read(&rt), ["One\nTwo"], "Escape keeps a note");
    assert!(rt.find("property-input").is_none());
    assert_eq!(rt.state.open_album(), Some(1));

    let value = format!("property-value-{id}");
    click(&mut rt, &value);
    type_text(&mut rt, "!");
    click(&mut rt, "page-title");
    assert_eq!(read(&rt), ["One\nTwo!"], "it opens at the end rather than replacing everything");

    click(&mut rt, &value);
    type_text(&mut rt, "?");
    assert!(rt.state.note_unsaved.is_some());
    rt.update(|s, _| s.save_note());
    settle(&mut rt);
    assert_eq!(read(&rt), ["One\nTwo!?"], "saved while it's open");
    type_text(&mut rt, " More");
    rt.update(|s, tx| s.go_back(tx));
    settle(&mut rt);
    assert_eq!(read(&rt), ["One\nTwo!? More"], "and by leaving the page");

    rt.update(|s, tx| s.show_album(1, tx));
    settle(&mut rt);
    click(&mut rt, &value);
    for _ in 0.."One.Two!? More".len() {
        rt.key(Key::Backspace.into());
    }
    settle(&mut rt);
    press(&mut rt, Key::Escape);
    assert!(read(&rt).is_empty(), "clearing it leaves an empty row");
    assert!(rt.find(&format!("property-row-{id}")).is_some());
}

#[test]
fn notes_are_searched_and_filtered_but_not_offered_for_sorting() {
    use crate::app::property_manager::Action;
    use crate::properties::Change;
    use crate::query::filter::Condition;
    use crate::query::property::Kind;
    use crate::query::view::Sort;
    let mut rt = runtime();
    let notes = rt.state.properties.define(None, "Notes", Kind::Notes).unwrap();
    let source = rt.state.properties.define(None, "Source", Kind::Text).unwrap();
    let id = rt.state.albums()[1].id();
    rt.update(|s, _| {
        s.properties.change(&id, notes, Change::Set("Night train\nthrough Switzerland")).unwrap();
        // Reattach the stored values to the albums.
        s.set_library(crate::demo_tracks(), false);
        let mut c = Condition::new(Property::Custom(notes));
        assert_eq!(c.op, Operator::Contains);
        c.value = "SWITZERLAND".into();
        s.views.active_mut().filter.children = vec![Node::Condition(c)];
        s.views_changed();
    });
    settle(&mut rt);
    assert_eq!(rt.state.filtered, rt.state.albums()[1].tracks);
    assert_eq!(Property::Custom(notes).display(&crate::query::property::Value::Text("a\n\nb".into())), "a b");

    click(&mut rt, "sort");
    click(&mut rt, "add-sort");
    click(&mut rt, "sort0-prop-trigger");
    let options: Vec<_> = rt.elements().into_iter().filter(|e| e.role == "option").filter_map(|e| e.label).collect();
    assert!(options.iter().any(|o| o == "Source") && !options.iter().any(|o| o == "Notes"), "{options:?}");
    press(&mut rt, Key::Escape);

    rt.update(|s, _| {
        s.views.active_mut().sorts = vec![Sort { property: Property::Custom(source), direction: Direction::Asc }];
        s.manage_property(source);
        s.manage(Action::ChangeType(Kind::Notes));
    });
    assert!(rt.state.property_manager.as_ref().unwrap().plan.is_err(), "a view sorts by it");
}
