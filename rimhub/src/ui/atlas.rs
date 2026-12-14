//! Atlas: the parts every page but the Mods workbench is built from (`design/Atlas.md`).
//!
//! Colours come from [`t`] and the kit from `ui::kit()`, which answers with the Atlas set on
//! these pages. Text sizes follow the player's text size, targets are 36 points, and everything
//! that can be pressed shows hover, press and a focus ring.

use std::cell::Cell;

use rune::{
    Color, Cursor, El, Icon, ScrollSpec, Shape, ShapeGradient, TextStyle, canvas_with, col, el,
    icon, row, text,
};
use rune_kit::Kit;

use super::lucide;
use crate::app::App;
use crate::prefs::Nav;
pub use crate::theme::Tokens;

/// The labelled rail, the compact one, and the utility bar.
pub const RAIL: f32 = 196.0;
pub const RAIL_COMPACT: f32 = 64.0;
pub const BAR: f32 = 40.0;
/// Below this window width the rail drops its labels: Mods needs the room for its three panes,
/// and every screen folds at the same width so the shell never jumps between them.
const COMPACT_BELOW: f32 = 1500.0;
/// Below this much room for a page, secondary details go into their own view.
const NARROW_BELOW: f32 = 980.0;

thread_local! {
    static WINDOW: Cell<(f32, f32)> = const { Cell::new((1440.0, 900.0)) };
}

/// The window's size in view points, noted by `ui::view` each run.
pub fn note_window(size: (f32, f32)) {
    WINDOW.set(size);
}

pub fn window() -> (f32, f32) {
    WINDOW.get()
}

/// Whether the window is too narrow for the rail's labels.
pub fn narrow_rail() -> bool {
    window().0 < COMPACT_BELOW
}

pub fn compact_rail(s: &App) -> bool {
    s.settings.prefs.rail_compact || narrow_rail()
}

pub fn rail_width(s: &App) -> f32 {
    match s.settings.prefs.nav {
        Nav::Tabs => 0.0,
        Nav::Rail if compact_rail(s) => RAIL_COMPACT,
        Nav::Rail => RAIL,
    }
}

/// The room a page has across, in points.
pub fn content_width(s: &App) -> f32 {
    (window().0 - rail_width(s)).max(320.0)
}

/// Whether a page should fold its secondary details away behind a reversible view.
pub fn narrow(s: &App) -> bool {
    content_width(s) < NARROW_BELOW
}

/// The space at a page's sides.
pub fn gutter(s: &App) -> f32 {
    if narrow(s) { 20.0 } else { 32.0 }
}

pub fn t() -> Tokens {
    crate::theme::tokens()
}

fn k() -> Kit {
    crate::theme::atlas_kit()
}

// ---- type ----

/// 32/40 semibold: a page's title.
pub fn display_style() -> TextStyle {
    let k = k();
    TextStyle::new(k.text_size(32.0), 650.0)
        .lh(k.text_size(40.0))
        .tracking(-0.6)
}

/// 21/28 semibold: a section's heading.
pub fn heading_style() -> TextStyle {
    let k = k();
    TextStyle::new(k.text_size(21.0), 650.0)
        .lh(k.text_size(28.0))
        .tracking(-0.2)
}

/// A page's title.
pub fn display(key: &str, says: impl Into<String>) -> El {
    text(says.into())
        .key(key.to_owned())
        .role("heading")
        .font(display_style())
        .color(t().ink)
        .min_w(0.0)
        .shrink()
        .truncate()
}

/// A section's heading.
pub fn heading(key: &str, says: impl Into<String>) -> El {
    text(says.into())
        .key(key.to_owned())
        .role("heading")
        .font(heading_style())
        .color(t().ink)
        .min_w(0.0)
        .shrink()
        .truncate()
}

/// A short group label: 12 points, capitals, quiet.
pub fn label(says: impl Into<String>) -> El {
    let k = k();
    text(says.into().to_uppercase())
        .font(
            TextStyle::new(k.text_size(12.0), 650.0)
                .lh(k.text_size(16.0))
                .tracking(1.0),
        )
        .color(t().faint)
        .truncate()
}

/// Reading text, wrapped, at most about 70 characters a line.
pub fn body(says: impl Into<String>) -> El {
    let k = k();
    text(says.into())
        .font(k.ty.body)
        .color(t().ink)
        .max_w(k.text_size(560.0))
        .wrap()
}

/// Supporting text, wrapped.
pub fn meta(says: impl Into<String>) -> El {
    let k = k();
    text(says.into())
        .font(k.ty.text_small)
        .color(t().sub)
        .min_w(0.0)
        .wrap()
}

