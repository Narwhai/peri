//! The search page over a library that fills far more than the window.

use rune::{Env, Runtime, TextEdit};

use crate::app::{App, Output};
use crate::library::Track;
use crate::query::store::Store;
use crate::view::view;

const SONGS: usize = 600;

/// One album of `SONGS` songs with "tide" in every title, and "low" in every second one's. The
/// first has the longest by far, so results with it size their columns alike.
fn runtime() -> Runtime<App> {
    runtime_sized(980.0)
}

fn runtime_sized(width: f32) -> Runtime<App> {
    let mut app = App::new(Output::Silent, Store::memory());
    let tracks = (0..SONGS)
        .map(|n| Track {
            path: format!("/m/{n:03}.flac").into(),
            title: match n {
                0 => "Low tide, and everything the water left behind".into(),
                n => format!("{} tide {n:03}", if n % 2 == 0 { "Low" } else { "High" }),
            },
            credit: Some("Somebody".into()),
            album: Some("Almanac".into()),
            number: Some(n as u32 + 1),
            duration: Some(180.0),
            ..Track::default()
        })
        .collect();
    app.set_library(tracks, false);
    let mut rt = Runtime::new(app, view, (width, 640.0), Env::new(true, 1.0));
    rt.on_key = Some(crate::app::on_key);
    rt.poll = Some(crate::app::poll);
    rt.frame(0.0);
    rt
}

fn settle(rt: &mut Runtime<App>) {
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
}

fn search(rt: &mut Runtime<App>, query: &str) {
    let query = query.to_string();
    rt.update(move |s, tx| {
        s.search = TextEdit::new(&query);
        s.searched(tx);
    });
    settle(rt);
}

/// The keys of the elements shown that start with `prefix`.
fn keys(rt: &Runtime<App>, prefix: &str) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.key).filter(|k| k.starts_with(prefix)).map(|k| k.to_string()).collect()
}

fn double_click(rt: &mut Runtime<App>, key: &str) {
    let r = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no row {key}")).rect;
    let (x, y) = (r[0] + 6.0, r[1] + r[3] / 2.0);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.05);
    }
    settle(rt);
}

#[test]
fn only_the_songs_near_the_screen_are_built_and_the_rest_come_as_it_scrolls() {
    let mut rt = runtime();
    search(&mut rt, "tide");
    assert_eq!(rt.state.search_results().songs.len(), SONGS);
    let (first, last) = ("search-songs-t0".to_string(), format!("search-songs-t{}", SONGS - 1));
    let rows = keys(&rt, "search-songs-t");
    assert!(rows.contains(&first) && !rows.contains(&last) && rows.len() < SONGS / 4, "{} rows built", rows.len());
    // The page is as tall as if every row were there, and its end shows the last one.
    rt.wheel(500.0, 400.0, -(SONGS as f32 * 40.0 + 1000.0));
    settle(&mut rt);
    let rows = keys(&rt, "search-songs-t");
    assert!(rows.contains(&last) && !rows.contains(&first), "scrolled to the end");
}

#[test]
fn a_song_kept_by_a_narrower_query_plays_the_new_results() {
    let mut rt = runtime();
    search(&mut rt, "tide");
    // Selected already, so that clicking it doesn't build its row again.
    rt.update(|s, _| s.selected = Some(0));
    settle(&mut rt);
    search(&mut rt, "low");
    let songs = rt.state.search_results().songs.clone();
    assert_eq!(songs.len(), SONGS / 2);
    double_click(&mut rt, "search-songs-t0");
    assert_eq!(rt.state.current, Some(0));
    let queued: Vec<usize> = rt.state.queue.as_ref().expect("a queue").entries().iter().map(|e| e.track).collect();
    assert_eq!(queued, songs, "the results shown, not the ones the row was first in");
}

#[test]
fn the_columns_hold_still_as_wider_rows_scroll_into_view() {
    // The widest row is far below the screen, in a window too narrow for it.
    let mut rt = runtime_sized(720.0);
    rt.update(|s, _| s.edit_track(300, |t| t.credit = Some("Somebody with a name far longer than anybody else's here".into())));
    search(&mut rt, "tide");
    let width = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("search-songs-header")).expect("the header").rect[2];
    let before = width(&rt);
    assert!(before > 720.0, "wider than its panel: {before}");
    for _ in 0..12 {
        rt.wheel(360.0, 400.0, -1000.0);
        settle(&mut rt);
        assert_eq!(width(&rt), before);
    }
    assert!(keys(&rt, "search-songs-t").contains(&"search-songs-t300".to_string()), "past the widest row");
}

