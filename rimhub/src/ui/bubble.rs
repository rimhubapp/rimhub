//! The assistant's round button at a corner of the window, and the floating chat it opens beside
//! itself. Both are overlays: they stay on every screen, the chat keeps its conversation while
//! the player moves between screens, and neither covers the top bar or the status bar.
//!
//! The bubble can be pressed and dragged: a click without movement opens the chat, a drag moves
//! it and, on release, it settles in the nearest of the four corners (remembered). The chat opens
//! toward the window's centre from whichever corner the bubble is in.
//!
//! They are drawn before the modal layers (the palette, confirmations, the tour), so those sit
//! on top, and the bubble is left out while one is open. The chat's body is the Assistant
//! panel's own (`assistant::body`), so the docked panel and the floating chat are one
//! conversation; when the docked panel is on screen the bubble takes the player there instead
//! of drawing a second copy. Esc minimises the chat; a running answer is stopped first.

use crate::language::tr;
use crate::tr;
use rune::{Cursor, Drag, El, Key, KeyEvent, Phase, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

use super::atlas::BAR as TOP;
use super::chrome::STATUS;
use super::{act, atlas, lucide};
use crate::app::{Action, App};
use crate::assistant::chat::{Corner, FLOAT_MAX, FLOAT_MIN, docked_visible};

pub const BUBBLE: f32 = 40.0;
/// Space kept round the bubble and the chat.
const GAP: f32 = 12.0;
/// Between the bubble and the chat.
const LIFT: f32 = 8.0;
/// A press that travels less than this is a click.
const CLICK: f32 = 4.0;

/// A modal thing is open: the bubble waits until it is gone. (Not the tour: it points at the
/// bubble, and its own layer already dims it.)
pub fn covered(s: &App) -> bool {
    s.palette.open
        || s.confirm.is_some()
        || s.gallery.is_open()
        || s.copy_removal.asking().is_some()
        || s.mod_menu.keys_open
}

/// Where the bubble rests in `corner`: clear of the top bar and the status bar.
pub fn bubble_rect(window: (f32, f32), corner: Corner) -> [f32; 4] {
    let x = if corner.right() {
        window.0 - GAP - BUBBLE
    } else {
        GAP
    };
    let y = if corner.bottom() {
        window.1 - STATUS - GAP - BUBBLE
    } else {
        TOP + GAP
    };
    [x, y, BUBBLE, BUBBLE]
}

/// The corner nearest the point (a dragged bubble's centre).
pub fn nearest_corner(window: (f32, f32), at: (f32, f32)) -> Corner {
    match (at.0 > window.0 / 2.0, at.1 > window.1 / 2.0) {
        (false, false) => Corner::TopLeft,
        (true, false) => Corner::TopRight,
        (false, true) => Corner::BottomLeft,
        (true, true) => Corner::BottomRight,
    }
}

/// The floating chat: its remembered size, kept inside the window, opening toward the centre
/// from the bubble's corner.
pub fn float_rect(s: &App, window: (f32, f32)) -> [f32; 4] {
    let cfg = &s.settings.prefs.assistant;
    let corner = cfg.bubble_corner;
    let bubble = bubble_rect(window, corner);
    let w = cfg.float_w.min(window.0 - 2.0 * GAP).max(160.0);
    let x = if corner.right() {
        window.0 - GAP - w
    } else {
        GAP
    };
    if corner.bottom() {
        let bottom = bubble[1] - LIFT;
        let h = cfg.float_h.min(bottom - TOP - GAP).max(160.0);
        [x, bottom - h, w, h]
    } else {
        let top = bubble[1] + BUBBLE + LIFT;
        let h = cfg.float_h.min(window.1 - STATUS - GAP - top).max(160.0);
        [x, top, w, h]
    }
}

pub fn overlay(s: &App, k: &Kit, window: (f32, f32), layer: &mut Vec<El>) {
    if covered(s) {
        return;
    }
    let docked = docked_visible(s);
    // One chat on screen: the docked panel's, when it is there.
    if s.chat.float_open && !docked {
        layer.push(float(s, k, float_rect(s, window)));
    }
    // Redesigned pages keep their actions at the foot, which a floating button would cover;
    // there the utility bar's Assistant button opens the chat. The bubble stays on Mods, and
    // comes back anywhere a review is waiting. Never over the survey, whose buttons are there.
    let wanted = !s.layout.contains(&crate::layout::Panel::Survey)
        && (s.screen == crate::layout::Screen::Mods
            || s.settings.prefs.nav != crate::prefs::Nav::Rail
            || s.chat.review.unseen > 0);
    if s.settings.prefs.assistant.bubble && wanted && (!s.chat.float_open || docked) {
        layer.push(bubble(s, k, window));
    }
}

fn bubble(s: &App, k: &Kit, window: (f32, f32)) -> El {
    let corner = s.settings.prefs.assistant.bubble_corner;
    let mut at = bubble_rect(window, corner);
    let dragging = s.chat.bubble_drag;
    if let Some((dx, dy)) = dragging {
        at[0] += dx;
        at[1] += dy;
    }
    let unseen = s.chat.review.unseen;
    let label = match unseen {
        0 => tr("Assistant").to_owned(),
        n => tr!("Assistant: {} new reviews", n),
    };
    let tone = &k.c.info;
    let badge = (unseen > 0).then(|| {
        row()
            .key("assistant-bubble-badge")
            .absolute(BUBBLE - 18.0, -4.0)
            .h(18.0)
            .min_w(18.0)
            .px(4.0)
            .center()
            .radius(999.0)
            .fill(tone.bg)
            .border(1.0, tone.fg)
            .child(
                text(unseen.to_string())
                    .font(k.ty.text_xsmall_medium)
                    .color(tone.fg),
            )
    });
    let rest = bubble_rect(window, corner);
    let round = el()
        .key("assistant-bubble")
        .role("button")
        .label(label.clone())
        .help(if s.screen == crate::layout::Screen::Logs {
            tr!(
                "Ask the assistant to review log errors ({}+J)",
                super::palette::primary()
            )
        } else {
            tr!("{}  ({}+J)", label, super::palette::primary())
        })
        .focusable(true)
        .size(BUBBLE, BUBBLE)
        .radius(BUBBLE / 2.0)
        .fill(k.c.bg_icon_button_contrast)
        .hover(k.c.submit_hover)
        .center()
        .cursor(if dragging.is_some() {
            Cursor::Grabbing
        } else {
            Cursor::Pointer
        })
        .child(icon(&rune_kit::glyphs::SPARKLE, 18.0).color(k.c.submit_icon))
        .children(badge)
        .on_press(|s: &mut App| {
            // The release of a drag is not a click.
            if std::mem::take(&mut s.chat.bubble_moved) {
                return;
            }
            act(s, Action::AssistantFloat { open: true })
        })
        .on_drag(move |s: &mut App, d: &mut Drag, _: &mut Tx| match d.phase {
            Phase::Down => {
                s.chat.bubble_moved = false;
                s.chat.bubble_drag = None;
            }
            Phase::Move => {
                if d.dx.abs() > CLICK || d.dy.abs() > CLICK || s.chat.bubble_moved {
                    s.chat.bubble_moved = true;
                    s.chat.bubble_drag = Some((d.dx, d.dy));
                }
            }
            Phase::Up => {
                s.chat.bubble_drag = None;
                if d.cancelled() {
                    return;
                }
                if s.chat.bubble_moved {
                    let centre = (rest[0] + BUBBLE / 2.0 + d.dx, rest[1] + BUBBLE / 2.0 + d.dy);
                    let corner = nearest_corner(window, centre);
                    act(s, Action::AssistantBubbleCorner { corner });
                } else {
                    act(s, Action::AssistantFloat { open: true });
                }
            }
        });
    let round = k.elevate(round, &k.elevation.overlay);
    // The tour points at it.
    let round = super::tour::mark(s, round, "assistant-bubble");
    el().key("assistant-bubble-layer")
        .absolute(at[0], at[1])
        .size(at[2], at[3])
        .child(round)
}

/// Esc, with the focus inside the chat, minimises it.
fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Escape && !s.chat.is_running() {
        act(s, Action::AssistantFloat { open: false });
        tx.focus("assistant-bubble", true);
        return true;
    }
    false
}

