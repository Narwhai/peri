//! The search page: the artist the query finds laid out like their page, the other matching
//! artists, then matching albums and songs. It follows the search field as it changes.

use rune::{Cx, El, GrowthSpec, ScrollSpec, col, memo, row, text};

use super::artists;
use super::*;
use crate::palette::Palette;

/// The page's side padding.
const PX: f32 = 28.0;

pub(super) fn search_page(s: &App, p: &Palette, cx: &mut Cx<App>) -> El {
    let query = s.search.text.trim().to_string();
    let found = s.search_results();
    let mut body = col().key("search-page-body").w_full().px(PX).py(16.0).gap(22.0);
    if found.is_empty() {
        body = body.child(
            col().key("no-results").w_full().gap(6.0).child(text("No matches").font(HEADING).color(p.tx2)).child(text(format!("Nothing in the library matches “{query}”.")).font(BODY).color(p.tx3)),
        );
    }
    if let Some(info) = &found.artist {
        body = body.child(artists::head(s, info, &[], None, None, p)).children(artists::sections(s, info, &[], p));
    }
    if !found.artists.is_empty() {
        // The page's width, or before its first layout what's left beside a pinned queue.
        let page = cx.layout_with("search-page", |r| r[2]);
        let width = page.or_else(|| Some(cx.layout_with("page-row", |r| r[2])? - if s.queue_shown && s.queue_pinned { queue::PANEL_W } else { 0.0 }));
        let list = other_artists(s, width.unwrap_or(960.0) - 2.0 * (PX + artists::BOX_PX), p);
        let title = if found.artist.is_some() { "Other artists" } else { "Artists" };
        body = body.child(artists::boxed(col().key("search-artists").w_full().gap(10.0).child(text(title).font(HEADING).color(p.tx)).child(list), p));
    }
    body = body.children(artists::release_strips(s, "search", &found.albums, true, &[], p).into_iter().map(|strip| artists::boxed(strip, p)));
    if !found.songs.is_empty() {
        body = body.child(artists::songs(s, "search-songs", "Songs", &found.songs, p));
    }
    col().key("search-page").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body)
}

/// The other artists' names, wrapping at `width`. A short query matches most of the library's, so
/// only the lines near the screen are built.
fn other_artists(s: &App, width: f32, p: &Palette) -> El {
    let (found, lines, p) = (s.search_results(), s.search_artist_lines(width), *p);
    let stamp = (s.search.text.trim().to_lowercase(), s.shown_version(), width.to_bits());
    let version = stamp.clone();
    col()
        .key("search-artist-lines")
        .w_full()
        .gap(artists::PILL_GAP)
        // As the page's song tables.
        .no_scroll_anchor()
        .growth(GrowthSpec { spring: rune::Spring::NONE, ..GrowthSpec::default() })
        .virtual_rows(
            lines.len(),
            artists::PILL_H,
            |_: &App, n| format!("search-artist-line{n}").into(),
            move |_: &App, n| {
                memo(format!("search-artist-line{n}"), (&stamp, p.dark), || {
                    found.artists[lines[n].clone()].iter().fold(row().gap(artists::PILL_GAP), |line, name| line.child(artists::artist_pill(name, true, &p)))
                })
            },
        )
        .virtual_rows_version(version)
}
