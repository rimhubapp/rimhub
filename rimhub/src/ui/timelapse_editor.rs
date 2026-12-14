//! The timelapse editor (Atlas view 4): the picture on a dark stage, a fixed transport, scrub bar
//! and trim range under it, and on the side the output settings (what the file is) apart from the
//! capture and text settings (what is taken from the pictures and how it is drawn). Every control
//! is an `Action`; the preview is the composed picture from the playback ring (the same
//! compositor the export will use).
//!
//! On a short window the filmstrip collapses to its one line, so the controls keep their room.

use rune::{Drag, El, KeyEvent, Phase, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar, TextInput,
};

use super::atlas;
use super::cards::card;
use super::timelapse::note;
use super::{act, lucide};
use crate::app::{Action, App};
use crate::images::Want;
use crate::language::tr;
use crate::timelapse::cache;
use crate::timelapse::compose;
use crate::timelapse::editor::{Edit, Editor};
use crate::timelapse::export;
use crate::timelapse::frames::{Colony, GameDate};
use crate::timelapse::playback;
use crate::timelapse::project::{self, Corner, DateForm, Fit, RenderPreset, Size, Style, View};
use crate::{tr, tr_n};

/// An on/off setting: the app's switch, with its words beside it.
fn switch(key: &'static str, label: String, on: bool, to: Action, k: &Kit) -> El {
    super::leading_switch(key, on, &label, k, move |s| act(s, to.clone()))
}

/// The side column's width; under it the settings go below the preview.
const SIDE: f32 = 340.0;

thread_local! {
    static WINDOW_H: std::cell::Cell<f32> = const { std::cell::Cell::new(900.0) };
}

/// The window's height in view points, noted by `ui::view` each run, so the preview can leave
/// room for the controls under it.
pub fn note_height(height: f32) {
    WINDOW_H.with(|h| h.set(height));
}

/// Below this window height the filmstrip keeps only its line, so the controls keep their room.
const STRIP_FROM: f32 = 720.0;

fn collapsed() -> bool {
    WINDOW_H.with(|h| h.get()) < STRIP_FROM
}

// Keep both columns beside each other down to the minimum window size. The date
// range can wrap on narrow screens, so budget one more line there.
const INSET: f32 = 16.0;
const GUTTER: f32 = 12.0;
const MIN_MAIN: f32 = 380.0;

fn preview_max_w(main_width: f32, aspect: f32) -> f32 {
    // What the window spends besides the picture: the top bar and status bar (80), the editor's
    // padding and header (62), the stage's padding (20), the transport (36), the scrub bar (22),
    // the filmstrip, the range (62), the notes (24), the dock's gaps and foot (58), and a little
    // slack (4). A collapsed filmstrip is only its line.
    let strip = if collapsed() { 40.0 } else { 76.0 };
    let reserve = 80.0 + 62.0 + 20.0 + 36.0 + 22.0 + strip + 62.0 + 24.0 + 58.0 + 4.0;
    let wrap = if main_width < 580.0 { 32.0 } else { 0.0 };
    (WINDOW_H.with(|h| h.get()) - reserve - wrap).max(100.0) * aspect
}

/// Thumbnails shown around the playhead, and one's size in points.
const STRIP: usize = 11;
const THUMB: (f32, f32) = (64.0, 36.0);

pub(super) fn edit(f: impl FnOnce(&mut Edit)) -> Action {
    let mut e = Edit::default();
    f(&mut e);
    Action::TimelapseEdit { edit: e }
}

fn small(label: String, k: &Kit) -> Button {
    let _ = k;
    Button::new(label).control_size(ControlSize::Large)
}

fn pill(key: String, label: String, on: bool, to: Action, k: &Kit) -> El {
    let pill = row()
        .key(key)
        .role("radio")
        .label(label.clone())
        .a11y_selected(on)
        .focusable(true)
        .h(26.0)
        .px(12.0)
        .center()
        .radius(13.0)
        .on_press(move |s: &mut App| act(s, to.clone()))
        .child(
            text(label)
                .font(if on { k.ty.small_medium } else { k.ty.small })
                .color(if on { k.c.text_strong } else { k.c.text_muted }),
        );
    match on {
        true => pill.fill(k.c.layer_02).border(1.0, k.c.border_base),
        false => pill.border(1.0, k.c.border_weak).hover(k.c.hover),
    }
}

/// A named group of pills, one on.
pub(super) fn pills(
    key: &str,
    label: String,
    items: Vec<(String, String, bool, Action)>,
    k: &Kit,
) -> El {
    let group = row()
        .key(format!("timelapse-{key}"))
        .role("radiogroup")
        .label(label.clone())
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(
            text(label)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .min_w(64.0),
        );
    items.into_iter().fold(group, |g, (id, text, on, to)| {
        g.child(pill(format!("timelapse-{key}-{id}"), text, on, to, k))
    })
}