// ---- structure ----

/// The outer column of a page. Give the key the page's own name (`hub`, `saves`).
pub fn page(key: &str) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(t().canvas)
}

/// The page's title row: the title and a line about it on the left, its actions on the right
/// (one primary at most). Wraps the actions under the title when narrow. Keys: `{key}-header`,
/// `{key}-title`, `{key}-subtitle`.
pub fn header(s: &App, key: &str, title: &str, sub: Option<String>, actions: Vec<El>) -> El {
    let pad = gutter(s);
    row()
        .key(format!("{key}-header"))
        .w_full()
        .flex_wrap()
        .gap(12.0)
        .px(pad)
        .pt(if narrow(s) { 16.0 } else { 24.0 })
        .pb(16.0)
        .items_end()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(220.0)
                .child(display(&format!("{key}-title"), title))
                .children(sub.map(|sub| meta(sub).key(format!("{key}-subtitle")))),
        )
        .children((!actions.is_empty()).then(|| {
            row()
                .key(format!("{key}-actions"))
                .flex_wrap()
                .gap(8.0)
                .center_y()
                .children(actions)
        }))
}

/// The page's scrolling body, under its header: sections 28 points apart.
pub fn scroll(s: &App, key: &str) -> El {
    let pad = gutter(s);
    col()
        .key(key.to_owned())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .px(pad)
        .pb(32.0)
        .gap(28.0)
        .scroll(ScrollSpec::default())
}

/// A titled group: heading row (with `trailing` at its end), then whatever is added.
pub fn section(key: &str, title: &str, trailing: Option<El>) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(heading(&format!("{key}-heading"), title))
                .child(el().grow(1.0))
                .children(trailing),
        )
}

/// A hairline between rows or groups.
pub fn divider() -> El {
    el().w_full().h(1.0).fill(t().line)
}

/// A raised surface, for what is selected, elevated or edited: not for every group.
pub fn card(key: &str) -> El {
    col()
        .key(key.to_owned())
        .min_w(0.0)
        .padding(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(t().raised)
}

// ---- controls ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The one main action of a view: amber.
    Primary,
    Secondary,
    /// A tertiary or in-row action.
    Quiet,
    Danger,
}

/// How tall a control is at the text size in use.
pub fn control_height() -> f32 {
    k().text_size(36.0).max(32.0)
}

fn pressable(e: El) -> El {
    let t = t();
    e.focusable(true)
        .cursor(Cursor::Pointer)
        .press_scale(0.98)
        .focus_ring(2.0, 2.0, t.focus)
}

/// A button. Add `.on_press(..)` (or `.on_press_tx`), or use [`when`] to disable it.
pub fn button(key: &str, says: impl Into<String>, kind: Kind, glyph: Option<&'static Icon>) -> El {
    let k = k();
    let t = t();
    let says = says.into();
    let (fill, hover, press, ink, edge) = match kind {
        Kind::Primary => (t.accent, t.accent_hi, t.accent_press, t.on_accent, t.accent),
        Kind::Secondary => (t.ctl, t.ctl_hi, t.ctl_hi, t.ink, t.line),
        Kind::Quiet => (
            t.ctl.alpha(0.0),
            t.hover,
            t.pressed,
            t.ink,
            t.ctl.alpha(0.0),
        ),
        Kind::Danger => (
            t.error.alpha(0.12),
            t.error.alpha(0.22),
            t.error.alpha(0.3),
            t.error,
            t.error.alpha(0.45),
        ),
    };
    pressable(
        row()
            .key(key.to_owned())
            .role("button")
            .label(says.clone())
            .h(control_height())
            .px(14.0)
            .gap(8.0)
            .center()
            .radius(k.radius.md)
            .fill(fill)
            .border(1.0, edge)
            .hover_fill(hover)
            .press_fill(press),
    )
    .children(glyph.map(|g| icon(g, k.text_size(16.0)).color(ink)))
    .child(text(says).font(k.ty.ui_medium).color(ink).truncate())
}

/// A square button with only a glyph; `says` names it and is its tooltip.
pub fn icon_button(key: &str, glyph: &'static Icon, says: impl Into<String>) -> El {
    let k = k();
    let t = t();
    let says = says.into();
    let side = control_height();
    pressable(
        row()
            .key(key.to_owned())
            .role("button")
            .label(says.clone())
            .size(side, side)
            .center()
            .radius(k.radius.md)
            .hover_fill(t.hover)
            .press_fill(t.pressed),
    )
    .child(icon(glyph, k.text_size(18.0)).color(t.sub))
    .help(says)
}

