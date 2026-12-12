//! The assistant's round button at the window's bottom-right corner, and the floating chat it
//! opens above itself. Both are overlays: they stay on every screen, the chat keeps its
//! conversation while the player moves between screens, and neither covers the status bar.
//!
//! They are drawn before the modal layers (the palette, confirmations, the tour), so those sit
//! on top, and the bubble is left out while one is open. The chat's body is the Assistant
//! panel's own (`assistant::body`), so the docked panel and the floating chat are one
//! conversation. Esc minimises it when the focus is inside it; a running answer is stopped first.

use crate::language::tr;
use crate::tr;
use rune::{Cursor, Drag, El, Key, KeyEvent, Phase, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

use super::chrome::STATUS;
use super::{act, lucide, surfaces};
use crate::app::{Action, App};
use crate::assistant::chat::{FLOAT_MAX, FLOAT_MIN};

pub const BUBBLE: f32 = 44.0;
/// Space kept round the bubble and the chat.
const GAP: f32 = 12.0;
/// The chat's bottom is this far above the bubble's top.
const LIFT: f32 = 8.0;

/// A modal thing is open: the bubble waits until it is gone. (Not the tour: it points at the
/// bubble, and its own layer already dims it.)
pub fn covered(s: &App) -> bool {
    s.palette.open
        || s.confirm.is_some()
        || s.gallery.is_open()
        || s.copy_removal.asking().is_some()
        || s.mod_menu.keys_open
}

/// Where the bubble sits: above the status bar, `GAP` from the right edge.
pub fn bubble_rect(window: (f32, f32)) -> [f32; 4] {
    [
        window.0 - GAP - BUBBLE,
        window.1 - STATUS - GAP - BUBBLE,
        BUBBLE,
        BUBBLE,
    ]
}

/// The floating chat: its remembered size, kept inside the window and above the bubble.
pub fn float_rect(s: &App, window: (f32, f32)) -> [f32; 4] {
    let cfg = &s.settings.prefs.assistant;
    let bubble = bubble_rect(window);
    let bottom = bubble[1] - LIFT;
    let w = cfg.float_w.min(window.0 - 2.0 * GAP).max(160.0);
    let h = cfg.float_h.min(bottom - GAP).max(160.0);
    [window.0 - GAP - w, bottom - h, w, h]
}

pub fn overlay(s: &App, k: &Kit, window: (f32, f32), layer: &mut Vec<El>) {
    if covered(s) {
        return;
    }
    if s.chat.float_open {
        layer.push(float(s, k, float_rect(s, window)));
    }
    if s.settings.prefs.assistant.bubble && !s.chat.float_open {
        layer.push(bubble(s, k, bubble_rect(window)));
    }
}

fn bubble(s: &App, k: &Kit, at: [f32; 4]) -> El {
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
    let round = el()
        .key("assistant-bubble")
        .role("button")
        .label(label.clone())
        .help(tr!("{}  ({}+J)", label, super::palette::primary()))
        .focusable(true)
        .size(BUBBLE, BUBBLE)
        .radius(BUBBLE / 2.0)
        .fill(k.c.bg_icon_button_contrast)
        .hover(k.c.submit_hover)
        .center()
        .cursor(Cursor::Pointer)
        .child(icon(&rune_kit::glyphs::SPARKLE, 20.0).color(k.c.submit_icon))
        .children(badge)
        .on_press(|s: &mut App| act(s, Action::AssistantFloat { open: true }));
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
    let minimise = IconButton::new(&lucide::MINUS)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .label(tr("Minimise the assistant"))
        .help(tr("Minimise: the conversation is kept"))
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
        .child(minimise);
    // The top-left corner sizes it: the chat grows up and to the left.
    let grip = el()
        .key("assistant-float-resize")
        .absolute(0.0, 0.0)
        .size(14.0, 14.0)
        .role("separator")
        .label(tr("Size the assistant window"))
        .help(tr("Drag to size the window"))
        .focusable(true)
        .cursor(Cursor::ResizeNwse)
        .on_drag(|s: &mut App, d: &mut Drag, _: &mut Tx| {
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
                false => (w - d.dx, h - d.dy),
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
        .radius(10.0)
        .fill(surfaces().win)
        .border(1.0, k.c.border_weak)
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