/// A value with a button each way; `None` greys a way out.
fn stepper(
    key: &str,
    label: String,
    shown: String,
    less: Option<Action>,
    more: Option<Action>,
    k: &Kit,
) -> El {
    let button = |glyph: &'static rune::Icon, name: String, to: Option<Action>, tail: &str| {
        let disabled = to.is_none();
        IconButton::new(glyph)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Large)
            .label(name)
            .disabled(disabled)
            .on_press(move |s: &mut App| {
                if let Some(to) = &to {
                    act(s, to.clone())
                }
            })
            .build(k)
            .key(format!("timelapse-{key}-{tail}"))
    };
    row()
        .key(format!("timelapse-{key}"))
        .role("group")
        .label(label.clone())
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(label.clone())
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w(110.0),
        )
        .child(button(&lucide::MINUS, tr!("Lower {}", label), less, "less"))
        .child(
            text(shown)
                .key(format!("timelapse-{key}-value"))
                .font(k.ty.small_medium)
                .color(k.c.text_strong)
                .min_w(64.0)
                .align(rune::Align::Center),
        )
        .child(button(&lucide::PLUS, tr!("Raise {}", label), more, "more"))
}

fn color_of(corner: Corner) -> &'static str {
    match corner {
        Corner::TopLeft => "Top left",
        Corner::TopRight => "Top right",
        Corner::BottomLeft => "Bottom left",
        Corner::BottomRight => "Bottom right",
    }
}

/// What the video is made of, the colony's pictures in order for the range bar: dated ones.
fn dated(colony: &Colony, keep: bool) -> Vec<GameDate> {
    colony.shown(keep).filter_map(|f| f.date).collect()
}

fn day(d: GameDate) -> (u32, u8, u8) {
    (d.year, d.quadrum, d.day)
}

/// A track the pointer drags along: `at` is 0 to 1 along it. A press alone counts.
fn track(
    key: &str,
    label: String,
    fill: (f32, f32),
    colour: rune::Color,
    k: &Kit,
    on: impl Fn(&mut App, f32, Phase, f32) + 'static,
) -> El {
    let (from, to) = (fill.0.clamp(0.0, 1.0), fill.1.clamp(0.0, 1.0));
    el().key(key.to_owned())
        .role("slider")
        .label(label)
        .focusable(true)
        .w_full()
        .h(22.0)
        .center_y()
        .cursor(rune::Cursor::ResizeColumn)
        // A focused bar still answers to the playback keys.
        .on_key(on_key)
        .child(
            row()
                .w_full()
                .h(8.0)
                .radius(4.0)
                .fill(k.c.layer_02)
                .child(el().w_frac(from).h_full())
                .child(
                    el().w_frac((to - from).max(0.0))
                        .h_full()
                        .radius(4.0)
                        .fill(colour),
                ),
        )
        .on_drag(move |s: &mut App, d: &mut Drag, _: &mut Tx| {
            if d.cancelled() || d.w <= 0.0 {
                return;
            }
            let start = (d.start_x / d.w).clamp(0.0, 1.0);
            on(s, (d.x / d.w).clamp(0.0, 1.0), d.phase, start);
        })
}

fn round_to(frac: f32, len: usize) -> usize {
    (frac * len.saturating_sub(1) as f32).round() as usize
}

/// A heading for a group of cards: what they are for.
fn group(says: String) -> El {
    atlas::label(says)
}

pub fn body(s: &App, k: &Kit) -> El {
    let Some(ed) = s.timelapse.editor.as_ref() else {
        return col();
    };
    let colony = s
        .timelapse
        .found
        .as_ref()
        .and_then(|f| f.colonies.iter().find(|c| c.id == ed.project.colony));
    // Wide: the picture and its controls on the left, the settings in their own scrolling
    // column on the right. Narrow: one column that scrolls as a whole.
    let available = super::workshop::window_width(s) - INSET * 2.0;
    let wide = available >= MIN_MAIN + SIDE + GUTTER;
    let width = if wide {
        available - SIDE - GUTTER
    } else {
        available
    };
    let main = col()
        .key("timelapse-editor-main")
        .grow(1.0)
        .min_w(MIN_MAIN)
        .gap(10.0);
    // Only the wide layout has a fixed height to share out; a column that scrolls as a whole
    // takes each part at its own height, so the picture never spills over its controls.
    let main = if wide {
        main.h_full().min_h(0.0)
    } else {
        main.shrink_by(0.0)
    };
    let main = main
        .child(stage(ed, colony, width, wide, k))
        .child(dock(s, ed, colony, width, k));

    let cards = col()
        .key("timelapse-editor-cards")
        .w_full()
        .gap(10.0)
        .child(group(tr("Output").into()))
        .child(super::timelapse_export::export_card(s, ed, k))
        .child(video_card(ed, k))
        .child(group(tr("Capture and text").into()))
        .child(framing_card(ed, colony, k))
        .child(writing_card(ed, k));
    let side = col().key("timelapse-editor-side").w(SIDE).min_h(0.0);
    let side = if wide {
        side.h_full()
            .scroll(rune::ScrollSpec::default())
            .child(cards)
            .scroll_bar(k)
    } else {
        side.child(cards)
    };

    let body_row = row()
        .key("timelapse-editor-body")
        .w_full()
        .gap(GUTTER)
        .flex_wrap()
        .child(main)
        .child(side);
    let body_row = if wide {
        body_row.grow(1.0).min_h(0.0)
    } else {
        body_row
    };
    let column = col()
        .key("timelapse-editor-column")
        .w_full()
        .gap(10.0)
        .child(header(ed, k))
        .child(body_row);
    if wide {
        col()
            .key("timelapse-editor")
            .w_full()
            .h_full()
            .min_h(0.0)
            .px(INSET)
            .pt(16.0)
            .child(column.h_full().min_h(0.0))
    } else {
        col()
            .key("timelapse-editor")
            .w_full()
            .h_full()
            .min_h(0.0)
            .px(INSET)
            .py(16.0)
            .scroll(rune::ScrollSpec::default())
            .child(column)
            .scroll_bar(k)
    }
}

