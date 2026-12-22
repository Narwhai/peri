//! The now-playing bar: cover, title, transport, seek bar and volume.

use rune::{Align, Color, Cursor, Drag, El, Phase, Shadow, SurfaceFit, Tx, col, el, icon, row, text};

use super::*;
use crate::app::{App, SEEK_STEP};
use crate::icons;
use crate::palette::Palette;
use crate::queue::Repeat;

pub(super) fn now_playing(s: &App, p: &Palette) -> El {
    let track = s.current_track();
    let cover = el().key("cover").size(COVER, COVER).fill(p.ui).center();
    let image = track.and_then(|t| s.covers.as_ref()?.get(&t.path)).filter(|c| c.error().is_none());
    let mut cover = match image {
        Some(image) => cover.pixels_fit(image.pixels(), SurfaceFit::Fill),
        None => cover.child(icon(&icons::NOTE, 22.0).color(p.ui2)),
    };
    if let Some(a) = s.current.and_then(|c| s.album_of(c)) {
        cover = cover
            .cursor(Cursor::Pointer)
            .label("Show album")
            .help("Show album")
            .press_scale(0.96)
            .on_press(move |s: &mut App, tx: &mut Tx| s.show_album(a, tx));
    }
    let (title, artist) = match track {
        Some(t) => (song_title(t, p.tx), song_artist(t, p.tx2).unwrap_or_else(|| text("Unknown artist").color(p.tx2))),
        None => (text("Not playing").color(p.tx), text("Double-click a track to play it").color(p.tx2)),
    };
    let mut title = title.key("np-title").font(TITLE).truncate();
    if let Some(a) = s.current.and_then(|c| s.album_of(c)) {
        title = title.cursor(Cursor::Pointer).label("Show album").help("Show album").on_press(move |s: &mut App, tx: &mut Tx| s.show_album(a, tx));
    }
    let info = col()
        .w(220.0)
        .shrink()
        .gap(3.0)
        .child(title)
        .child(artist.key("np-artist").font(SMALL).truncate());
    let details = s.current.map(|i| {
        el().key("np-details")
            .size(28.0, 28.0)
            .radius(14.0)
            .center()
            .hover(p.ui.alpha(0.6))
            .cursor(Cursor::Pointer)
            .label("Song details")
            .help("Song details (I)")
            .on_press(move |s: &mut App, tx: &mut Tx| s.show_details(i, tx))
            .child(icon(&icons::INFO, 16.0).color(p.tx3))
    });
    let left = row().w(300.0).shrink().gap(12.0).center_y().child(cover).child(info).children(details);

    let shuffle = toggle_icon("shuffle", &icons::SHUFFLE, s.shuffle, "Shuffle (S)", p).on_press(|s: &mut App| s.toggle_shuffle());
    let repeat_icon = if s.repeat == Repeat::One { &icons::REPEAT_ONE } else { &icons::REPEAT };
    let repeat_help = match s.repeat {
        Repeat::Off => "Repeat: off (R)",
        Repeat::All => "Repeat: all (R)",
        Repeat::One => "Repeat: one (R)",
    };
    let repeat = toggle_icon("repeat", repeat_icon, s.repeat != Repeat::Off, repeat_help, p).on_press(|s: &mut App| s.cycle_repeat());
    // Like the album page's Play: raised in the accent while stopped or paused, pressed in and
    // darker as Pause while playing.
    let down = s.playing;
    let shadow = if down {
        Shadow { y: 2.0, blur: 5.0, color: Color::BLACK.alpha(0.45), inset: true, ..Shadow::default() }
    } else {
        Shadow { y: 1.0, blur: 2.0, color: Color::BLACK.alpha(0.25), ..Shadow::default() }
    };
    let play = el()
        .key("play")
        .size(38.0, 38.0)
        .radius(19.0)
        .fill(if down { p.accent.mix(Color::BLACK, 0.35) } else { p.accent })
        .box_shadow(shadow)
        .center()
        .hover(Color::WHITE.alpha(0.12))
        .press(Color::BLACK.alpha(0.12))
        .press_scale(0.94)
        .cursor(Cursor::Pointer)
        .label(if s.playing { "Pause" } else { "Play" })
        .help("Play/Pause (Space)")
        .on_press(|s: &mut App, tx: &mut Tx| s.toggle(tx))
        .child(icon(if s.playing { &icons::PAUSE } else { &icons::PLAY }, 18.0).color(p.on_accent));
    let controls = row()
        .gap(14.0)
        .center_y()
        .child(shuffle)
        .child(icon_button("prev", &icons::PREV, "Previous (Ctrl+←)", p).on_press(|s: &mut App, tx: &mut Tx| s.prev(tx)))
        .child(play)
        .child(icon_button("next", &icons::NEXT, "Next (Ctrl+→)", p).on_press(|s: &mut App, tx: &mut Tx| s.next(tx)))
        .child(repeat);
    let center = col().grow(1.0).shrink().min_w(260.0).max_w(560.0).gap(6.0).items_center().child(controls).child(seek_bar(s, p));

    let volume_icon = if s.muted || s.volume == 0.0 { &icons::MUTED } else { &icons::VOLUME };
    let queue = toggle_icon("queue", &icons::QUEUE, s.queue_shown, "Queue (Q)", p).on_press(|s: &mut App, tx: &mut Tx| s.toggle_queue(tx));
    let right = row()
        .w(300.0)
        .shrink()
        .gap(8.0)
        .center_y()
        .justify_end()
        .child(queue)
        .child(icon_button("mute", volume_icon, "Mute (M)", p).on_press(|s: &mut App| s.toggle_mute()))
        .child(volume_slider(s, p));

    let error = s.error.as_ref().map(|e| {
        row()
            .key("error")
            .w_full()
            .px(16.0)
            .py(6.0)
            .gap(8.0)
            .center_y()
            .fill(p.red.alpha(0.12))
            .child(text(e.clone()).font(SMALL).color(p.red).grow(1.0).shrink().truncate())
            .child(text("Dismiss").key("dismiss").font(SMALL).color(p.tx2).cursor(Cursor::Pointer).on_press(|s: &mut App| s.error = None))
    });
    col()
        .key("now-playing")
        .w_full()
        .fill(p.bg2)
        .border_top(p)
        .children(error)
        .child(row().w_full().h(BAR_H).px(16.0).gap(16.0).center_y().justify_between().child(left).child(center).child(right))
}

