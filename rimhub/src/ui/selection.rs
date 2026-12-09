//! The selection bar: under the list that holds several selected mods, "N selected" and what can
//! be done to all of them at once, as RimStack's bulk bar offers it. Also the Recycle Bin's
//! question for the selection and its progress, under the Inactive list.

use crate::language::tr;
use crate::{tr, tr_n};
use rune::{El, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Menu};

use super::{act, icons, lucide, menus};
use crate::app::{Action, App};
use crate::copy_removal;
use crate::model::Side;
use crate::selection::{self, chosen, names};

/// The bar under `side`'s list, while it holds several selected mods or the Recycle Bin is busy.
pub fn bar(s: &App, side: Side, k: &Kit) -> Option<El> {
    let busy = side == Side::Inactive && s.copy_removal.busy();
    let all = chosen(s);
    let many = all.len() > 1 && selection::side(s) == Some(side);
    if !many && !busy {
        return None;
    }
    let mut line = row()
        .key(format!("selection-{}", side.key()))
        .role("toolbar")
        .label(tr!("{} selected", all.len()))
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap();
    if many {
        let shown: std::collections::HashSet<u32> = selection::shown(s, side).into_iter().collect();
        let hidden = all.iter().filter(|u| !shown.contains(u)).count();
        line = line
            .child(
                text(tr!("{} selected", all.len()))
                    .key("selection-count")
                    .font(k.ty.ui_medium)
                    .color(k.c.text_strong)
                    .mr(4.0),
            )
            .children((hidden > 0).then(|| {
                text(tr!("Not in view: {}", hidden))
                    .key("selection-hidden")
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .help(tr("Selected mods the filter hides are acted on too"))
            }))
            .child(across(side, &all, k));
        if !s.lists.kept.is_empty() {
            let button = Button::new(tr("Add to list"))
                .icon(&lucide::LIST)
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| menus::toggle(s, menus::SELECTION_LIST))
                .build(k)
                .key("selection-add-list")
                .help(tr("Adds the selected mods to the end of a kept list"));
            line = line.child(menus::trigger(s, menus::SELECTION_LIST, button, k));
        }
        let movable = match side {
            Side::Inactive => copy_removal::movable(s, &all),
            Side::Active => 0,
        };
        if movable > 0 {
            let mods = names(&all);
            line = line.child(
                Button::new(tr("Move to the Recycle Bin…"))
                    .icon(&icons::TRASH)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| act(s, Action::RecycleAsk { mods: mods.clone() }))
                    .build(k)
                    .key("selection-recycle")
                    .help(tr_n!(
                        movable,
                        "Moves {} local mod's folder to the Recycle Bin",
                        "Moves {} local mods' folders to the Recycle Bin"
                    )),
            );
        }
        let workshop: Vec<_> = all
            .iter()
            .copied()
            .filter(|&uid| crate::unsubscribe::available(s, uid))
            .collect();
        if !workshop.is_empty() {
            let mods = names(&workshop);
            line = line.child(
                Button::new(tr("Unsubscribe…"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| act(s, Action::Unsubscribe { mods: mods.clone() }))
                    .build(k)
                    .key("selection-unsubscribe"),
            );
        }
        line = line.child(el().grow(1.0)).child(
            Button::new(tr("Clear selection"))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::SelectClear))
                .build(k)
                .key("selection-clear")
                .help(tr("Back to one mod (Esc)")),
        );
    }
    if busy {
        let (done, total) = s.copy_removal.progress;
        line = line.child(
            row()
                .key("recycle-progress")
                .role("status")
                .gap(6.0)
                .center_y()
                .child(icon(&icons::TRASH, 12.0).color(k.c.text_muted))
                .child(
                    text(tr!(
                        "Moving to the Recycle Bin: {} of {}",
                        (done + 1).min(total),
                        total
                    ))
                    .font(k.ty.small)
                    .color(k.c.text_muted),
                ),
        );
    }
    Some(
        el().w_full()
            .px(10.0)
            .py(6.0)
            .fill(k.c.layer_01)
            .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_weak)
            .child(line),
    )
}

/// Activate or Deactivate, for every selected mod at once.
fn across(side: Side, all: &[u32], k: &Kit) -> El {
    let mods = names(all);
    let (label, glyph, key) = match side {
        Side::Inactive => (tr("Activate"), &lucide::PLUS, "selection-activate"),
        Side::Active => (tr("Deactivate"), &lucide::MINUS, "selection-deactivate"),
    };
    Button::new(label)
        .icon(glyph)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| {
            let mods = mods.clone();
            act(
                s,
                match side {
                    Side::Inactive => Action::ActivateMods { mods },
                    Side::Active => Action::DeactivateMods { mods },
                },
            )
        })
        .build(k)
        .key(key)
}

/// The "Add to list" menu: each kept list to add the selection to.
pub fn list_menu(s: &App, m: Menu) -> Menu {
    let mods = names(&chosen(s));
    let m = m.group_label(tr("Add the selected mods to"));
    s.lists.kept.iter().enumerate().fold(m, |m, (i, kept)| {
        let action = Action::ListAdd {
            name: kept.name.clone(),
            mods: mods.clone(),
        };
        m.item(
            menus::item(kept.name.clone(), &format!("selection-list-{i}"), action)
                .icon(&lucide::LIST),
        )
    })
}

/// The Recycle Bin's question for the selection, in the generic confirm dialog.
pub fn recycle_question(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some(asking) = s.copy_removal.asking() else {
        return;
    };
    let names = asking.names();
    let mut lines = vec![
        tr("Their folders go to the system Recycle Bin. To undo, restore them from there.")
            .to_string(),
    ];
    if !asking.kept.is_empty() {
        lines.push(tr_n!(
            asking.kept.len(),
            "{} other selected mod stays: Workshop mods, the game's own and mods in the load order aren't moved.",
            "{} other selected mods stay: Workshop mods, the game's own and mods in the load order aren't moved."
        ));
    }
    super::confirm::dialog(
        super::confirm::Question {
            key: "recycle",
            title: tr_n!(
                names.len(),
                "Move {} mod to the Recycle Bin?",
                "Move {} mods to the Recycle Bin?"
            ),
            lines,
            items: names,
            confirm: tr("Move to the Recycle Bin").into(),
            danger: true,
            dont_ask: Some(asking.dont_ask),
            on_tick: |s: &mut App| s.copy_removal.tick(),
            on_confirm: |dont_ask_again| Action::RecycleConfirm { dont_ask_again },
            on_cancel: Action::RecycleCancel,
        },
        k,
        layer,
    );
}