fn header(ed: &Editor, k: &Kit) -> El {
    let title = if let Some(draft) = &ed.rename {
        let input = TextInput::new(draft)
            .placeholder(tr("Timelapse name"))
            .label(tr("Timelapse name"))
            .width(None)
            .on_edit(|s: &mut App| {
                s.timelapse
                    .editor
                    .as_mut()
                    .and_then(|ed| ed.rename.as_mut())
                    .expect("rename draft is open")
            })
            .on_submit(|s: &mut App, _: &mut Tx| act(s, Action::TimelapseRenameSave))
            .build(k)
            .key("timelapse-rename-input")
            .grow(1.0)
            .min_w(120.0);
        row()
            .key("timelapse-rename-row")
            .gap(8.0)
            .center_y()
            .child(input)
            .child(
                Button::new(tr("Save"))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Large)
                    .on_press(|s: &mut App| act(s, Action::TimelapseRenameSave))
                    .build(k)
                    .key("timelapse-rename-save"),
            )
            .child(
                Button::new(tr("Cancel"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .on_press(|s: &mut App| act(s, Action::TimelapseRenameCancel))
                    .build(k)
                    .key("timelapse-rename-cancel"),
            )
    } else {
        row()
            .key("timelapse-title-row")
            .gap(10.0)
            .center_y()
            .child(
                text(ed.project.name.clone())
                    .key("timelapse-project-name")
                    .font(k.ty.body_medium)
                    .color(k.c.text_strong)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                Button::new(tr("Rename"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .on_press(|s: &mut App| act(s, Action::TimelapseRenameStart))
                    .build(k)
                    .key("timelapse-rename"),
            )
    }
    .grow(1.0)
    .min_w(0.0);
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            Button::new(tr("All timelapses"))
                .icon(&lucide::ARROW_LEFT)
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::TimelapseClose))
                .build(k)
                .key("timelapse-back"),
        )
        .child(title)
}

/// The dark stage the picture sits on: a contained map, never cropped by the window.
fn stage(ed: &Editor, colony: Option<&Colony>, width: f32, wide: bool, k: &Kit) -> El {
    let stage = col().key("timelapse-stage").w_full();
    let stage = if wide {
        stage.grow(1.0).min_h(0.0)
    } else {
        stage.shrink_by(0.0)
    };
    stage
        .center()
        .padding(10.0)
        .radius(8.0)
        .fill(atlas::t().well)
        .child(preview(ed, colony, width, k))
}

