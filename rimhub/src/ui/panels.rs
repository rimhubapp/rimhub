//! Each panel: its chrome (a title bar that drags the panel, maximize, close) and its body.

use std::borrow::Cow;

use rimstack_core::mods::list::{Category, Mod};
use rune::{Color, Cursor, El, GrowthSpec, ScrollSpec, Tx, col, el, icon, oklch, row, text};
use rune_kit::{
    Badge, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar,
};

use super::{act, icons, plural};
use crate::app::{Action, App};
use crate::layout::{Panel, PanelDrag};
use crate::model::{Row, Side};

/// The payload a mod row carries while it is dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModDrag(pub u32);

const ROW: f32 = 28.0;

pub fn panel(s: &App, p: Panel, k: &Kit) -> El {
    let (count, body) = match p {
        Panel::Inactive => (
            Some(count_of(s, Side::Inactive)),
            mod_list(s, Side::Inactive, k),
        ),
        Panel::Active => (
            Some(count_of(s, Side::Active)),
            mod_list(s, Side::Active, k),
        ),
        Panel::Details => (None, details(s, k)),
        Panel::Swipe => (Some(format!("{} left", s.swipe_left())), swipe(s, k)),
        Panel::Overview => (None, overview(s, k)),
        Panel::Sort => (
            s.sort
                .as_ref()
                .map(|p| format!("{} move{}", p.moves.len(), plural(p.moves.len()))),
            sort_preview(s, k),
        ),
        Panel::Downloads => (
            super::downloads::count(s),
            super::downloads::body(s, k),
        ),
    };
    col()
        .key(format!("panel-{}-card", p.key()))
        .role("region")
        .label(p.title())
        .w_full()
        .h_full()
        .min_h(0.0)
        .min_w(0.0)
        .radius(10.0)
        .fill(k.c.bg_base)
        .border(1.0, k.c.border_weak)
        .clip_rounded(10.0)
        .child(title_bar(s, p, count, k))
        .child(body.grow(1.0).min_h(0.0))
}

fn count_of(s: &App, side: Side) -> String {
    let (shown, all) = (s.mods.matched(side), s.mods.list(side).len());
    if shown == all {
        all.to_string()
    } else {
        format!("{shown} of {all}")
    }
}

/// Drag it to move the panel; double-click it to fill the window and again to restore.
fn title_bar(s: &App, p: Panel, count: Option<String>, k: &Kit) -> El {
    let maximized = s.layout.is_maximized(&p);
    if s.locked {
        // A locked layout: the same bar, without the controls that would move it.
        return row()
            .key(format!("panel-{}-grip", p.key()))
            .w_full()
            .h(36.0)
            .px(12.0)
            .gap(8.0)
            .center_y()
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak)
            .child(
                text(p.title())
                    .font(k.ty.ui_medium)
                    .color(k.c.text_strong)
                    .shrink()
                    .truncate(),
            )
            .children(count.map(|c| text(c).font(k.ty.small).color(k.c.text_faint)));
    }
    let max = IconButton::new(if maximized {
        &icons::RESTORE
    } else {
        &icons::MAXIMIZE
    })
    .variant(IconButtonVariant::GhostMuted)
    .control_size(ControlSize::Small)
    .label(if maximized {
        "Restore layout"
    } else {
        "Fill the window"
    })
    .on_press(move |s: &mut App| act(s, Action::Maximize { panel: p }))
    .build(k)
    .key(format!("panel-{}-maximize", p.key()));
    let close = IconButton::new(&icons::CLOSE)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(format!("Close {}", p.title()))
        .on_press(move |s: &mut App| act(s, Action::Close { panel: p }))
        .build(k)
        .key(format!("panel-{}-close", p.key()));
    row()
        .key(format!("panel-{}-grip", p.key()))
        .w_full()
        .h(36.0)
        .pl(10.0)
        .pr(4.0)
        .gap(8.0)
        .center_y()
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .cursor(Cursor::Grab)
        .help(p.blurb())
        .child(icon(&icons::GRIP, 14.0).color(k.c.icon_faint))
        .child(
            text(p.title())
                .font(k.ty.ui_medium)
                .color(k.c.text_strong)
                .shrink()
                .truncate(),
        )
        .children(count.map(|c| text(c).font(k.ty.small).color(k.c.text_faint)))
        .child(el().grow(1.0))
        .child(max)
        .child(close)
        .drag_payload(PanelDrag(p))
        .drag_preview_label(p.title())
        .on_double_press(move |s: &mut App| act(s, Action::Maximize { panel: p }))
}

