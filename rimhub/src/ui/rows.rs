//! The two mod lists, as RimStack draws them: Inactive one line a mod (a category glyph, the
//! name, the game version when it's old), the load order a table (position, a small preview or
//! the category glyph, name, author, version) under a column header, with a banner for version
//! advisories. Both scroll as virtual rows, headings slimmer than the mods under them.

use std::borrow::Cow;

use rimstack_core::mods::list::{Category, Mod};
use rune::{Color, El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};

use super::panels::hue;
use super::{act, empty, icons, lucide, plural, surfaces};
use crate::app::{Action, App};
use crate::model::{self, Row, Side};

/// An inactive mod's row: one line, about RimStack's pitch.
pub const INACTIVE_ROW: f32 = 25.0;
/// A load-order row: room for a 52×30 RimStack-style preview tile beside the name.
pub const ACTIVE_ROW: f32 = 38.0;
/// A category heading: slim, bold, with a continuous 3px category rail on its left.
pub const HEADING: f32 = 25.0;
/// The load order's column header and the inset advisory banner.
pub const COLUMNS: f32 = 24.0;
/// The load order's preview: 52×30 landscape thumbnail, like RimStack's 64×40 scaled for dense rows.
const THUMB: (f32, f32) = (52.0, 30.0);
const PLACE_W: f32 = 26.0;
const CAT_ICON_W: f32 = 13.0;
const VERSION_W: f32 = 60.0;
/// The author column's share of a row's width.
const AUTHOR_FRAC: f32 = 0.24;

/// The payload a mod row carries while it is dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModDrag(pub u32);

pub fn row_height(side: Side, r: Option<&Row>) -> f32 {
    match (r, side) {
        (Some(Row::Header { .. }), _) => HEADING,
        (_, Side::Active) => ACTIVE_ROW,
        (_, Side::Inactive) => INACTIVE_ROW,
    }
}

/// The selected row's fill: RimStack's `chosen` surface, preserving >= 4.5:1 contrast.
pub fn selected_fill(_k: &Kit) -> Color {
    surfaces().chosen
}

/// A mod's secondary text (author, version): crisp on selected rows, muted at rest, never faint.
pub fn secondary(k: &Kit, selected: bool) -> Color {
    if selected {
        k.c.text_base
    } else {
        k.c.text_muted
    }
}

pub fn list(s: &App, side: Side, k: &Kit) -> El {
    let n = s.mods.rows(side).len();
    let kit = k.clone();
    // Worked out once a build, not once a row.
    let errors: std::rc::Rc<std::collections::HashSet<u32>> = std::rc::Rc::new(
        s.mods
            .problems()
            .into_iter()
            .filter(|p| !p.is_advisory())
            .map(|p| p.uid)
            .collect(),
    );
    let rows = col()
        .key(format!("list-{}-rows", side.key()))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((
            s.mods.revision(),
            s.selected,
            s.sort.is_some(),
            s.settings.prefs.ignored_version.is_some(),
        ))
        .virtual_rows(
            n,
            row_height(side, None),
            move |s: &App, i| Cow::Owned(row_key(s, side, i)),
            move |s: &App, i| list_row(s, side, i, &errors, &kit),
        )
        .virtual_row_heights(move |s: &App, i| row_height(side, s.mods.rows(side).get(i)))
        .virtual_row_heights_version(s.mods.revision());
    let viewport = col()
        .key(format!("list-{}", side.key()))
        .role("listbox")
        .label(match side {
            Side::Active => "Load order",
            Side::Inactive => "Inactive mods",
        })
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(rows)
        .scroll_bar(k);
    let empty = (n == 0).then(|| match s.mods.filter().is_empty() {
        true => empty::state(
            &format!("list-{}-empty", side.key()),
            &lucide::PACKAGE,
            "Nothing here yet",
            None,
            k,
        ),
        false => empty::state(
            &format!("list-{}-empty", side.key()),
            &lucide::SEARCH,
            "No mod matches the filter",
            Some("Clear the filter to see every mod."),
            k,
        ),
    });
    let body = col()
        .key(format!("list-{}-drop", side.key()))
        .w_full()
        .h_full()
        .min_h(0.0)
        .children((side == Side::Active).then(|| banner(s, k)).flatten())
        .children((side == Side::Active).then(|| columns(k)))
        .child(viewport)
        .children(empty);
    // Dropping a mod from the other list onto this one moves it across.
    body.accepts_payload(move |s: &App, d: &rune::DragPayload| {
        d.downcast_ref::<ModDrag>()
            .is_some_and(|m| s.mods.place(m.0).is_some_and(|(at, _)| at != side))
    })
    .on_payload_drop_as(move |s: &mut App, d: &ModDrag, _, _: &mut Tx| {
        if let Some(name) = s.mods.get(d.0).map(|m| m.name.clone()) {
            act(
                s,
                if side == Side::Active {
                    Action::Activate { name }
                } else {
                    Action::Deactivate { name }
                },
            );
        }
    })
}