fn preview(ed: &Editor, colony: Option<&Colony>, width: f32, k: &Kit) -> El {
    let (w, h) = playback::preview_size(ed.out());
    let aspect = w as f32 / h as f32;
    let at = ed.play.at;
    let total = ed.sel.play.len();
    let about = ed
        .playing_at()
        .and_then(|i| colony.map(|c| &c.frames[i]))
        .and_then(|f| f.date)
        .map(|d| d.said())
        .unwrap_or_default();
    let frame = el()
        .key("timelapse-preview")
        .role("img")
        .label(match colony {
            Some(c) => tr!("Frame {} of {}, {}, {}", at + 1, total, c.title(), about),
            None => tr("No picture").into(),
        })
        .w_full()
        .max_w(preview_max_w(width, aspect))
        .aspect_ratio(aspect)
        .radius(6.0)
        .clip_rounded(6.0)
        .border(1.0, k.c.border_weak)
        .fill(atlas::t().well)
        .cursor(rune::Cursor::Grab);
    let frame = match ed.ring.get(at) {
        Some(pixels) => frame.pixels_fit(&pixels, SurfaceFit::Fill),
        None => frame.center().child(
            text(tr("Preparing the preview…"))
                .font(k.ty.small)
                .color(k.c.text_faint),
        ),
    };
    // Dragging the picture moves what part of it is shown.
    let source = ed.source;
    let frame = frame.on_drag(move |s: &mut App, d: &mut Drag, _: &mut Tx| {
        if d.cancelled() || d.w <= 0.0 || d.h <= 0.0 {
            return;
        }
        let [last_x, last_y] = d.data_xy();
        d.set_data_xy([d.dx, d.dy]);
        if d.phase == Phase::Down {
            return;
        }
        let Some(ed) = s.timelapse.editor.as_ref() else {
            return;
        };
        let out = ed.out();
        let view = ed.project.view;
        let (_, _, rw, rh) = compose::region(source, out, ed.project.fit, view);
        let (sw, sh) = (source.0.max(1) as f32, source.1.max(1) as f32);
        // The drag carries the picture along: the centre moves the other way.
        let x = view.x - (d.dx - last_x) / d.w * rw as f32 / sw;
        let y = view.y - (d.dy - last_y) / d.h * rh as f32 / sh;
        if (x, y) != (view.x, view.y) {
            act(s, edit(|e| e.pan = Some((x, y))));
        }
    });
    // Narrower than the column when the window is short, and in the middle of it.
    col().w_full().items_center().child(frame)
}

/// The fixed bottom of the picture: the transport, the scrub bar, the filmstrip, the trim range
/// and the notes. It never scrolls away.
fn dock(s: &App, ed: &Editor, colony: Option<&Colony>, width: f32, k: &Kit) -> El {
    col()
        .key("timelapse-dock")
        .w_full()
        .gap(10.0)
        .pb(8.0)
        .child(transport(ed, k))
        .child(scrub(ed, k))
        .child(strip(ed, colony, width, k))
        .child(range(s, ed, colony, k))
        .child(footer(ed, colony, k))
}

fn transport(ed: &Editor, k: &Kit) -> El {
    let playing = ed.play.playing;
    let total = ed.sel.play.len();
    let toggle_play = small(
        match playing {
            true => tr("Pause").into(),
            false => tr("Play").into(),
        },
        k,
    )
    .variant(ButtonVariant::Submit)
    .on_press(move |s: &mut App| act(s, Action::TimelapsePlay { on: !playing }))
    .build(k)
    .key("timelapse-play")
    .a11y_selected(playing);
    let step = |key: &'static str, label: String, by: i32| {
        small(label, k)
            .variant(ButtonVariant::GhostMuted)
            .on_press(move |s: &mut App| act(s, Action::TimelapseStep { by }))
            .build(k)
            .key(key)
    };
    row()
        .key("timelapse-transport")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(toggle_play)
        .child(step("timelapse-step-prev", tr("Previous").into(), -1))
        .child(step("timelapse-step-next", tr("Next").into(), 1))
        .child(switch(
            "timelapse-loop",
            tr("Loop").into(),
            ed.play.looping,
            Action::TimelapseLoop {
                on: !ed.play.looping,
            },
            k,
        ))
        .child(
            text(match ed.play.buffering {
                true => tr("Buffering…").to_owned(),
                false => tr!("{} of {}", (ed.play.at + 1).min(total), total),
            })
            .key("timelapse-position")
            .font(k.ty.small)
            .color(k.c.text_muted),
        )
}

fn scrub(ed: &Editor, k: &Kit) -> El {
    let total = ed.sel.play.len();
    let frac = match total {
        0 | 1 => 0.0,
        n => ed.play.at as f32 / (n - 1) as f32,
    };
    track(
        "timelapse-scrub",
        tr!("Scrub the preview, picture {} of {}", ed.play.at + 1, total),
        (0.0, frac),
        k.c.bg_accent,
        k,
        move |s, at, _, _| {
            let Some(ed) = s.timelapse.editor.as_ref() else {
                return;
            };
            let frame = round_to(at, ed.sel.play.len());
            if frame != ed.play.at {
                act(s, Action::TimelapseSeek { frame });
            }
        },
    )
}

/// The pictures around the playhead, with a button to leave one out. On a short window only the
/// button's line is kept.
fn strip(ed: &Editor, colony: Option<&Colony>, width: f32, k: &Kit) -> El {
    let leave = leave_out(ed, colony, k);
    if collapsed() {
        return col().key("timelapse-filmstrip").w_full().gap(6.0).child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(atlas::label(tr("Pictures")))
                .child(el().grow(1.0))
                .child(leave),
        );
    }
    col()
        .key("timelapse-filmstrip")
        .w_full()
        .gap(6.0)
        .child(thumbnails(ed, colony, width, k))
        .child(row().gap(8.0).center_y().child(leave))
}