/// A category's colour: the same hue wherever the category shows.
pub fn hue(c: Category) -> Color {
    let at = Category::ALL.iter().position(|x| *x == c).unwrap_or(0) as f32;
    oklch(0.74, 0.11, 35.0 + at * 39.0)
}

fn mod_list(s: &App, side: Side, k: &Kit) -> El {
    let rows = s.mods.rows(side).len();
    let kit = k.clone();
    let list = col()
        .key(format!("list-{}-rows", side.key()))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.mods.revision(), s.selected))
        .virtual_rows(
            rows,
            ROW,
            move |s: &App, i| Cow::Owned(row_key(s, side, i)),
            move |s: &App, i| list_row(s, side, i, &kit),
        );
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
        .py(4.0)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar(k);
    let empty = (rows == 0).then(|| {
        let says = if s.mods.filter().is_empty() {
            "Nothing here yet"
        } else {
            "No mod matches the filter"
        };
        col()
            .w_full()
            .grow(1.0)
            .center()
            .child(text(says).font(k.ty.ui).color(k.c.text_faint))
    });
    // Dropping a mod from the other list onto this one moves it across.
    col()
        .key(format!("list-{}-drop", side.key()))
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(viewport)
        .children(empty)
        .accepts_payload(move |s: &App, d: &rune::DragPayload| {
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

fn row_key(s: &App, side: Side, i: usize) -> String {
    match s.mods.rows(side).get(i) {
        Some(Row::Header { category, .. }) => format!("{}-h-{}", side.key(), category.key()),
        Some(Row::Mod(uid)) => format!("mod-{uid}"),
        None => format!("{}-gone-{i}", side.key()),
    }
}

fn list_row(s: &App, side: Side, i: usize, k: &Kit) -> El {
    match s.mods.rows(side).get(i).copied() {
        Some(Row::Header {
            category,
            count,
            collapsed,
        }) => heading(side, category, count, collapsed, k),
        Some(Row::Mod(uid)) => match s.mods.get(uid) {
            Some(m) => mod_row(s, side, uid, m, k),
            None => el().h(ROW),
        },
        None => el().h(ROW),
    }
}

fn heading(side: Side, category: Category, count: usize, collapsed: bool, k: &Kit) -> El {
    row()
        .key(format!("{}-h-{}", side.key(), category.key()))
        .role("button")
        .label(format!("{} ({count})", category.label()))
        .expanded(!collapsed)
        .w_full()
        .h(ROW)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .hover(k.c.hover)
        .child(
            icon(
                if collapsed {
                    &icons::CHEVRON
                } else {
                    &icons::CHEVRON_DOWN
                },
                12.0,
            )
            .color(k.c.icon_faint),
        )
        .child(el().size(8.0, 8.0).radius(2.0).fill(hue(category)))
        .child(
            text(category.label().to_uppercase())
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_muted),
        )
        .child(
            text(count.to_string())
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint),
        )
        .on_press(move |s: &mut App| s.mods.toggle_category(side, category))
}