/// The progress bar, which seeks on click and drag and with the arrow keys when focused.
fn seek_bar(s: &App, p: &Palette) -> El {
    let duration = s.duration();
    let position = s.shown_position();
    let fraction = duration.filter(|d| *d > 0.0).map_or(0.0, |d| (position / d).clamp(0.0, 1.0) as f32);
    let enabled = s.current.is_some() && duration.is_some();
    let track = fader("seek", "seek", fraction, enabled, s.seek_preview.is_some(), p)
        .a11y_value(clock(position))
        .on_step(|s: &mut App, steps, _tx| s.seek_by(steps as f64 * SEEK_STEP))
        .on_drag(|s: &mut App, d: &mut Drag, _tx: &mut Tx| {
            if s.duration().is_none() {
                return;
            }
            let f = (d.x / d.w).clamp(0.0, 1.0);
            match d.phase {
                Phase::Down | Phase::Move => s.seek_preview = Some(f),
                Phase::Up => {
                    let preview = s.seek_preview.take();
                    if let (false, Some(f), Some(dur)) = (d.cancelled(), preview, s.duration()) {
                        s.seek(f as f64 * dur);
                    }
                }
            }
        });
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(text(clock(position)).key("elapsed").font(NUM).color(p.tx3).w(40.0).align(Align::End))
        .child(track.grow(1.0))
        .child(text(duration.map(clock).unwrap_or_else(|| "–:––".into())).key("total").font(NUM).color(p.tx3).w(40.0))
}

/// The volume as a horizontal slider, like the seek bar: a press or drag along it sets the volume
/// live, unmuting. Escape during a drag puts back the volume and mute it started from.
fn volume_slider(s: &App, p: &Palette) -> El {
    let shown = if s.muted { 0.0 } else { s.volume };
    fader("volume", "Volume", shown, true, s.volume_before_drag.is_some(), p)
        .w(VOLUME_W)
        .a11y_value(format!("{}%", (shown * 100.0).round()))
        .on_step(|s: &mut App, steps, _tx| s.set_volume(s.volume + steps as f32 * 0.05))
        // The press keeps the volume and mute it started from, so Escape puts both back.
        .on_drag(|s: &mut App, d: &mut Drag, _tx: &mut Tx| match d.phase {
            Phase::Down => {
                s.volume_before_drag = Some((s.volume, s.muted));
                s.set_volume((d.x / d.w).clamp(0.0, 1.0));
            }
            Phase::Move => s.set_volume((d.x / d.w).clamp(0.0, 1.0)),
            Phase::Up => {
                let before = s.volume_before_drag.take();
                if let (true, Some((volume, muted))) = (d.cancelled(), before) {
                    s.restore_volume(volume, muted);
                }
            }
        })
}