/// "N mods don't list RimWorld 1.x": an inset RimStack notice card with a 2px amber stripe,
/// the count, Show and Ignore buttons.
fn banner(s: &App, k: &Kit) -> Option<El> {
    let (_, advisories) = s.issues();
    if advisories.is_empty() {
        return None;
    }
    let n = advisories.len();
    let game = model::current_game();
    let tone = k.c.warning.fg;
    Some(
        el().w_full()
            .px(10.0)
            .py(5.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
            .child(
                row()
                    .key("active-advisories")
                    .role("status")
                    .w_full()
                    .h(32.0)
                    .pl(10.0)
                    .pr(6.0)
                    .gap(8.0)
                    .center_y()
                    .radius(4.0)
                    .fill(tone.alpha(0.08))
                    .border_sides([0.0, 0.0, 0.0, 2.0], tone)
                    .child(icon(&lucide::ALERT, 14.0).color(tone))
                    .child(
                        text(format!(
                            "{n} mod{} {} list RimWorld {game}",
                            plural(n),
                            if n == 1 { "doesn't" } else { "don't" }
                        ))
                        .font(k.ty.small_medium)
                        .color(k.c.text_base)
                        .shrink()
                        .truncate(),
                    )
                    .child(el().grow(1.0))
                    .child(
                        Button::new("Show")
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut App| {
                                act(
                                    s,
                                    Action::Inspect {
                                        view: crate::workbench::Inspector::Issues,
                                    },
                                )
                            })
                            .build(k)
                            .key("advisories-show")
                            .help("List them in the inspector"),
                    )
                    .child(
                        Button::new(format!("Ignore for {game}"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut App| act(s, Action::IgnoreAdvisories { on: true }))
                            .build(k)
                            .key("advisories-ignore")
                            .help("Stop showing these until the next game version"),
                    ),
            ),
    )
}

/// The load order's column header, aligned with `active_row`'s cells.
fn columns(k: &Kit) -> El {
    let label = |t: &str| {
        text(t.to_owned())
            .font(k.ty.text_xsmall)
            .color(k.c.text_muted)
    };
    row()
        .key("active-columns")
        .w_full()
        .h(COLUMNS)
        .pl(13.0)
        .pr(14.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(row().w(PLACE_W).justify_end().child(label("#")))
        .child(el().w(CAT_ICON_W))
        .child(el().w(THUMB.0))
        .child(label("Name").grow(1.0).min_w(0.0))
        .child(label("Author").w_frac(AUTHOR_FRAC))
        .child(label("Version").w(VERSION_W))
}

/// A heading's key: its category, and where a category's mods are split in two (a load order
/// out of order), its row too, so no two rows share a key.
fn row_key(s: &App, side: Side, i: usize) -> String {
    let rows = s.mods.rows(side);
    match rows.get(i) {
        Some(Row::Header { category, .. }) => {
            let again = rows[..i]
                .iter()
                .any(|r| matches!(r, Row::Header { category: c, .. } if c == category));
            match again {
                false => format!("{}-h-{}", side.key(), category.key()),
                true => format!("{}-h-{}-{i}", side.key(), category.key()),
            }
        }
        Some(Row::Mod(uid)) => format!("mod-{uid}"),
        None => format!("{}-gone-{i}", side.key()),
    }
}

fn list_row(s: &App, side: Side, i: usize, errors: &std::collections::HashSet<u32>, k: &Kit) -> El {
    match s.mods.rows(side).get(i).copied() {
        Some(Row::Header {
            category,
            count,
            collapsed,
        }) => heading(s, side, i, category, count, collapsed, k),
        Some(Row::Mod(uid)) => match s.mods.get(uid) {
            Some(m) if side == Side::Active => active_row(s, uid, m, errors.contains(&uid), k),
            Some(m) => inactive_row(s, uid, m, k),
            None => el().h(row_height(side, None)),
        },
        None => el().h(row_height(side, None)),
    }
}

fn heading(
    s: &App,
    side: Side,
    i: usize,
    category: Category,
    count: usize,
    collapsed: bool,
    k: &Kit,
) -> El {
    row()
        .key(row_key(s, side, i))
        .role("button")
        .label(format!("{} ({count})", category.label()))
        .expanded(!collapsed)
        .w_full()
        .h(HEADING)
        .pl(2.0)
        .center_y()
        .child(el().w(3.0).h_full().radius(1.5).fill(hue(category)))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .ml(4.0)
                .mr(4.0)
                .pl(if side == Side::Active { 5.0 } else { 4.0 })
                .gap(6.0)
                .radius(4.0)
                .center_y()
                .hover(k.c.hover)
                .child(
                    icon(
                        if collapsed {
                            &icons::CHEVRON
                        } else {
                            &icons::CHEVRON_DOWN
                        },
                        10.0,
                    )
                    .color(k.c.icon_muted),
                )
                .child(icon(icons::category(category), 12.0).color(hue(category)))
                .child(
                    text(category.label())
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong),
                )
                .child(
                    text(count.to_string())
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint),
                ),
        )
        .on_press(move |s: &mut App| s.mods.toggle_category(side, category))
}

