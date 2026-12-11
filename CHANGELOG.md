# Changelog

All notable changes to Peri are recorded here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). The version in `Cargo.toml` is the
only version source; a release tag is that version exactly (`0.1.0`, no `v`).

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