/// The volume slider's width: fits the right-hand row beside the queue and mute buttons.
const VOLUME_W: f32 = 100.0;

/// The seek bar as a hardware-style fader: a recessed slot, with a round handle at the played
/// fraction. The handle's inner dot lights in the accent while the bar is hovered or dragged.
/// The hit area is the track's full width, so a press at `d.x / d.w` maps to the seek fraction.
fn fader(key: &'static str, label: &'static str, fraction: f32, enabled: bool, dragging: bool, p: &Palette) -> El {
    let fill = if enabled { p.accent } else { p.ui };
    let slot = el()
        .key("bar")
        .pin(Some(0.0), Some(SLOT_TOP), Some(0.0), Some(SLOT_TOP))
        .radius(4.0)
        .fill(p.bg)
        .border(1.0, p.ui.alpha(0.5))
        .box_shadow(Shadow { y: 1.0, blur: 3.0, color: Color::BLACK.alpha(0.5), inset: true, ..Shadow::default() })
        .child(
            el().key("fill").w_frac(fraction).h_full().radius(4.0).fill(fill).motion(SNAPPY).child(
                // The handle rides the fill's end, centred on it.
                el().key("knob")
                    .size(HANDLE, HANDLE)
                    .radius(HANDLE / 2.0)
                    // The lightest shade in either mode: the background in light, the text colour in dark.
                    .fill(if p.dark { p.tx } else { p.bg })
                    .border(1.0, p.ui)
                    .shadow(1.0, 3.0, Color::BLACK.alpha(0.45))
                    .opacity(if enabled { 1.0 } else { 0.0 })
                    .pin(None, Some((SLOT_H - HANDLE) / 2.0), Some(-HANDLE / 2.0), None)
                    .motion(SNAPPY)
                    // The handle glides at sub-pixel positions while the track plays; snapping each
                    // circle to whole pixels on its own would make the inner dot wobble inside it.
                    .pixel_snap(false)
                    .child(
                        el().size(DOT, DOT).radius(DOT / 2.0).fill(p.ui2).pin(Some(DOT_INSET), Some(DOT_INSET), None, None),
                    )
                    .child(
                        el().size(DOT, DOT)
                            .radius(DOT / 2.0)
                            .fill(p.accent)
                            .pin(Some(DOT_INSET), Some(DOT_INSET), None, None)
                            .group_opacity(if dragging { 1.0 } else { 0.0 }, 1.0)
                            .motion(SNAPPY),
                    ),
            ),
        );
    el().key(key)
        .role("slider")
        .label(label)
        .hover_group()
        .h(FADER_H)
        .min_w(40.0)
        .center_y()
        .cursor(if enabled { Cursor::Pointer } else { Cursor::Default })
        .child(slot)
}

/// The seek fader's geometry in points: the handle sets the height, and the slot is centred in it.
const HANDLE: f32 = 16.0;
const DOT: f32 = 6.0;
const DOT_INSET: f32 = (HANDLE - DOT) / 2.0;
const SLOT_H: f32 = 8.0;
const FADER_H: f32 = HANDLE;
const SLOT_TOP: f32 = (FADER_H - SLOT_H) / 2.0;

/// A 4 pt bar with a fill and a knob, in a taller hit area.
pub(super) fn slider_track(key: &'static str, fraction: f32, enabled: bool, p: &Palette) -> El {
    let fill = if enabled { p.tx2 } else { p.ui };
    el()
        .key(key)
        .role("slider")
        .label(key)
        .h(16.0)
        .min_w(40.0)
        .center_y()
        .cursor(if enabled { Cursor::Pointer } else { Cursor::Default })
        .child(
            el().key("bar").w_full().h(4.0).radius(2.0).fill(p.ui).child(
                // The knob rides the fill's end, centred on it.
                el().key("fill").w_frac(fraction).h(4.0).radius(2.0).fill(fill).motion(SNAPPY).child(
                    el().key("knob")
                        .size(12.0, 12.0)
                        .radius(6.0)
                        .fill(p.tx)
                        .opacity(if enabled { 1.0 } else { 0.0 })
                        .pin(None, Some(-4.0), Some(-6.0), None)
                        .motion(SNAPPY),
                ),
            ),
        )
}
