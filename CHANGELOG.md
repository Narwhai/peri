# Changelog

All notable changes to Peri are recorded here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). The version in `Cargo.toml` is the
only version source; a release tag is that version exactly (`0.1.0`, no `v`).

## [Unreleased]

### Added

- Starting Peri with songs (`peri song.flac`) opens the album they're on, so other programs can.
- One Peri runs at a time: starting it again brings its window forward.
- **Leftovers**, a teal and magenta theme with light and dark palettes.
- Album properties: new libraries start with two removable Lists, Tags and Mood. Add your own
  Text, List, Number, Date, Time, Date & time or Notes properties, all edited in place on the album page.
  Click a name to change that row to another property, values included. Reuse suggested values, show them as track columns or filter,
  sort and group views by them. Stored locally in SQLite, never in the music files.
- Select several albums in an album view (the box on its card, Ctrl+click, Shift+click or Ctrl+A)
  and change a property on all of them. A preview lists what each album gains or loses before
  anything is saved, and one Undo reverses it.
- **Manage properties**, in Settings or on an album page, shows which albums and views use each
  value. Rename properties and change their types. Add, rename, merge or delete Text and List values across the library. Exact filters
  follow renames and merges. Replace or clear numbers, dates and times in bulk.
- **Release country**, **Release date**, **Original release date** and **Release status**: use them
  as columns or to filter, sort and group, and see them in song details.
- The queue panel's header has a Clear button: it empties the queue down to the playing song,
  which keeps playing.

### Changed

- The Peridot theme is now **Peri.**, with warm off-white in light mode, charcoal in dark mode, and the same green accents.
- Album genre pills use the same accent tint as List property values.
- Play on an album (a card's play button, Play album, the album page's Play and its tracks)
  queues only that album instead of continuing into the next albums of the view.
  Double-clicking a song on an album list card still continues through the view.
- **Release type** lists every type a release is tagged with, such as Album and Remix or Live. A
  compilation tagged as an album too now has both types, so it also matches *has Album*. Saved
  filters are converted: *is* becomes *has* and *is not* becomes *does not have*.
- The library toolbar is grouped by job: the view, Songs/Albums and Play on the left, **Search view**
  in the middle, and Filter, Sort, Group, Columns and Grid/List on the right. The card size slider
  takes the place of Columns in a grid.
- No header tab is selected while the search results show. An album, artist or label opened
  from the results selects Library (and is saved as the open tab), even when the search was
  typed on Home or Graph.

### Fixed

- Dropping a folder on the window keeps the queue as it was.
- Playing music uses less than half the CPU it did: the playback position updates 5 times a second
  again, instead of up to once per screen refresh after a few key presses.
- Scrolling albums stutters less while their covers load.
- Search results show sooner as you type, and scroll smoothly however many there are. Long artist pages do too.
- An album grid with many albums that have no cover no longer keeps redrawing while nothing changes.
- The library appears sooner at launch and after a rescan: tags are read from several files at once.
- The album grid's card size slider resizes the covers instead of mostly changing the gaps between
  them. Rows still reach both edges.
- Releases with one tag per release type are recognised as compilations; only the first was read.
- Song details shows lyrics stored only in the unsynced lyrics tag.

## [0.1.0] - 2026-12-11

The first release: per-OS downloads for Linux x86_64 (AppImage and tarball), macOS (Apple Silicon
and Intel) and Windows x86_64.

### Added

- Library scan of mp3, flac, ogg, wav, m4a/aac, aiff and caf files from remembered folders, with
  tags read by lofty and playback through rodio.
- Home tab: recently added and played, a Discover block, listening stats, top artists, albums and
  songs, credits, an activity heatmap with streaks, and genre and decade mixes.
- Views: saved filters, sorts and grouping over songs or albums, in the style of Obsidian's Bases.
- Album, artist, label and collaboration pages, artist pictures, and artist relations (merges,
  aliases, band members).
- Graph tab: artists joined by the people they've worked with, colour-coded by link kind.
- Queue panel, play counts, Last.fm scrobbling, themes (Bolis and Peridot) with light and dark
  modes, and zoom.

[0.1.0]: https://github.com/Narwhai/peri/releases/tag/0.1.0