/// The "Leave out" button for the picture in focus, or the one playing.
fn leave_out(ed: &Editor, colony: Option<&Colony>, k: &Kit) -> El {
    let focused = ed
        .focus
        .clone()
        .or_else(|| colony.and_then(|c| ed.playing_at().map(|i| c.frames[i].file.clone())));
    let is_out = focused
        .as_ref()
        .is_some_and(|f| ed.project.excluded.contains(f));
    small(
        match is_out {
            true => tr("Bring back").into(),
            false => tr("Leave out").into(),
        },
        k,
    )
    .variant(match is_out {
        true => ButtonVariant::Neutral,
        false => ButtonVariant::GhostMuted,
    })
    .disabled(focused.is_none())
    .on_press(move |s: &mut App| {
        if let Some(file) = &focused {
            act(
                s,
                Action::TimelapseLeaveOut {
                    frame: file.clone(),
                    out: !is_out,
                },
            )
        }
    })
    .build(k)
    .key("timelapse-leave-out")
}

/// The thumbnails of the pictures around the playhead; a click picks one.
fn thumbnails(ed: &Editor, colony: Option<&Colony>, width: f32, k: &Kit) -> El {
    let mut strip = row()
        .key("timelapse-strip")
        .role("list")
        .label(tr("Pictures"))
        .w_full()
        .gap(4.0)
        .clip_rounded(0.0);
    let (Some(colony), Some(centre)) = (colony, colony.and_then(|c| ed.centre(c))) else {
        return strip.child(note(
            "timelapse-strip-empty",
            tr("No pictures in this range").into(),
            k,
        ));
    };
    let browse = &ed.sel.browse;
    let Some(here) = browse.iter().position(|&i| i == centre) else {
        return strip;
    };
    let count = (((width + 4.0) / (THUMB.0 + 4.0)) as usize).clamp(1, STRIP);
    let first = here
        .saturating_sub(count / 2)
        .min(browse.len().saturating_sub(count));
    let root = cache::root(&ed.cache_data());
    for (n, &i) in browse.iter().enumerate().skip(first).take(count) {
        let f = &colony.frames[i];
        let out = ed.project.excluded.contains(&f.file);
        let on = n == here;
        let when = f.date.map(|d| d.said()).unwrap_or_else(|| f.file.clone());
        let file = f.file.clone();
        let pixels = ed
            .cached(i)
            .then(|| {
                ed.thumbs.get(
                    &cache::path_of(&root, &colony.id, &f.file, f.bytes, f.modified),
                    Want::Fill(128, 72),
                )
            })
            .flatten();
        let thumb = el()
            .key(format!("timelapse-frame-{n}"))
            .role("button")
            .label(match out {
                true => tr!("{} (left out)", when),
                false => when,
            })
            .a11y_selected(on)
            .focusable(true)
            .w(THUMB.0)
            .h(THUMB.1)
            .radius(4.0)
            .clip_rounded(4.0)
            .fill(atlas::t().well)
            .border(
                if on { 2.0 } else { 1.0 },
                match (on, out) {
                    (true, _) => k.c.border_focus,
                    (false, true) => k.c.danger.border,
                    (false, false) => k.c.border_weak,
                },
            )
            .on_press(move |s: &mut App| act(s, Action::TimelapseFocus { file: file.clone() }));
        let thumb = match pixels {
            Some(p) => thumb.pixels_fit(&p, SurfaceFit::Fill),
            None => thumb,
        };
        strip = strip.child(
            col().gap(2.0).items_center().child(thumb).child(
                text(match out {
                    true => tr("Out").to_owned(),
                    false => f.date.map_or_else(String::new, |d| d.year.to_string()),
                })
                .font(k.ty.small)
                .color(if out { k.c.danger.fg } else { k.c.text_faint }),
            ),
        );
    }
    strip
}