#[test]
fn an_album_strip_builds_the_cards_near_the_screen_and_the_rest_come_as_it_scrolls() {
    let mut rt = runtime();
    // Every song on an album of its own.
    let tracks = (0..200)
        .map(|n| Track { path: format!("/a/{n}.flac").into(), title: "Song".into(), credit: Some("Somebody".into()), album: Some(format!("Tide {n:03}")), year: Some(2000), ..Track::default() })
        .collect();
    rt.update(|s, _| s.set_library(tracks, false));
    search(&mut rt, "tide");
    let shown = rt.state.search_results().albums.clone();
    assert_eq!(shown.len(), 200);
    let (first, last) = (format!("search-albums{}", shown[0]), format!("search-albums{}", shown[199]));
    let cards = |rt: &Runtime<App>| rt.elements().into_iter().filter_map(|e| e.key).map(|k| k.to_string()).filter(|k| *k == first || *k == last).collect::<Vec<_>>();
    assert_eq!(cards(&rt), std::slice::from_ref(&first));
    let built = rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("search-albums-cover"))).count();
    assert!(built < 60, "{built} cards built");
    let (x, y) = rt.find("search-albums-strip").expect("the strip");
    for _ in 0..40 {
        rt.wheel_xy(x, y, -1000.0, 0.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    assert_eq!(cards(&rt), std::slice::from_ref(&last), "scrolled to the end");
}

#[test]
fn other_artists_wrap_as_a_block_of_names_would_with_only_the_lines_near_the_screen_built() {
    let mut rt = runtime();
    let tracks = (0..900)
        .map(|n| Track { path: format!("/a/{n}.flac").into(), title: "Song".into(), credit: Some(format!("Tide {}", "o".repeat(n * 7 % 23 + 1) + &n.to_string())), ..Track::default() })
        .collect();
    rt.update(|s, _| s.set_library(tracks, false));
    search(&mut rt, "tide");
    let names = rt.state.search_results().artists.clone();
    assert_eq!(names.len(), 899);
    for width in [980.0, 731.0, 1313.0] {
        rt.set_viewport((width, 640.0), 1.0);
        settle(&mut rt);
        let rect = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect);
        let block = rect(&rt, "search-artist-lines").expect("the names");
        assert_eq!(block[2], width - 2.0 * (28.0 + 16.0), "the width they're wrapped at");
        let right = block[0] + block[2];
        // Each name follows the last on its line while it fits, else starts the next one.
        let mut built = 0;
        for pair in names.windows(2) {
            let (Some(a), Some(b)) = (rect(&rt, &format!("artist-pill-{}", pair[0])), rect(&rt, &format!("artist-pill-{}", pair[1]))) else { continue };
            built += 1;
            assert!(a[0] + a[2] <= right + 0.5, "{} sticks out", pair[0]);
            if b[1] == a[1] {
                assert!((b[0] - (a[0] + a[2] + 8.0)).abs() < 0.5);
            } else {
                assert_eq!((b[0], b[1] - a[1]), (block[0], 38.0));
                assert!(a[0] + a[2] + 8.0 + b[2] > right - 0.5, "{} fits on the line before", pair[1]);
            }
        }
        assert!((20..700).contains(&built), "{built} names built");
    }
}

#[test]
fn broader_results_show_from_their_start() {
    let mut rt = runtime();
    // "tide 9" finds every tenth of the albums, songs and artists "tide" does.
    let tracks = (0..300)
        .map(|n| Track { path: format!("/a/{n}.flac").into(), title: format!("Tide {}", 299 - n), credit: Some(format!("Tide {}", 299 - n)), album: Some(format!("Tide {}", 299 - n)), year: Some(1900 + n), ..Track::default() })
        .collect();
    rt.update(|s, _| s.set_library(tracks, false));
    for query in ["tide 9", "tide", "9", "tide"] {
        search(&mut rt, query);
        let rect = |key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key} for {query}")).rect;
        let found = rt.state.search_results();
        assert_eq!(rect(&format!("search-albums{}", found.albums[0]))[0], rect("search-albums-strip")[0], "the first album leads for {query}");
        assert_eq!(rect("search-page-body")[1], rect("search-page")[1], "the page stays at its top for {query}");
    }
}