fn mod_row(s: &App, side: Side, uid: u32, m: &Mod, k: &Kit) -> El {
    let selected = s.selected == Some(uid);
    let name = m.name.clone();
    let place = match (side, s.mods.place(uid)) {
        (Side::Active, Some((_, at))) => Some(at + 1),
        _ => None,
    };
    let pending = s
        .sort
        .as_ref()
        .and_then(|p| p.moves.iter().find(|mv| mv.uid == uid))
        .map(|mv| mv.to);
    let mut r = row()
        .key(format!("mod-{uid}"))
        .role("option")
        .label(m.name.clone())
        .a11y_selected(selected)
        .w_full()
        .h(ROW)
        .pl(if place.is_some() { 6.0 } else { 28.0 })
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .hover(k.c.hover)
        .children(place.map(|n| {
            row().w(32.0).justify_end().child(
                text(n.to_string())
                    .font(k.ty.text_xsmall)
                    .color(k.c.text_faint),
            )
        }))
        .child(
            el().size(3.0, 14.0)
                .radius(1.5)
                .fill(hue(m.category).alpha(0.8)),
        )
        .child(
            text(m.name.clone())
                .font(k.ty.ui)
                .color(k.c.text_base)
                .shrink()
                .truncate(),
        )
        .child(el().grow(1.0))
        .children(pending.map(|to| {
            text(format!("→ {to}"))
                .key(format!("mod-{uid}-moves"))
                .font(k.ty.small_medium)
                .color(k.c.text_accent)
        }))
        // The name keeps its room; the author gives way first.
        .child(
            text(m.author.clone())
                .font(k.ty.small)
                .color(k.c.text_faint)
                .max_w(96.0)
                .shrink()
                .truncate(),
        )
        .on_press(move |s: &mut App| s.selected = Some(uid))
        .on_double_press(move |s: &mut App| act(s, Action::Toggle { name: name.clone() }))
        .drag_payload(ModDrag(uid))
        .drag_preview_label(m.name.clone());
    if selected {
        r = r.fill(k.c.bg_accent.alpha(0.28));
    }
    if side == Side::Active {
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
    }
    r
}

fn field(label: &str, value: String, k: &Kit) -> El {
    row()
        .w_full()
        .gap(12.0)
        .child(
            text(label.to_owned())
                .font(k.ty.small)
                .color(k.c.text_faint)
                .w(96.0),
        )
        .child(
            text(value)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .shrink()
                .wrap(),
        )
}

fn details(s: &App, k: &Kit) -> El {
    let Some((uid, m)) = s.selected.and_then(|u| s.mods.get(u).map(|m| (u, m))) else {
        return col()
            .key("details-empty")
            .w_full()
            .center()
            .padding(24.0)
            .child(
                text("Select a mod to see it here")
                    .font(k.ty.ui)
                    .color(k.c.text_faint),
            );
    };
    let side = s.mods.place(uid).map(|(side, _)| side);
    let name = m.name.clone();
    let mut actions = row().key("details-actions").gap(8.0).wrap();
    actions = actions.child(
        Button::new(if side == Some(Side::Active) {
            "Remove from load order"
        } else {
            "Add to load order"
        })
        .variant(if side == Some(Side::Active) {
            ButtonVariant::Neutral
        } else {
            ButtonVariant::Submit
        })
        .control_size(ControlSize::Small)
        .on_press({
            let name = name.clone();
            move |s: &mut App| act(s, Action::Toggle { name: name.clone() })
        })
        .build(k)
        .key("details-toggle"),
    );
    if side == Some(Side::Active) {
        for (glyph, by, label) in [
            (&icons::ARROW_UP, -1, "Load earlier"),
            (&icons::ARROW_DOWN, 1, "Load later"),
        ] {
            let name = name.clone();
            actions = actions.child(
                IconButton::new(glyph)
                    .variant(IconButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .label(label)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::Nudge {
                                name: name.clone(),
                                by,
                            },
                        )
                    })
                    .build(k)
                    .key(format!("details-{}", if by < 0 { "up" } else { "down" })),
            );
        }
    }
    let mut sources = Vec::new();
    for (on, label) in [
        (m.workshop, "Workshop"),
        (m.local, "Local"),
        (m.git, "Git"),
        (m.code, "Has code"),
    ] {
        if on {
            sources.push(Badge::new(label).build(k));
        }
    }
    let place = match s.mods.place(uid) {
        Some((Side::Active, at)) => {
            format!("Loads {} of {}", at + 1, s.mods.list(Side::Active).len())
        }
        _ => "Not in the load order".into(),
    };
    col()
        .key("details")
        .w_full()
        .padding(16.0)
        .gap(14.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .gap(4.0)
                .child(
                    text(m.name.clone())
                        .key("details-name")
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong)
                        .wrap(),
                )
                .child(
                    text(format!("by {}", m.author))
                        .font(k.ty.ui)
                        .color(k.c.text_muted),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(el().size(10.0, 10.0).radius(3.0).fill(hue(m.category)))
                .child(
                    text(m.category.label())
                        .font(k.ty.small_medium)
                        .color(k.c.text_base),
                )
                .children(sources),
        )
        .child(actions)
        .child(el().w_full().h(1.0).fill(k.c.border_weak))
        .child(field("Place", place, k))
        .child(field("Version", or_dash(&m.version), k))
        .child(field("Game", or_dash(&m.latest_game), k))
        .child(field("Package ID", or_dash(&m.id), k))
        .children((!m.tags.is_empty()).then(|| field("Tags", m.tags.join(", "), k)))
}