fn range(s: &App, ed: &Editor, colony: Option<&Colony>, k: &Kit) -> El {
    let keep = ed.project.keep_abandoned;
    let dates = colony.map(|c| dated(c, keep)).unwrap_or_default();
    let n = dates.len();
    let p = &ed.project;
    let first = p
        .from
        .and_then(|f| dates.iter().position(|d| day(*d) >= day(f)))
        .unwrap_or(0);
    let last =
        p.to.and_then(|t| dates.iter().rposition(|d| day(*d) <= day(t)))
            .unwrap_or(n.saturating_sub(1));
    let along = |i: usize| match n {
        0 | 1 => 0.0,
        n => i as f32 / (n - 1) as f32,
    };
    let said = |i: usize| dates.get(i).map(|d| d.said()).unwrap_or_default();
    let bar = track(
        "timelapse-range",
        tr!("Range of the video, from {} to {}", said(first), said(last)),
        (along(first), along(last)),
        k.c.text_faint,
        k,
        {
            let dates = dates.clone();
            move |s, at, phase, start| {
                if dates.is_empty() {
                    return;
                }
                // A press picks the nearer end; the gesture keeps it (from its start).
                let Some(ed) = s.timelapse.editor.as_ref() else {
                    return;
                };
                let p = &ed.project;
                let n = dates.len();
                let at_i = round_to(at, n);
                let (a, b) = (
                    p.from
                        .and_then(|f| dates.iter().position(|d| day(*d) >= day(f)))
                        .unwrap_or(0),
                    p.to.and_then(|t| dates.iter().rposition(|d| day(*d) <= day(t)))
                        .unwrap_or(n - 1),
                );
                let start_i = round_to(start, n);
                let moves_start = start_i.abs_diff(a) <= start_i.abs_diff(b);
                let _ = phase;
                let date = dates[at_i];
                match moves_start {
                    true if at_i <= b && at_i != a => {
                        act(s, edit(|e| e.from = Some(date)));
                    }
                    false if at_i >= a && at_i != b => {
                        act(s, edit(|e| e.to = Some(date)));
                    }
                    _ => {}
                }
            }
        },
    );
    let here = ed
        .playing_at()
        .and_then(|i| colony.map(|c| c.frames[i].date))
        .flatten();
    let _ = s;
    let button = |key: &'static str, label: String, to: Option<Action>| {
        let disabled = to.is_none();
        small(label, k)
            .variant(ButtonVariant::GhostMuted)
            .disabled(disabled)
            .on_press(move |s: &mut App| {
                if let Some(to) = &to {
                    act(s, to.clone())
                }
            })
            .build(k)
            .key(key)
    };
    col()
        .key("timelapse-range-card")
        .w_full()
        .gap(4.0)
        .child(bar)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text(tr!("From {} to {}", said(first), said(last)))
                        .key("timelapse-range-says")
                        .font(k.ty.small)
                        .color(k.c.text_muted),
                )
                .child(button(
                    "timelapse-from-here",
                    tr("Start here").into(),
                    here.map(|d| edit(move |e| e.from = Some(d))),
                ))
                .child(button(
                    "timelapse-to-here",
                    tr("End here").into(),
                    here.map(|d| edit(move |e| e.to = Some(d))),
                ))
                .child(button(
                    "timelapse-whole-run",
                    tr("Whole run").into(),
                    (p.from.is_some() || p.to.is_some())
                        .then(|| edit(|e| e.whole_run = Some(true))),
                )),
        )
}

fn video_card(ed: &Editor, k: &Kit) -> El {
    let p = &ed.project;
    let presets: Vec<_> = RenderPreset::ALL
        .into_iter()
        .chain((p.preset == RenderPreset::Custom).then_some(RenderPreset::Custom))
        .map(|r| {
            (
                r.key().to_owned(),
                tr(r.label()).to_owned(),
                p.preset == r,
                Action::TimelapseRenderPreset { preset: r },
            )
        })
        .collect();
    let sizes: Vec<_> = Size::ALL
        .into_iter()
        .map(|z| {
            (
                z.key().to_owned(),
                tr(z.label()).to_owned(),
                p.size == z,
                edit(move |e| e.size = Some(z)),
            )
        })
        .collect();
    let fits = [(Fit::Cover, "Fill"), (Fit::Contain, "Fit inside")]
        .into_iter()
        .map(|(f, name)| {
            (
                format!("{f:?}").to_lowercase(),
                tr(name).to_owned(),
                p.fit == f,
                edit(move |e| e.fit = Some(f)),
            )
        })
        .collect();
    let n = |v: u32, by: i32, range: &std::ops::RangeInclusive<u32>| {
        let to = |t: i64| {
            let t = t.clamp(i64::from(*range.start()), i64::from(*range.end())) as u32;
            (t != v).then_some(t)
        };
        (
            to(i64::from(v) - i64::from(by)),
            to(i64::from(v) + i64::from(by)),
        )
    };
    let (fl, fm) = n(p.fps, 1, &project::FPS);
    let (nl, nm) = n(p.every_nth, 1, &project::NTH);
    let (hl, hm) = n(p.hold_last_s, 1, &project::HOLD);
    let per_year = ed.per_year().map(|v| {
        tr!(
            "About {} s per in-game year",
            format!("{:.1}", v / p.fps.max(1) as f32)
        )
    });
    // The source's own size, and what the file will be encoded at: the size option decides.
    let (sw, sh) = ed.source;
    let (ew, eh) = export::dimensions(ed);
    let body = col()
        .gap(8.0)
        .child(pills("render-preset", tr("Preset").into(), presets, k))
        .child(stepper(
            "fps",
            tr("Speed").into(),
            tr!("{} fps", p.fps),
            fl.map(|v| edit(move |e| e.fps = Some(v))),
            fm.map(|v| edit(move |e| e.fps = Some(v))),
            k,
        ))
        .child(stepper(
            "nth",
            tr("Every Nth frame").into(),
            p.every_nth.to_string(),
            nl.map(|v| edit(move |e| e.nth = Some(v))),
            nm.map(|v| edit(move |e| e.nth = Some(v))),
            k,
        ))
        .child(stepper(
            "hold",
            tr("Hold the end").into(),
            tr!("{} s", p.hold_last_s),
            hl.map(|v| edit(move |e| e.hold = Some(v))),
            hm.map(|v| edit(move |e| e.hold = Some(v))),
            k,
        ))
        .children(per_year.map(|says| note("timelapse-per-year", says, k)))
        .child(pills("size", tr("Size").into(), sizes, k))
        .child(pills("fit", tr("Picture").into(), fits, k))
        .child(
            col()
                .key("timelapse-dimensions")
                .w_full()
                .gap(2.0)
                .child(note(
                    "timelapse-source-size",
                    tr!("Source pictures {} × {} px", sw, sh),
                    k,
                ))
                .child(note(
                    "timelapse-encoded-size",
                    tr!("Encoded video {} × {} px", ew, eh),
                    k,
                )),
        );
    card("timelapse-video-card", tr("Video"), None, body, k)
}