/// Attaches `press` when `enabled`; otherwise dims the control, takes it out of the tab order
/// and leaves it without a handler. Give the reason in a `.help(..)` or beside it.
pub fn when(e: El, enabled: bool, press: impl Fn(&mut App) + 'static) -> El {
    match enabled {
        true => e.on_press(press),
        false => e.disabled(true).cursor(Cursor::Default).opacity(0.45),
    }
}

/// A toggle that filters: amber-tinted while on.
pub fn chip(key: &str, says: impl Into<String>, on: bool) -> El {
    let k = k();
    let t = t();
    let says = says.into();
    pressable(
        row()
            .key(key.to_owned())
            .role("button")
            .label(says.clone())
            .checked(on)
            .h(k.text_size(32.0))
            .px(12.0)
            .center()
            .radius(999.0)
            .fill(if on { t.accent_soft } else { t.ctl })
            .border(1.0, if on { t.accent.alpha(0.6) } else { t.line })
            .hover_fill(if on { t.accent_soft } else { t.ctl_hi })
            .hover_border(if on { t.accent } else { t.line_strong }),
    )
    .child(
        text(says)
            .font(k.ty.text_small_medium)
            .color(if on { t.accent_ink } else { t.sub })
            .truncate(),
    )
}

/// The strip a page's views are switched with; fill it with [`tab`]s.
pub fn tabs(key: &str, says: impl Into<String>, items: Vec<El>) -> El {
    row()
        .key(key.to_owned())
        .role("tablist")
        .label(says.into())
        .focus_group()
        .directional_focus()
        .flex_wrap()
        .gap(4.0)
        .center_y()
        .children(items)
}

pub fn tab(key: &str, says: impl Into<String>, on: bool) -> El {
    let k = k();
    let t = t();
    let says = says.into();
    pressable(
        col()
            .key(key.to_owned())
            .role("tab")
            .label(says.clone())
            .a11y_selected(on)
            .h(control_height())
            .px(12.0)
            .center()
            .radius(k.radius.md)
            .fill(if on { t.accent_soft } else { t.ctl.alpha(0.0) })
            .hover_fill(if on { t.accent_soft } else { t.hover })
            .press_fill(t.pressed),
    )
    .child(
        text(says)
            .font(if on { k.ty.ui_medium } else { k.ty.ui })
            .color(if on { t.accent_ink } else { t.sub })
            .truncate(),
    )
}

/// A whole row that opens or selects something: at least 56 points, amber-tinted while
/// selected. Add its picture and text, then `.on_press(..)`.
pub fn item(key: &str, says: impl Into<String>, selected: bool) -> El {
    let k = k();
    let t = t();
    pressable(
        row()
            .key(key.to_owned())
            .role("button")
            .label(says.into())
            .a11y_selected(selected)
            .w_full()
            .min_w(0.0)
            .min_h(k.text_size(56.0))
            .px(12.0)
            .py(8.0)
            .gap(12.0)
            .center_y()
            .radius(k.radius.lg)
            .fill(if selected {
                t.accent_soft
            } else {
                t.ctl.alpha(0.0)
            })
            .border(
                1.0,
                if selected {
                    t.accent.alpha(0.55)
                } else {
                    t.ctl.alpha(0.0)
                },
            )
            .hover_fill(if selected { t.accent_soft } else { t.hover })
            .press_fill(t.pressed),
    )
    .press_scale(0.995)
}

/// The two lines most rows carry: a name and what is known about it.
pub fn item_text(name: impl Into<String>, about: impl Into<String>) -> El {
    let k = k();
    let t = t();
    let about = about.into();
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(name.into())
                .font(k.ty.ui_medium)
                .color(t.ink)
                .truncate(),
        )
        .children((!about.is_empty()).then(|| text(about).font(k.ty.small).color(t.sub).truncate()))
}

// ---- states ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ready,
    Warning,
    Error,
    Neutral,
    Accent,
}

impl Tone {
    pub fn color(self) -> Color {
        let t = t();
        match self {
            Tone::Ready => t.ready,
            Tone::Warning => t.warn,
            Tone::Error => t.error,
            Tone::Neutral => t.sub,
            Tone::Accent => t.accent_ink,
        }
    }

    fn glyph(self) -> &'static Icon {
        match self {
            Tone::Ready => &lucide::CHECK,
            Tone::Warning => &lucide::ALERT,
            Tone::Error => &lucide::CIRCLE_ALERT,
            Tone::Neutral | Tone::Accent => &lucide::INFO,
        }
    }
}

