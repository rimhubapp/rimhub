//! The inspector's other views: Sort's preview (every move, grouped by why, with Keep and
//! Cancel) and Issues (the load order's errors, then its advisories). Each takes the Details
//! panel's place, so the load order beside it never gets narrower.

use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};

use super::{act, empty, icons, lucide};
use crate::app::{Action, App};
use crate::model::Side;

/// Every move a sort would make, grouped by why, with Keep and Cancel. Nothing in the load order
/// changes until Keep.
pub fn sort_preview(s: &App, k: &Kit) -> El {
    let Some(preview) = &s.sort else {
        return empty::state(
            "sort-idle",
            &lucide::SORT,
            "Press Sort to see what would move, and why",
            None,
            k,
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
                        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                            super::go(s, Action::Select { name: name.clone() }, tx);
                        }),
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

/// Every issue in the load order: errors first (they break a game), then advisories. Picking
/// one selects its mod in the list, and the issue list stays, so the next is one click away.
pub fn issues(s: &App, k: &Kit) -> El {
    let (errors, advisories) = s.issues();
    if errors.is_empty() && advisories.is_empty() {
        return empty::state(
            "issues-none",
            &lucide::CHECK,
            "Nothing in the load order needs a look",
            None,
            k,
        );
    }
    let issue_rows = |list: &[crate::model::Problem], tone: rune::Color| {
        list.iter().fold(col().gap(1.0), |c, p| {
            let uid = p.uid;
            let selected = s.selected == Some(uid);
            let mut r = row()
                .key(format!("problem-{}-{}", p.kind, p.uid))
                .role("button")
                .label(p.text.clone())
                .w_full()
                .px(8.0)
                .py(5.0)
                .gap(8.0)
                .radius(5.0)
                .center_y()
                .hover(k.c.hover)
                .child(el().size(6.0, 6.0).radius(3.0).fill(tone))
                .child(
                    text(p.text.clone())
                        .font(k.ty.small)
                        .color(k.c.text_base)
                        .shrink()
                        .wrap(),
                )
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    super::go(
                        s,
                        Action::Select {
                            name: format!("#{uid}"),
                        },
                        tx,
                    );
                });
            if selected {
                r = r.fill(super::rows::selected_fill(k));
            }
            c.child(r)
        })
    };
    let has_order_error = errors.iter().any(|p| p.kind == "order");
    let game = crate::model::current_game();
    let expanded = s.advisories_expanded;
    col().key("issues").w_full().min_h(0.0).child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(12.0)
            .gap(16.0)
            .scroll(ScrollSpec::default())
            .children((!errors.is_empty()).then(|| {
                col()
                    .key("issues-errors")
                    .w_full()
                    .gap(6.0)
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(
                                text(format!("Errors · {}", errors.len()))
                                    .font(k.ty.small_medium)
                                    .color(k.c.text_muted),
                            )
                            .child(el().grow(1.0))
                            .children(has_order_error.then(|| {
                                Button::new("Sort to fix")
                                    .icon(&lucide::SORT)
                                    .variant(ButtonVariant::Neutral)
                                    .control_size(ControlSize::Small)
                                    .on_press(|s: &mut App| act(s, Action::Sort))
                                    .build(k)
                                    .key("issues-sort-fix")
                            })),
                    )
                    .child(issue_rows(&errors, k.c.danger.fg))
            }))
            .children((!advisories.is_empty()).then(|| {
                col()
                    .key("issues-advisories")
                    .w_full()
                    .gap(6.0)
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(
                                row()
                                    .key("issues-advisories-toggle")
                                    .role("button")
                                    .label(format!(
                                        "{} version advisories",
                                        if expanded { "Collapse" } else { "Expand" }
                                    ))
                                    .expanded(expanded)
                                    .focusable(true)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(6.0)
                                    .py(3.0)
                                    .px(4.0)
                                    .radius(4.0)
                                    .center_y()
                                    .hover(k.c.hover)
                                    .child(
                                        icon(
                                            if expanded {
                                                &icons::CHEVRON_DOWN
                                            } else {
                                                &icons::CHEVRON
                                            },
                                            10.0,
                                        )
                                        .color(k.c.icon_muted),
                                    )
                                    .child(
                                        text(format!(
                                            "Don't list RimWorld {game} · {}",
                                            advisories.len()
                                        ))
                                        .font(k.ty.small_medium)
                                        .color(k.c.text_muted)
                                        .truncate(),
                                    )
                                    .on_press(|s: &mut App| act(s, Action::IssuesAdvisoriesToggle)),
                            )
                            .child(
                                Button::new(format!("Ignore for {game}"))
                                    .icon(&lucide::EYE_OFF)
                                    .variant(ButtonVariant::Neutral)
                                    .control_size(ControlSize::Small)
                                    .on_press(|s: &mut App| {
                                        act(s, Action::IgnoreAdvisories { on: true })
                                    })
                                    .build(k)
                                    .key("issues-ignore"),
                            ),
                    )
                    .children(expanded.then(|| issue_rows(&advisories, k.c.warning.fg)))
            }))
            .scroll_bar(k),
    )
}