fn writing_card(ed: &Editor, k: &Kit) -> El {
    let o = &ed.project.overlay;
    let forms = DateForm::ALL
        .into_iter()
        .map(|f| {
            (
                f.key().to_owned(),
                tr(f.label()).to_owned(),
                o.date_form == f,
                edit(move |e| e.date_form = Some(f)),
            )
        })
        .collect();
    let styles = Style::ALL
        .into_iter()
        .map(|st| {
            (
                st.key().to_owned(),
                tr(st.label()).to_owned(),
                o.style == st,
                edit(move |e| e.style = Some(st)),
            )
        })
        .collect();
    let corners = |key: &str, now: Corner, to: fn(&mut Edit, Corner)| {
        pills(
            key,
            tr("Corner").into(),
            Corner::ALL
                .into_iter()
                .map(|c| {
                    (
                        c.key().to_owned(),
                        tr(color_of(c)).to_owned(),
                        now == c,
                        edit(move |e| to(e, c)),
                    )
                })
                .collect(),
            k,
        )
    };
    let size = |v: f32| {
        let to = |t: f32| {
            let t = t.clamp(0.5, 2.0);
            ((t - o.scale).abs() > f32::EPSILON).then(|| edit(move |e| e.text_size = Some(t)))
        };
        let _ = v;
        (to(o.scale - 0.25), to(o.scale + 0.25))
    };
    let (sl, sm) = size(o.scale);
    let mut body = col().gap(8.0).child(switch(
        "timelapse-date",
        tr("Show the date").into(),
        o.date,
        edit(|e| e.date = Some(!o.date)),
        k,
    ));
    if o.date {
        body = body
            .child(pills("date-form", tr("Look").into(), forms, k))
            .child(corners("date-corner", o.date_corner, |e, c| {
                e.date_corner = Some(c)
            }))
            .child(switch(
                "timelapse-hour",
                tr("Show the hour").into(),
                o.hour,
                edit(|e| e.hour = Some(!o.hour)),
                k,
            ));
    }
    body = body.child(switch(
        "timelapse-name",
        tr("Show the colony name").into(),
        o.name,
        edit(|e| e.name = Some(!o.name)),
        k,
    ));
    if o.name {
        body = body.child(corners("name-corner", o.name_corner, |e, c| {
            e.name_corner = Some(c)
        }));
    }
    body = body
        .child(pills("style", tr("Style").into(), styles, k))
        .child(stepper(
            "text-size",
            tr("Text size").into(),
            format!("{:.2}x", o.scale),
            sl,
            sm,
            k,
        ))
        .child(switch(
            "timelapse-year-pop",
            tr("Make the year grow when it changes").into(),
            o.year_pop,
            edit(|e| e.year_pop = Some(!o.year_pop)),
            k,
        ));
    card("timelapse-writing-card", tr("Writing"), None, body, k)
}

fn framing_card(ed: &Editor, colony: Option<&Colony>, k: &Kit) -> El {
    let _ = colony;
    let v = ed.project.view;
    let to = |z: f32| {
        let z = z.clamp(1.0, View::MOST_ZOOM);
        ((z - v.zoom).abs() > f32::EPSILON).then(|| edit(move |e| e.zoom = Some(z)))
    };
    let body = col()
        .key("timelapse-crop")
        .role("group")
        .label(tr("Crop and pan"))
        .gap(8.0)
        .child(stepper(
            "zoom",
            tr("Zoom").into(),
            format!("{:.1}x", v.zoom),
            to(v.zoom - 0.5),
            to(v.zoom + 0.5),
            k,
        ))
        .child(note(
            "timelapse-crop-hint",
            tr("Drag the picture to move what is shown.").into(),
            k,
        ))
        .child(
            row().child(
                small(tr("Reset view").into(), k)
                    .variant(ButtonVariant::GhostMuted)
                    .disabled(v == View::default())
                    .on_press(|s: &mut App| {
                        act(s, edit(|e| (e.zoom, e.pan) = (Some(1.0), Some((0.5, 0.5)))))
                    })
                    .build(k)
                    .key("timelapse-crop-reset"),
            ),
        );
    card("timelapse-framing-card", tr("Framing"), None, body, k)
}