fn float(s: &App, k: &Kit, at: [f32; 4]) -> El {
    let corner = s.settings.prefs.assistant.bubble_corner;
    let close = IconButton::new(&lucide::X)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .label(tr("Close the assistant"))
        .help(tr("Close the window: the conversation stays in History"))
        .on_press(|s: &mut App| act(s, Action::AssistantFloat { open: false }))
        .build(k)
        .key("assistant-float-min");
    let header = row()
        .key("assistant-float-head")
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(icon(&rune_kit::glyphs::SPARKLE, 14.0).color(k.c.icon_accent))
        .child(
            text(tr("Assistant"))
                .font(k.ty.ui_medium)
                .color(k.c.text_strong),
        )
        .child(el().grow(1.0))
        .child(close);
    // The corner facing the window's centre sizes it: the chat grows away from the bubble.
    let (gx, gy) = (
        if corner.right() { 0.0 } else { at[2] - 14.0 },
        if corner.bottom() { 0.0 } else { at[3] - 14.0 },
    );
    let (sx, sy) = (
        if corner.right() { -1.0 } else { 1.0 },
        if corner.bottom() { -1.0 } else { 1.0 },
    );
    let grip = el()
        .key("assistant-float-resize")
        .absolute(gx, gy)
        .size(14.0, 14.0)
        .role("separator")
        .label(tr("Size the assistant window"))
        .help(tr("Drag to size the window"))
        .focusable(true)
        .cursor(if corner.right() == corner.bottom() {
            Cursor::ResizeNwse
        } else {
            Cursor::ResizeNesw
        })
        .on_drag(move |s: &mut App, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                let cfg = &s.settings.prefs.assistant;
                s.chat.float_start = (cfg.float_w, cfg.float_h);
                return;
            }
            if d.dx.abs() < 1.0 && d.dy.abs() < 1.0 {
                return;
            }
            let (w, h) = s.chat.float_start;
            let (w, h) = match d.cancelled() {
                true => (w, h),
                false => (w + sx * d.dx, h + sy * d.dy),
            };
            act(
                s,
                Action::AssistantFloatSize {
                    width: w.clamp(FLOAT_MIN.0, FLOAT_MAX.0),
                    height: h.clamp(FLOAT_MIN.1, FLOAT_MAX.1),
                },
            );
        });
    let panel = col()
        .key("assistant-float")
        .role("dialog")
        .label(tr("Assistant"))
        .w_full()
        .h_full()
        .radius(12.0)
        .fill(atlas::t().canvas)
        .border(1.0, atlas::t().line)
        .on_key(on_key)
        .child(header)
        .child(super::assistant::body(s, k))
        .child(grip);
    let panel = k.elevate(panel, &k.elevation.overlay);
    el().key("assistant-float-layer")
        .absolute(at[0], at[1])
        .size(at[2], at[3])
        .child(panel)
}
