//! The intro tour's window: the whole window dimmed except a cut-out around what the step points
//! at, and a small callout beside it with the step's words, dots, Back / Next (Done on the last)
//! and Skip tour. Escape skips; Left and Right step. Focus is trapped in the callout.
//!
//! The cut-out is four dim panels around the anchor's rect plus a ring; the callout is placed by
//! Rune next to the anchor's key, or centred when the anchor wasn't drawn.

use crate::language::tr;
use crate::tr;
use rune::{El, Key, KeyEvent, Tx, col, el, row, text};
use rune_kit::headless::Dialog;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use super::act;
use crate::app::{Action, App};
use crate::tour::STEPS;

/// Makes `el` report where it's drawn while the tour is pointing at `key`.
pub fn mark(s: &App, el: El, key: &str) -> El {
    if !s.tour.wants(key) {
        return el;
    }
    s.tour.built.borrow_mut().insert(key.to_owned());
    let key = key.to_owned();
    el.on_drawn_layout(move |s: &mut App, rect: [f32; 4]| {
        s.tour.rects.insert(key.clone(), rect);
    })
}

/// Escape skips, the arrows step; everything else is the callout's own.
fn on_key(s: &mut App, ev: &KeyEvent, _: &mut Tx) -> bool {
    let Some(at) = s.tour.step else { return false };
    match ev.key {
        Key::Escape => act(s, Action::TourSkip),
        Key::Right if at + 1 < STEPS.len() => act(s, Action::TourStep { to: at + 1 }),
        Key::Left if at > 0 => act(s, Action::TourStep { to: at - 1 }),
        Key::Right | Key::Left => {}
        _ => return false,
    }
    true
}

pub fn overlay(s: &App, window: (f32, f32), k: &Kit, layer: &mut Vec<El>) {
    let Some(at) = s.tour.step else { return };
    let step = &STEPS[at];
    let last = at + 1 == STEPS.len();
    let target = s.tour.target();
    let dim = k.c.scrim.alpha(0.62);

    // Four panels around the lit rect, or one over everything.
    let scrim = {
        let fill = || el().fill(dim);
        let mut c = el().w_full().h_full();
        match target {
            Some((_, [x, y, w, h])) => {
                let pad = 4.0;
                let (x0, y0) = ((x - pad).max(0.0), (y - pad).max(0.0));
                let (x1, y1) = ((x + w + pad).min(window.0), (y + h + pad).min(window.1));
                c = c
                    .child(fill().absolute(0.0, 0.0).size(window.0, y0))
                    .child(
                        fill()
                            .absolute(0.0, y1)
                            .size(window.0, (window.1 - y1).max(0.0)),
                    )
                    .child(fill().absolute(0.0, y0).size(x0, (y1 - y0).max(0.0)))
                    .child(
                        fill()
                            .absolute(x1, y0)
                            .size((window.0 - x1).max(0.0), (y1 - y0).max(0.0)),
                    )
                    .child(
                        el().key("tour-highlight")
                            .absolute(x0, y0)
                            .size(x1 - x0, y1 - y0)
                            .radius(8.0)
                            .border(2.0, k.c.border_focus),
                    );
            }
            None => c = c.child(fill().absolute(0.0, 0.0).size(window.0, window.1)),
        }
        c
    };

    let dots = (0..STEPS.len()).fold(row().key("tour-dots").gap(6.0).center_y(), |r, n| {
        let on = n == at;
        r.child(
            el().key(format!("tour-dot-{n}"))
                .size(if on { 18.0 } else { 7.0 }, 7.0)
                .radius(4.0)
                .fill(if on { k.c.bg_accent } else { k.c.layer_02 }),
        )
    });
    let back = (at > 0).then(|| {
        Button::new(tr("Back"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::TourStep { to: at - 1 }))
            .build(k)
            .key("tour-back")
    });
    let next = match last {
        true => Button::new(tr("Done"))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::TourDone))
            .build(k)
            .key("tour-done"),
        false => Button::new(tr("Next"))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::TourStep { to: at + 1 }))
            .build(k)
            .key("tour-next")
            .autofocus(),
    };
    let skip = (!last).then(|| {
        Button::new(tr("Skip tour"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::TourSkip))
            .build(k)
            .key("tour-skip")
    });
    let card = col()
        .key("tour")
        .w_full()
        .max_w(340.0)
        .padding(16.0)
        .gap(10.0)
        .radius(10.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_focus)
        .on_key(on_key)
        .child(
            text(tr!("Step {} of {}", at + 1, STEPS.len()))
                .font(k.ty.small)
                .color(k.c.text_faint),
        )
        .child(
            text(tr(step.title))
                .key("tour-title")
                .font(k.ty.body_medium)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(
            text(tr(step.body))
                .key("tour-body")
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .wrap(),
        )
        .child(dots)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .children(skip)
                .child(el().grow(1.0))
                .children(back)
                .child(next),
        );
    // An anchor with no room beside it (a whole panel in a small window): the callout sits over
    // the middle of the window instead, the highlight still showing what it means.
    let (room_x, room_y) = (360.0, 240.0);
    let beside = target.filter(|(_, [x, y, w, h])| match step.side {
        rune::Side::Left | rune::Side::Right => x + w + room_x <= window.0 || *x >= room_x,
        rune::Side::Top | rune::Side::Bottom => y + h + room_y <= window.1 || *y >= room_y,
    });
    let card = match beside {
        Some((key, _)) => card
            .anchored(key, step.side, step.align, 12.0)
            .anchored_unscaled(),
        None => card,
    };
    Dialog::new("tour")
        .open(true)
        .modal(true)
        .click_outside(false)
        .label(tr("Intro tour"))
        .scrim(scrim)
        .layer_box(match beside {
            Some(_) => col().padding(0.0),
            None => col().center().padding(16.0),
        })
        .content(card)
        .on_close(|s: &mut App| act(s, Action::TourSkip))
        .build(layer);
}