fn or_dash(s: &str) -> String {
    if s.is_empty() {
        "—".into()
    } else {
        s.to_owned()
    }
}

fn swipe(s: &App, k: &Kit) -> El {
    let Some(uid) = s.swipe_next() else {
        return col()
            .key("swipe-done")
            .w_full()
            .center()
            .gap(12.0)
            .padding(24.0)
            .child(
                text("You've seen every shown inactive mod")
                    .font(k.ty.ui_medium)
                    .color(k.c.text_base),
            )
            .child(
                Button::new("Start over")
                    .variant(ButtonVariant::Neutral)
                    .on_press(|s: &mut App| act(s, Action::SwipeRestart))
                    .build(k)
                    .key("swipe-restart"),
            );
    };
    let m = s.mods.get(uid).expect("queued mods exist");
    let card = col()
        .key(format!("swipe-card-{uid}"))
        .w_full()
        .max_w(460.0)
        .padding(20.0)
        .gap(10.0)
        .radius(12.0)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_base)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(el().size(10.0, 10.0).radius(3.0).fill(hue(m.category)))
                .child(
                    text(m.category.label())
                        .font(k.ty.small_medium)
                        .color(k.c.text_muted),
                ),
        )
        .child(
            text(m.name.clone())
                .font(k.ty.body_medium)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(
            text(format!("by {}", m.author))
                .font(k.ty.ui)
                .color(k.c.text_muted),
        )
        .child(field("Version", or_dash(&m.version), k))
        .child(field("Game", or_dash(&m.latest_game), k));
    let buttons = row()
        .gap(10.0)
        .child(
            Button::new("Skip  ←")
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut App| act(s, Action::SwipeSkip))
                .build(k)
                .key("swipe-skip"),
        )
        .child(
            Button::new("Add  →")
                .variant(ButtonVariant::Submit)
                .on_press(|s: &mut App| act(s, Action::SwipeAdd))
                .build(k)
                .key("swipe-add"),
        );
    col()
        .key("swipe")
        .w_full()
        .items_center()
        .padding(16.0)
        .gap(14.0)
        .scroll(ScrollSpec::default())
        .child(card)
        .child(buttons)
}

fn overview(s: &App, k: &Kit) -> El {
    let counts = s.mods.category_counts(Side::Active);
    let most = counts.iter().map(|(_, n)| *n).max().unwrap_or(1).max(1) as f32;
    let bars = counts
        .into_iter()
        .fold(col().key("overview-bars").gap(6.0), |c, (category, n)| {
            c.child(
                row()
                    .key(format!("overview-{}", category.key()))
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(
                        text(category.label())
                            .font(k.ty.small)
                            .color(k.c.text_muted)
                            .w(130.0)
                            .truncate(),
                    )
                    .child(
                        el().grow(1.0).h(8.0).radius(4.0).fill(k.c.layer_02).child(
                            el().w_frac(n as f32 / most)
                                .h_full()
                                .radius(4.0)
                                .fill(hue(category)),
                        ),
                    )
                    .child(
                        text(n.to_string())
                            .font(k.ty.small)
                            .color(k.c.text_base)
                            .w(32.0),
                    ),
            )
        });
    let problems = s.mods.problems();
    let listed = problems
        .iter()
        .take(40)
        .fold(col().key("overview-problems").gap(2.0), |c, p| {
            let name = s
                .mods
                .get(p.uid)
                .map(|m| m.name.clone())
                .unwrap_or_default();
            let tone = match p.kind {
                "order" => k.c.danger.fg,
                _ => k.c.warning.fg,
            };
            c.child(
                row()
                    .key(format!("problem-{}-{}", p.kind, p.uid))
                    .role("button")
                    .label(p.text.clone())
                    .w_full()
                    .px(6.0)
                    .py(4.0)
                    .gap(8.0)
                    .radius(6.0)
                    .center_y()
                    .hover(k.c.hover)
                    .child(el().size(6.0, 6.0).radius(3.0).fill(tone))
                    .child(
                        text(p.text.clone())
                            .font(k.ty.small)
                            .color(k.c.text_base)
                            .shrink()
                            .truncate(),
                    )
                    .on_press(move |s: &mut App| act(s, Action::Select { name: name.clone() })),
            )
        });
    let heading = |t: String| text(t).font(k.ty.small_medium).color(k.c.text_muted);
    col()
        .key("overview")
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(heading("Load order by category".into()))
        .child(bars)
        .child(el().w_full().h(1.0).fill(k.c.border_weak))
        .child(heading(match problems.len() {
            0 => "Nothing needs a look".into(),
            n => format!("{n} thing{} to look at", plural(n)),
        }))
        .child(listed)
}

