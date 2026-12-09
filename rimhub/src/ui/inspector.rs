//! The inspector's other views: Sort's preview (every move, grouped by why, with Keep and
//! Cancel) and Issues (the load order's errors, then its advisories). Each takes the Details
//! panel's place, so the load order beside it never gets narrower.

use crate::language::tr;
use crate::tr;
use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};

use super::{act, empty, icons, lucide};
use crate::app::{Action, App};
use crate::deps::{DepPrompt, ReqStatus};
use crate::model::Side;
use crate::workbench::DetailsTab;

/// Every move a sort would make, grouped by why, with Keep and Cancel. Nothing in the load order
/// changes until Keep.
pub fn sort_preview(s: &App, k: &Kit) -> El {
    let Some(preview) = &s.sort else {
        return empty::state(
            "sort-idle",
            &lucide::SORT,
            tr("Press Sort to see what would move, and why"),
            None,
            k,
        );
    };
    // The summary above, the buttons below it: both stay whole in a narrow panel.
    let buttons = row()
        .key("sort-buttons")
        .gap(8.0)
        .child(
            Button::new(tr("Cancel"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::SortCancel))
                .build(k)
                .key("sort-cancel"),
        )
        .child(
            Button::new(tr("Keep sort"))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::SortApply))
                .build(k)
                .key("sort-apply"),
        );
    let needed_count = s.deps().all_needed_inactive(&s.mods).len();
    let needed_banner = (needed_count > 0).then(|| {
        row()
            .key("sort-needed-banner")
            .w_full()
            .px(8.0)
            .py(6.0)
            .gap(8.0)
            .radius(5.0)
            .center_y()
            .fill(k.c.info.bg)
            .border_sides([0.0, 0.0, 0.0, 2.0], k.c.info.fg)
            .child(icon(&lucide::INFO, 13.0).color(k.c.info.fg))
            .child(
                text(crate::tr_n!(
                    needed_count,
                    "{} inactive requirement needed by active mods",
                    "{} inactive requirements needed by active mods"
                ))
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .grow(1.0)
                .wrap(),
            )
            .child(
                Button::new(tr!("+ Activate {}", needed_count))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::ActivateAllNeeded))
                    .build(k)
                    .key("sort-activate-needed"),
            )
    });
    let actions = col()
        .key("sort-actions")
        .w_full()
        .gap(8.0)
        .child(
            text(tr!(
                "{} of {} mods would move. Nothing changes until you keep it.",
                preview.moves.len(),
                s.mods.list(Side::Active).len()
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap(),
        )
        .children(needed_banner)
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
                        .label(tr!(
                            "{} moves from {} to {} {}",
                            mv.name,
                            mv.from,
                            mv.to,
                            mv.why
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
    let replacements = super::community::issues_replacements(s, k);
    if errors.is_empty() && advisories.is_empty() && replacements.is_none() {
        return empty::state(
            "issues-none",
            &lucide::CHECK,
            tr("Nothing in the load order needs a look"),
            None,
            k,
        );
    }
    let deps_snap = s.deps().clone();
    let issue_rows = |list: &[crate::model::Problem], tone: rune::Color, interactive: bool| {
        let mut seen_keys = std::collections::HashSet::new();
        list.iter().enumerate().fold(col().gap(2.0), |c, (idx, p)| {
            let uid = p.uid;
            let selected = s.selected == Some(uid);
            let base_key = format!("problem-{}-{}", p.kind, p.uid);
            let key = if seen_keys.insert(base_key.clone()) {
                base_key
            } else {
                format!("problem-{}-{}-{idx}", p.kind, p.uid)
            };
            let fix = interactive
                .then(|| match p.kind {
                    "inactive_req" | "dep_order" if deps_snap.of(uid).has_auto_fix() => Some(
                        Button::new(tr("Fix"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut App| {
                                act(
                                    s,
                                    Action::FixModIssues {
                                        name: format!("#{uid}"),
                                    },
                                )
                            })
                            .build(k)
                            .key(format!("issues-item-{idx}-fix")),
                    ),
                    "missing" => deps_snap
                        .of(uid)
                        .requires
                        .iter()
                        .find(|r| r.status == ReqStatus::NotInstalled)
                        .map(|r| r.package_id.clone())
                        .map(|pkg| {
                            Button::new(tr("Find"))
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Small)
                                .on_press(move |s: &mut App| {
                                    act(
                                        s,
                                        Action::FindDependency {
                                            package_id: pkg.clone(),
                                        },
                                    )
                                })
                                .build(k)
                                .key(format!("issues-item-{idx}-fix"))
                        }),
                    // Two copies of one mod in the load order: pick the one to keep.
                    "duplicate" if !s.copies_of(uid).is_empty() => Some(
                        Button::new(tr("Resolve"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                                super::go(
                                    s,
                                    Action::Select {
                                        name: format!("#{uid}"),
                                    },
                                    tx,
                                );
                                act(
                                    s,
                                    Action::DetailsTab {
                                        tab: DetailsTab::Files,
                                    },
                                );
                            })
                            .build(k)
                            .key(format!("issues-item-{idx}-fix")),
                    ),
                    "incompatible" => Some(
                        Button::new(tr("Resolve"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                                super::go(
                                    s,
                                    Action::Select {
                                        name: format!("#{uid}"),
                                    },
                                    tx,
                                );
                                act(
                                    s,
                                    Action::DetailsTab {
                                        tab: DetailsTab::Order,
                                    },
                                );
                            })
                            .build(k)
                            .key(format!("issues-item-{idx}-fix")),
                    ),
                    // A rule of yours: move this mod below the ones it should follow.
                    "your_order" => Some(
                        Button::new(tr("Move"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut App| {
                                act(
                                    s,
                                    Action::UserRuleFix {
                                        name: format!("#{uid}"),
                                    },
                                )
                            })
                            .build(k)
                            .key(format!("issues-item-{idx}-fix"))
                            .label(tr("Move it below the mod your rule names")),
                    ),
                    _ => None,
                })
                .flatten();
            let row_tone = if matches!(p.kind, "order" | "dep_order" | "your_order") {
                k.c.warning.fg
            } else {
                tone
            };
            let mut r = row()
                .key(key)
                .role("button")
                .label(p.text.clone())
                .w_full()
                .px(8.0)
                .py(5.0)
                .gap(8.0)
                .radius(5.0)
                .center_y()
                .hover(k.c.hover)
                .child(el().size(6.0, 6.0).radius(3.0).fill(row_tone))
                .child(
                    text(p.text.clone())
                        .font(k.ty.small)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .children(fix)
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
    let has_order_error = errors
        .iter()
        .any(|p| matches!(p.kind, "order" | "dep_order" | "your_order"));
    let needed_count = deps_snap.all_needed_inactive(&s.mods).len();
    let show_launch_anyway = matches!(s.dep_prompt, Some(DepPrompt::PlayBlocked { .. }))
        || (s.game.is_some() && !errors.is_empty());
    // The game breaking for no reason listed here is what the mod hunt is for (RimStack offers it
    // from its Problems list too).
    let can_hunt = s.hunt.is_none();
    let bulk_bar = (needed_count > 0 || has_order_error || show_launch_anyway || can_hunt).then(|| {
        row()
            .key("issues-bulk")
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .center_y()
            .children((needed_count > 0).then(|| {
                Button::new(tr!("+ Activate all {} needed", needed_count))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::ActivateAllNeeded))
                    .build(k)
                    .key("issues-fix-all")
            }))
            .children(has_order_error.then(|| {
                Button::new(tr("Sort to fix"))
                    .icon(&lucide::SORT)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::Sort))
                    .build(k)
                    .key("issues-sort-fix")
            }))
            .children(show_launch_anyway.then(|| {
                Button::new(tr("Launch anyway"))
                    .variant(ButtonVariant::Danger)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::PlayForce))
                    .build(k)
                    .key("issues-play-anyway")
            }))
            .children(can_hunt.then(|| {
                Button::new(tr("Find the broken mod"))
                    .icon(&lucide::SEARCH)
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::HuntStart))
                    .build(k)
                    .key("issues-hunt")
                    .help(tr("Deactivates half of the mods; you play and say whether it still breaks. This repeats until one mod is left. Your list is kept and comes back at the end."))
            }))
    });
    let game = s.mods.current_game();
    let expanded = s.advisories_expanded;
    col().key("issues").w_full().min_h(0.0).child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(12.0)
            .gap(14.0)
            .scroll(ScrollSpec::default())
            .children(bulk_bar)
            .children((!errors.is_empty()).then(|| {
                col()
                    .key("issues-errors")
                    .w_full()
                    .gap(6.0)
                    .child(
                        text(tr!("Blockers & order · {}", errors.len()))
                            .font(k.ty.small_medium)
                            .color(k.c.text_muted),
                    )
                    .child(issue_rows(&errors, k.c.danger.fg, true))
            }))
            // Above the advisories, which can run long: a replacement is worth seeing.
            .children(replacements)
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
                                    .label(tr!(
                                        "{} version advisories",
                                        if expanded {
                                            tr("Collapse")
                                        } else {
                                            tr("Expand")
                                        }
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
                                        text(tr!(
                                            "Don't list RimWorld {} · {}",
                                            game,
                                            advisories.len()
                                        ))
                                        .font(k.ty.small_medium)
                                        .color(k.c.text_muted)
                                        .truncate(),
                                    )
                                    .on_press(|s: &mut App| act(s, Action::IssuesAdvisoriesToggle)),
                            )
                            .child(
                                Button::new(tr!("Ignore for {}", game))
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
                    .children(expanded.then(|| issue_rows(&advisories, k.c.warning.fg, false)))
            }))
            .scroll_bar(k),
    )
}
