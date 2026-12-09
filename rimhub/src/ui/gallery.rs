//! The picture viewer's window: the picture as large as the window allows, arrows either side,
//! "n of m" and a close button above, and every picture as a thumbnail below to jump to.
//! Left and Right (or the wheel, or a swipe across the picture) step; Home and End go to the
//! first and last; Escape or a click outside closes. The logic is in `crate::gallery`.

use crate::language::tr;
use crate::tr;
use rune::{Drag, El, Key, KeyEvent, Phase, SurfaceFit, Tx, WheelEvent, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};

use super::{act, icons, lucide, surfaces};
use crate::app::{Action, App};
use crate::gallery::{Extra, Got, Item, LARGE, Open, WHEEL_STEP};
use crate::workshop::Picture;

/// A thumbnail below the picture, in points.
const THUMB_W: f32 = 96.0;
const THUMB_H: f32 = 54.0;
/// How far a swipe across the picture goes before it steps.
const SWIPE: f32 = 60.0;

/// Keys while the viewer is open, from its own panel or the window's `on_key`.
pub fn on_key(s: &mut App, ev: &KeyEvent, _: &mut Tx) -> bool {
    if !s.gallery.is_open() || ev.mods.ctrl || ev.mods.alt || ev.mods.cmd {
        return false;
    }
    let last = s
        .gallery
        .open
        .as_ref()
        .map_or(0, |o| o.items.len().saturating_sub(1));
    match ev.key {
        Key::Left => act(s, Action::GalleryStep { by: -1 }),
        Key::Right => act(s, Action::GalleryStep { by: 1 }),
        Key::Home => act(s, Action::GalleryGo { index: 0 }),
        Key::End => act(s, Action::GalleryGo { index: last }),
        Key::Escape => act(s, Action::GalleryClose),
        _ => return false,
    }
    true
}

fn on_wheel(s: &mut App, e: WheelEvent, tx: &mut Tx) -> bool {
    // A flick's coasting would fly through every picture: only the fingers' own travel counts.
    if e.momentum {
        return true;
    }
    let along = if e.dx.abs() > e.dy.abs() { e.dx } else { e.dy };
    let g = &mut s.gallery;
    g.wheel = if e.precise { g.wheel + along } else { along };
    if g.wheel.abs() >= WHEEL_STEP || (!e.precise && along != 0.0) {
        // Content moving down or right (wheel up, fingers right) shows the one before.
        let by = if g.wheel > 0.0 { -1 } else { 1 };
        g.wheel = 0.0;
        act(s, Action::GalleryStep { by });
    } else {
        tx.live_only();
    }
    true
}

fn on_drag(s: &mut App, d: &mut Drag, _: &mut Tx) {
    if d.phase != Phase::Up || d.cancelled() {
        return;
    }
    if d.dx.abs() >= SWIPE && d.dx.abs() > d.dy.abs() {
        let by = if d.dx < 0.0 { 1 } else { -1 };
        act(s, Action::GalleryStep { by });
    }
}

pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some(o) = &s.gallery.open else {
        return;
    };
    let panel = col()
        .key("gallery")
        .role("dialog")
        .label(tr!("{}'s pictures", o.title))
        .w_full()
        .h_full()
        .min_h(0.0)
        .radius(10.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .child(top(o, k))
        .child(stage(s, o, k))
        .children((o.items.len() > 1).then(|| thumbs(s, o, k)))
        .on_key(on_key)
        .modal(true, |s: &mut App| act(s, Action::GalleryClose));
    let panel = k.elevate(panel, &k.elevation.overlay);
    layer.push(
        el().key("gallery-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(k.c.scrim)
            .a11y_hidden(),
    );
    layer.push(
        col()
            .key("gallery-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(24.0)
            .child(panel),
    );
}

fn top(o: &Open, k: &Kit) -> El {
    let label = o.items.get(o.at).map(|i| i.label.clone());
    let count = match o.items.len() {
        0 => String::new(),
        n => tr!("{} of {}", o.at + 1, n),
    };
    let workshop = match &o.extra {
        Extra::Offered | Extra::Failed(_) => Some(
            Button::new(tr("Workshop pictures"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .icon(&lucide::DOWNLOAD)
                .on_press(|s: &mut App| act(s, Action::GalleryWorkshop))
                .build(k)
                .key("gallery-workshop")
                .help(tr("Ask the Steam Workshop for this mod's preview, screenshots and description pictures")),
        ),
        Extra::Asking => Some(
            Button::new(tr("Asking the Workshop…"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(true)
                .build(k)
                .key("gallery-workshop"),
        ),
        Extra::None | Extra::Added(_) => None,
    };
    row()
        .key("gallery-top")
        .w_full()
        .h(48.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(o.title.clone())
                        .key("gallery-title")
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong)
                        .shrink()
                        .truncate(),
                )
                .children(label.map(|l| {
                    text(l)
                        .key("gallery-label")
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .shrink()
                        .truncate()
                })),
        )
        .children(workshop)
        .child(
            text(count)
                .key("gallery-count")
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        )
        .child(
            IconButton::new(&icons::CLOSE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("Close the pictures"))
                .help(tr("Close (Esc)"))
                .on_press(|s: &mut App| act(s, Action::GalleryClose))
                .build(k)
                .key("gallery-close"),
        )
}

fn arrow(key: &str, glyph: &'static rune::Icon, label: &str, by: i32, on: bool, k: &Kit) -> El {
    IconButton::new(glyph)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Regular)
        .label(label.to_owned())
        .help(tr!(
            "{} ({})",
            label,
            if by < 0 {
                tr("Left arrow")
            } else {
                tr("Right arrow")
            }
        ))
        .disabled(!on)
        .on_press(move |s: &mut App| act(s, Action::GalleryStep { by }))
        .build(k)
        .key(key.to_owned())
}

fn stage(s: &App, o: &Open, k: &Kit) -> El {
    let many = o.items.len() > 1;
    let shown = match o.items.get(o.at) {
        Some(item) => picture(s, o, item, k),
        None => note(
            "gallery-loading",
            &lucide::IMAGE,
            match o.listing {
                true => tr("Looking for its pictures…"),
                false => tr("It has no pictures"),
            },
            k,
        ),
    };
    row()
        .key("gallery-stage-row")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(14.0)
        .gap(12.0)
        .center_y()
        .child(arrow(
            "gallery-prev",
            &icons::CHEVRON_LEFT,
            tr("The picture before"),
            -1,
            many,
            k,
        ))
        .child(
            el().key("gallery-stage")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .radius(8.0)
                .fill(surfaces().well)
                .clip_rounded(8.0)
                .child(shown)
                .on_wheel(on_wheel)
                .on_drag(on_drag),
        )
        .child(arrow(
            "gallery-next",
            &icons::CHEVRON,
            tr("The picture after"),
            1,
            many,
            k,
        ))
}

/// The picture showing, or why it isn't yet.
fn picture(s: &App, o: &Open, item: &Item, k: &Kit) -> El {
    let pixels = match &item.got {
        Got::Ready(Picture::Painted(px)) => Some(px.clone()),
        Got::Ready(Picture::File(path)) => match s.gallery.images.get(path, LARGE) {
            Some(px) => Some(px),
            None => {
                return failed(o, tr("The picture couldn't be read: it may be damaged"), k);
            }
        },
        Got::Failed(why) => return failed(o, why, k),
        Got::Waiting | Got::Loading => None,
    };
    match pixels {
        Some(px) => el()
            .key("gallery-picture")
            .role("img")
            .label(format!("{}: {}", o.title, item.label))
            .w_full()
            .h_full()
            .pixels_fit(&px, SurfaceFit::Fit),
        None => note(
            "gallery-loading",
            &lucide::DOWNLOAD,
            tr("Loading the picture…"),
            k,
        ),
    }
}

fn note(key: &str, glyph: &'static rune::Icon, said: &str, k: &Kit) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .h_full()
        .gap(10.0)
        .center()
        .child(icon(glyph, 28.0).color(k.c.icon_faint))
        .child(
            text(said.to_owned())
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .wrap(),
        )
}

fn failed(o: &Open, why: &str, k: &Kit) -> El {
    let at = o.at;
    note("gallery-failed", &lucide::CIRCLE_ALERT, why, k).child(
        Button::new(tr("Try again"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::GalleryGo { index: at }))
            .build(k)
            .key("gallery-retry"),
    )
}

fn thumbs(s: &App, o: &Open, k: &Kit) -> El {
    let strip = o
        .items
        .iter()
        .enumerate()
        .fold(row().gap(8.0).px(14.0).py(10.0), |r, (n, item)| {
            r.child(thumb(s, n, item, n == o.at, k))
        });
    el().key("gallery-thumbs")
        .role("list")
        .label(tr("Pictures"))
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_weak)
        .scroll_x()
        .child(strip)
}

fn thumb(s: &App, n: usize, item: &Item, on: bool, k: &Kit) -> El {
    let pixels = match &item.got {
        Got::Ready(Picture::Painted(px)) => Some(px.clone()),
        Got::Ready(Picture::File(path)) => s.images.get(
            path,
            crate::images::Want::Fill((THUMB_W * 2.0) as u32, (THUMB_H * 2.0) as u32),
        ),
        _ => None,
    };
    let face = match pixels {
        Some(px) => el()
            .w_full()
            .h_full()
            .radius(4.0)
            .clip_rounded(4.0)
            .pixels_fit(&px, SurfaceFit::Fill),
        // Not fetched yet (nothing is, before it's stepped to): its number, and why if it failed.
        None => el().w_full().h_full().center().child(match &item.got {
            Got::Failed(_) => icon(&lucide::CIRCLE_ALERT, 16.0).color(k.c.danger.fg),
            _ => text(format!("{}", n + 1))
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        }),
    };
    el().key(format!("gallery-thumb-{n}"))
        .role("button")
        .label(tr!("Picture {}: {}", n + 1, item.label))
        .a11y_selected(on)
        .focusable(true)
        .size(THUMB_W, THUMB_H)
        .radius(6.0)
        .padding(2.0)
        .fill(surfaces().ctl)
        .border(
            2.0,
            if on {
                k.c.border_focus
            } else {
                k.c.border_weak.alpha(0.0)
            },
        )
        .hover(k.c.hover)
        .child(face)
        .on_press(move |s: &mut App| act(s, Action::GalleryGo { index: n }))
}