/// An icon and words in a status colour; never colour alone.
pub fn status(key: &str, tone: Tone, says: impl Into<String>) -> El {
    let k = k();
    row()
        .key(key.to_owned())
        .gap(6.0)
        .center_y()
        .min_w(0.0)
        .child(icon(tone.glyph(), k.text_size(14.0)).color(tone.color()))
        .child(
            text(says.into())
                .font(k.ty.text_small_medium)
                .color(tone.color())
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
}

/// A small status pill for a row's end.
pub fn pill(key: &str, tone: Tone, says: impl Into<String>) -> El {
    let k = k();
    row()
        .key(key.to_owned())
        .h(k.text_size(24.0))
        .px(8.0)
        .center()
        .radius(999.0)
        .fill(tone.color().alpha(0.13))
        .child(
            text(says.into())
                .font(k.ty.text_xsmall_medium)
                .color(tone.color())
                .truncate(),
        )
}

/// Nothing to show: why, and what to do about it.
pub fn empty(
    key: &str,
    glyph: &'static Icon,
    title: impl Into<String>,
    hint: impl Into<String>,
    action: Option<El>,
) -> El {
    notice(key, glyph, t().sub, title.into(), hint.into(), action)
}

/// Something failed: the cause in words, and the way out.
pub fn failure(
    key: &str,
    title: impl Into<String>,
    detail: impl Into<String>,
    action: Option<El>,
) -> El {
    notice(
        key,
        &lucide::CIRCLE_ALERT,
        t().error,
        title.into(),
        detail.into(),
        action,
    )
    .role("alert")
}

fn notice(
    key: &str,
    glyph: &'static Icon,
    colour: Color,
    title: String,
    hint: String,
    action: Option<El>,
) -> El {
    let k = k();
    col()
        .key(key.to_owned())
        .w_full()
        .items_center()
        .justify_center()
        .gap(8.0)
        .px(24.0)
        .py(40.0)
        .child(
            col()
                .size(48.0, 48.0)
                .radius(24.0)
                .center()
                .fill(t().raised)
                .child(icon(glyph, 22.0).color(colour)),
        )
        .child(
            text(title)
                .font(k.ty.body_medium)
                .color(t().ink)
                .align(rune::Align::Center)
                .wrap(),
        )
        .children((!hint.is_empty()).then(|| {
            text(hint)
                .font(k.ty.text_small)
                .color(t().sub)
                .max_w(k.text_size(440.0))
                .align(rune::Align::Center)
                .wrap()
        }))
        .children(action.map(|a| row().pt(8.0).child(a)))
}

/// Work under way, in words.
pub fn loading(key: &str, says: impl Into<String>) -> El {
    let k = k();
    let says = says.into();
    row()
        .key(key.to_owned())
        .role("status")
        .label(says.clone())
        .w_full()
        .center()
        .gap(10.0)
        .py(24.0)
        .child(rune_kit::Spinner::new().size(18.0).build(&k))
        .child(text(says).font(k.ty.text_small).color(t().sub))
}

// ---- art ----

/// RimHub's own landscape, for where there is no picture of the player's: dusk sky, ridges,
/// pines and a lit cabin, varied by `seed`. `shade` darkens the left for text laid over it.
/// Size it like any element.
pub fn landscape(key: &str, seed: u32, shade: bool) -> El {
    canvas_with(move |[w, h], _| paint_landscape(w, h, seed, shade))
        .key(key.to_owned())
        .a11y_hidden()
}

fn srgb(r: u8, g: u8, b: u8) -> Color {
    super::hex((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
}

fn noise(seed: u32, at: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ at.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    x = x.wrapping_mul(0xC2B2_AE35);
    x ^= x >> 16;
    (x % 1000) as f32 / 1000.0
}

/// Words over artwork, and the shade laid behind them. Fixed in every theme: the art is dark
/// where text sits, whatever the page around it is.
pub fn art_ink() -> Color {
    srgb(0xf5, 0xf1, 0xe8)
}

pub fn art_sub() -> Color {
    srgb(0xe1, 0xde, 0xd4)
}

pub fn art_shade() -> Color {
    srgb(0x14, 0x18, 0x16)
}

fn paint_landscape(w: f32, h: f32, seed: u32, shade: bool) -> Shape {
    let (w, h) = (w.max(1.0), h.max(1.0));
    // Sky top and bottom, sun, then ridges from far to near: dusk, dawn, frost and moss.
    let palettes: [[Color; 6]; 4] = [
        [
            srgb(0x70, 0x56, 0x68),
            srgb(0xf2, 0xac, 0x70),
            srgb(0xff, 0xe1, 0xa2),
            srgb(0x99, 0x64, 0x63),
            srgb(0x54, 0x3f, 0x50),
            srgb(0x22, 0x32, 0x39),
        ],
        [
            srgb(0x35, 0x4a, 0x63),
            srgb(0xc9, 0x9a, 0x8c),
            srgb(0xf5, 0xd6, 0xb0),
            srgb(0x6b, 0x67, 0x80),
            srgb(0x41, 0x44, 0x5e),
            srgb(0x1f, 0x2c, 0x36),
        ],
        [
            srgb(0x3d, 0x5a, 0x66),
            srgb(0xa9, 0xc6, 0xc4),
            srgb(0xf0, 0xf2, 0xe6),
            srgb(0x6f, 0x8c, 0x92),
            srgb(0x44, 0x5f, 0x68),
            srgb(0x22, 0x36, 0x3b),
        ],
        [
            srgb(0x4a, 0x54, 0x3c),
            srgb(0xd6, 0xb8, 0x6a),
            srgb(0xf7, 0xe3, 0x9c),
            srgb(0x7c, 0x7a, 0x4a),
            srgb(0x4b, 0x55, 0x39),
            srgb(0x23, 0x31, 0x28),
        ],
    ];
    let p = palettes[(seed % 4) as usize];
    let full = vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
    let mut shape = Shape::new().fill_gradient(
        full.clone(),
        ShapeGradient::linear([0.0, 0.0], [0.0, h * 0.75], [(0.0, p[0]), (1.0, p[1])]),
    );
    let sun = (w * (0.58 + 0.24 * noise(seed, 1)), h * 0.40);
    let radius = (h * 0.20).min(w * 0.12);
    let disc: Vec<[f32; 2]> = (0..48)
        .map(|i| {
            let a = i as f32 / 48.0 * std::f32::consts::TAU;
            [sun.0 + a.cos() * radius, sun.1 + a.sin() * radius]
        })
        .collect();
    shape = shape.fill(disc, p[2]);
    for (layer, colour) in p[3..6].iter().enumerate() {
        let base = h * (0.52 + 0.13 * layer as f32);
        let rise = h * (0.24 - 0.05 * layer as f32);
        let peaks = 6 + layer as u32;
        let mut ridge = vec![[0.0, h]];
        for i in 0..=peaks {
            let x = w * i as f32 / peaks as f32;
            let y = base - rise * noise(seed, 10 + layer as u32 * 17 + i);
            ridge.push([x, y]);
        }
        ridge.push([w, h]);
        shape = shape.fill(ridge, *colour);
    }
    let pine = srgb(0x12, 0x22, 0x23);
    let pines = ((w / 22.0) as u32).clamp(8, 80);
    for i in 0..pines {
        let x = w * (i as f32 + noise(seed, 100 + i)) / pines as f32;
        let ground = h * (0.90 + 0.05 * (i as f32 * 0.38 + seed as f32).sin());
        let tall = h * (0.07 + 0.12 * noise(seed, 200 + i));
        let half = tall * 0.24;
        shape = shape.fill(
            vec![
                [x, ground - tall],
                [x + half, ground - tall * 0.35],
                [x + half * 0.5, ground - tall * 0.35],
                [x + half * 1.35, ground],
                [x - half * 1.35, ground],
                [x - half * 0.5, ground - tall * 0.35],
                [x - half, ground - tall * 0.35],
            ],
            pine,
        );
    }
    shape = shape.fill(
        vec![[0.0, h * 0.90], [w, h * 0.95], [w, h], [0.0, h]],
        srgb(0x10, 0x1d, 0x21),
    );
    let (cx, cy, u) = (w * (0.66 + 0.16 * noise(seed, 3)), h * 0.90, h * 0.07);
    shape = shape
        .fill(
            vec![
                [cx - u, cy],
                [cx - u, cy - u * 0.8],
                [cx, cy - u * 1.5],
                [cx + u, cy - u * 0.8],
                [cx + u, cy],
            ],
            srgb(0x21, 0x23, 0x28),
        )
        .rect(
            [cx - u * 0.55, cy - u * 0.55, u * 0.32, u * 0.32],
            srgb(0xff, 0xbf, 0x66),
        )
        .rect(
            [cx + u * 0.22, cy - u * 0.55, u * 0.32, u * 0.32],
            srgb(0xff, 0xbf, 0x66),
        );
    if shade {
        let dark = art_shade();
        shape = shape.fill_gradient(
            full,
            ShapeGradient::linear(
                [0.0, 0.0],
                [w, 0.0],
                [
                    (0.0, dark.alpha(0.96)),
                    (0.34, dark.alpha(0.86)),
                    (0.85, dark.alpha(0.0)),
                ],
            ),
        );
    }
    shape
}