fn is_outdated_shown(s: &App, m: &Mod) -> bool {
    model::is_outdated(&m.latest_game)
        && s.settings.prefs.ignored_version.as_deref() != Some(&model::current_game())
}

/// The game version a mod lists, as a small amber pill matching RimStack's outdated chip.
fn version_pill(s: &App, m: &Mod, k: &Kit) -> Option<El> {
    is_outdated_shown(s, m).then(|| {
        el().px(5.0)
            .py(1.0)
            .radius(4.0)
            .fill(k.c.warning.fg.alpha(0.15))
            .border(1.0, k.c.warning.fg.alpha(0.32))
            .child(
                text(m.latest_game.clone())
                    .font(k.ty.text_xsmall_medium)
                    .color(k.c.warning.fg),
            )
            .help(format!("Lists RimWorld {} at most", m.latest_game))
    })
}

/// What every mod row shares: its key, selection, press, double-press, drag, and single left rail.
fn mod_frame(s: &App, uid: u32, m: &Mod, h: f32, rail_color: Color) -> El {
    let selected = s.selected == Some(uid);
    let name = m.name.clone();
    row()
        .key(format!("mod-{uid}"))
        .role("option")
        .label(m.name.clone())
        .a11y_selected(selected)
        .w_full()
        .h(h)
        .pl(2.0)
        .center_y()
        .child(el().w(3.0).h_full().radius(1.5).fill(rail_color))
        .on_press(move |s: &mut App| s.selected = Some(uid))
        .on_double_press(move |s: &mut App| act(s, Action::Toggle { name: name.clone() }))
        .drag_payload(ModDrag(uid))
        .drag_preview_label(m.name.clone())
}