/// Every move a sort would make, grouped by why, with Keep and Cancel. Nothing in the load order
/// changes until Keep.
fn sort_preview(s: &App, k: &Kit) -> El {
    let Some(preview) = &s.sort else {
        return col()
            .key("sort-idle")
            .w_full()
            .center()
            .gap(12.0)
            .padding(24.0)
            .child(
                text("Press Sort to see what would move, and why")
                    .font(k.ty.ui)
                    .color(k.c.text_faint),
            );
    };
    // The summary above, the buttons below it: both stay whole in a narrow panel.
    let buttons = row()
        .key("sort-buttons")
        .gap(8.0)
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::SortCancel))
                .build(k)
                .key("sort-cancel"),
        )
        .child(
            Button::new("Keep sort")
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::SortApply))
                .build(k)
                .key("sort-apply"),
        );
    let actions = col()
        .key("sort-actions")
        .w_full()
        .gap(8.0)
        .child(
            text(format!(
                "{} of {} mods would move. Nothing changes until you keep it.",
                preview.moves.len(),
                s.mods.list(Side::Active).len()
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap(),
        )
        .child(buttons);
    let groups = preview.grouped().into_iter().fold(
        col().key("sort-groups").gap(14.0),
        |c, (group, moves)| {
            let rows = moves.into_iter().fold(col().gap(2.0), |c, mv| {
                let name = mv.name.clone();
                c.child(
                    row()
                        .key(format!("sort-move-{}", mv.uid))
                        .role("button")
                        .label(format!(
                            "{} moves from {} to {} {}",
                            mv.name, mv.from, mv.to, mv.why
                        ))
                        .w_full()
                        .px(6.0)
                        .py(5.0)
                        .gap(10.0)
                        .radius(6.0)
                        .hover(k.c.hover)
                        .child(
                            text(format!("{} → {}", mv.from, mv.to))
                                .font(k.ty.text_xsmall_medium)
                                .color(k.c.text_accent)
                                .w(64.0),
                        )
                        .child(
                            col()
                                .gap(1.0)
                                .shrink()
                                .child(
                                    text(mv.name.clone())
                                        .font(k.ty.ui)
                                        .color(k.c.text_base)
                                        .truncate(),
                                )
                                .child(
                                    text(mv.why.clone())
                                        .font(k.ty.small)
                                        .color(k.c.text_faint)
                                        .wrap(),
                                ),
                        )
                        .on_press(move |s: &mut App| act(s, Action::Select { name: name.clone() })),
                )
            });
            c.child(
                col()
                    .gap(6.0)
                    .child(
                        text(group.to_uppercase())
                            .font(k.ty.text_xsmall_medium)
                            .color(k.c.text_muted),
                    )
                    .child(rows),
            )
        },
    );
    col()
        .key("sort-preview")
        .w_full()
        .min_h(0.0)
        .child(
            el().w_full()
                .padding(12.0)
                .border(1.0, k.c.border_weak)
                .child(actions),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(14.0)
                .scroll(ScrollSpec::default())
                .child(groups)
                .scroll_bar(k),
        )
}