fn footer(ed: &Editor, colony: Option<&Colony>, k: &Kit) -> El {
    let sel = &ed.sel;
    let mut notes = col().key("timelapse-notes").w_full().gap(2.0).child(
        text(crate::timelapse::editor::summary_of(ed))
            .key("timelapse-summary")
            .font(k.ty.small_medium)
            .color(k.c.text_strong),
    );
    if let Some(c) = colony {
        if c.older > 0 {
            notes = notes.child(note(
                "timelapse-older",
                tr_n!(
                    c.older,
                    "{} older re-render ignored",
                    "{} older re-renders ignored"
                ),
                k,
            ));
        }
        let reloaded = c.reloaded();
        if reloaded > 0 {
            notes = notes.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .child(note(
                        "timelapse-reloaded",
                        tr_n!(
                            reloaded,
                            "{} picture from a run you reloaded",
                            "{} pictures from a run you reloaded"
                        ),
                        k,
                    ))
                    .child(switch(
                        "timelapse-keep-abandoned",
                        tr("Keep them").into(),
                        ed.project.keep_abandoned,
                        edit(|e| e.keep_abandoned = Some(!ed.project.keep_abandoned)),
                        k,
                    )),
            );
        }
    }
    if sel.left_out > 0 {
        notes = notes.child(note(
            "timelapse-left-out",
            tr_n!(sel.left_out, "{} picture left out", "{} pictures left out"),
            k,
        ));
    }
    if sel.missing > 0 {
        notes = notes.child(note(
            "timelapse-missing",
            tr_n!(
                sel.missing,
                "{} picture is missing and skipped",
                "{} pictures are missing and skipped"
            ),
            k,
        ));
    }
    let mut footer = col()
        .key("timelapse-editor-footer")
        .w_full()
        .gap(6.0)
        .child(notes);
    if let Some(cache) = &ed.cache
        && !cache.complete()
    {
        let (done, total) = (cache.done(), cache.total().max(1));
        let stopped = cache.stopped();
        footer = footer.child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    text(match stopped {
                        true => tr("Preview preparation stopped").to_owned(),
                        false => tr!("Preparing preview {}/{}", done, total),
                    })
                    .key("timelapse-progress-says")
                    .font(k.ty.small)
                    .color(k.c.text_muted),
                )
                .child(
                    row()
                        .key("timelapse-progress")
                        .role("progressbar")
                        .label(tr!("Preparing preview {}/{}", done, total))
                        .grow(1.0)
                        .h(6.0)
                        .radius(3.0)
                        .fill(k.c.layer_02)
                        .child(
                            el().w_frac(done as f32 / total as f32)
                                .h_full()
                                .radius(3.0)
                                .fill(k.c.bg_accent),
                        ),
                )
                .child(match stopped {
                    true => small(tr("Prepare again").into(), k)
                        .on_press(|s: &mut App| act(s, Action::TimelapsePrepare))
                        .build(k)
                        .key("timelapse-prepare"),
                    false => small(tr("Cancel").into(), k)
                        .variant(ButtonVariant::GhostMuted)
                        .on_press(|s: &mut App| act(s, Action::TimelapsePrepareCancel))
                        .build(k)
                        .key("timelapse-cancel"),
                }),
        );
    }
    footer
}

/// Space plays or pauses, the arrows step, Home and End jump, while the editor is open.
pub fn on_key(s: &mut App, ev: &KeyEvent, _: &mut Tx) -> bool {
    use rune::Key;
    let Some(ed) = s.timelapse.editor.as_ref() else {
        return false;
    };
    if ed.rename.is_some() || ev.mods.ctrl || ev.mods.alt || ev.mods.cmd {
        return false;
    }
    let last = ed.sel.play.len().saturating_sub(1);
    let playing = ed.play.playing;
    match &ev.key {
        Key::Text(c) if c == " " => act(s, Action::TimelapsePlay { on: !playing }),
        Key::Left => act(s, Action::TimelapseStep { by: -1 }),
        Key::Right => act(s, Action::TimelapseStep { by: 1 }),
        Key::Home => act(s, Action::TimelapseSeek { frame: 0 }),
        Key::End => act(s, Action::TimelapseSeek { frame: last }),
        _ => return false,
    }
    true
}