fn inactive_row(s: &App, uid: u32, m: &Mod, k: &Kit) -> El {
    let sf = surfaces();
    let selected = s.selected == Some(uid);
    let mut inner = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .ml(4.0)
        .mr(4.0)
        .pl(12.0)
        .pr(8.0)
        .gap(7.0)
        .radius(4.0)
        .center_y()
        .child(icon(icons::category(m.category), 12.0).color(hue(m.category)))
        .child(
            text(m.name.clone())
                .font(k.ty.ui)
                .color(if selected {
                    k.c.text_strong
                } else {
                    k.c.text_base
                })
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .children(version_pill(s, m, k));
    inner = if selected {
        inner.fill(sf.chosen)
    } else {
        inner.hover(k.c.hover)
    };
    let rail = if selected { sf.focus } else { hue(m.category) };
    mod_frame(s, uid, m, INACTIVE_ROW, rail).child(inner)
}

fn active_row(s: &App, uid: u32, m: &Mod, error: bool, k: &Kit) -> El {
    let sf = surfaces();
    let selected = s.selected == Some(uid);
    let outdated = is_outdated_shown(s, m);
    let place = s.mods.place(uid).map_or(0, |(_, at)| at + 1);
    let pending = s
        .sort
        .as_ref()
        .and_then(|p| p.moves.iter().find(|mv| mv.uid == uid))
        .map(|mv| mv.to);
    let error_chip = error.then(|| {
        row()
            .key(format!("mod-{uid}-error"))
            .px(6.0)
            .py(1.0)
            .gap(4.0)
            .radius(4.0)
            .center_y()
            .fill(k.c.danger.bg)
            .border(1.0, k.c.danger.fg.alpha(0.35))
            .child(icon(&lucide::CIRCLE_ALERT, 11.0).color(k.c.danger.fg))
            .child(
                text("Error")
                    .font(k.ty.text_xsmall_medium)
                    .color(k.c.danger.fg),
            )
            .help("Load-order error: click the error pill above or open Issues")
    });
    let move_chip = pending.map(|to| {
        el().key(format!("mod-{uid}-moves"))
            .px(6.0)
            .py(1.0)
            .radius(4.0)
            .fill(sf.moved.alpha(0.16))
            .border(1.0, sf.moved.alpha(0.35))
            .child(
                text(format!("→ {to}"))
                    .font(k.ty.text_xsmall_medium)
                    .color(sf.moved),
            )
    });
    let name = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .child(
            text(m.name.clone())
                .font(k.ty.ui)
                .color(if selected {
                    k.c.text_strong
                } else {
                    k.c.text_base
                })
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .children(version_pill(s, m, k))
        .children(error_chip)
        .children(move_chip);
    let pixels = s
        .preview_of(uid)
        .and_then(|p| s.images.get(&p, crate::images::THUMB));
    let cat_cell = match &pixels {
        Some(_) => icon(icons::category(m.category), CAT_ICON_W).color(hue(m.category)),
        None => el().w(CAT_ICON_W),
    };
    let mut inner = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .ml(4.0)
        .mr(4.0)
        .pl(4.0)
        .pr(10.0)
        .gap(8.0)
        .radius(4.0)
        .center_y()
        .child(
            row().w(PLACE_W).justify_end().child(
                text(place.to_string())
                    .font(k.ty.text_xsmall)
                    .color(secondary(k, selected)),
            ),
        )
        .child(cat_cell)
        .child(thumbnail(pixels, uid, m, k))
        .child(name)
        .child(
            text(m.author.clone())
                .font(k.ty.small)
                .color(secondary(k, selected))
                .w_frac(AUTHOR_FRAC)
                .truncate(),
        )
        .child(
            text(m.version.clone())
                .font(k.ty.small)
                .color(secondary(k, selected))
                .w(VERSION_W)
                .truncate(),
        );
    inner = if selected {
        inner.fill(sf.chosen)
    } else if error {
        inner.fill(k.c.danger.fg.alpha(0.10))
    } else if pending.is_some() {
        inner.fill(sf.moved.alpha(0.10))
    } else if outdated {
        inner.fill(k.c.warning.fg.alpha(0.06))
    } else {
        inner.hover(k.c.hover)
    };
    let rail = if selected {
        sf.focus
    } else if error {
        k.c.danger.fg
    } else if pending.is_some() {
        sf.moved
    } else if outdated {
        k.c.warning.fg
    } else {
        hue(m.category)
    };
    let mut r = mod_frame(s, uid, m, ACTIVE_ROW, rail).child(inner);
    // Dropping a mod on a load-order row puts it just above that row.
    r = r.on_payload_drop_as(move |s: &mut App, d: &ModDrag, _, _: &mut Tx| {
        let (Some(a), Some(b)) = (s.mods.get(d.0), s.mods.get(uid)) else {
            return;
        };
        let (name, before) = (a.name.clone(), b.name.clone());
        if d.0 != uid {
            act(s, Action::MoveBefore { name, before });
        }
    });
    r
}

/// A mod's preview, cut to fill a 52×30 RimStack tile. Without an image, draws a crisp framed
/// category-tinted tile so the load order reads cleanly with or without Workshop previews.
fn thumbnail(pixels: Option<rune::Pixels>, uid: u32, m: &Mod, k: &Kit) -> El {
    let sf = surfaces();
    let frame = el().key(format!("mod-{uid}-thumb")).size(THUMB.0, THUMB.1);
    match pixels {
        Some(pixels) => frame
            .radius(4.0)
            .clip_rounded(4.0)
            .border(1.0, k.c.border_weak)
            .fill(sf.ctl)
            .pixels_fit(&pixels, rune::SurfaceFit::Fill),
        None => {
            let c = hue(m.category);
            frame
                .radius(4.0)
                .fill(sf.ctl)
                .border(1.0, c.alpha(0.32))
                .child(
                    el().w_full()
                        .h_full()
                        .radius(4.0)
                        .fill(c.alpha(0.15))
                        .center()
                        .child(icon(icons::category(m.category), 15.0).color(c)),
                )
        }
    }
}
