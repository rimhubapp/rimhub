//! The Lists panel's reference and comparison: the reference list picker (whose mods Inactive
//! marks), the compare button on each list, and the comparison itself. The logic is in
//! `crate::reference`; this only builds actions.

use crate::language::tr;
use crate::tr;
use rune::{El, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Menu, MenuItem,
};

use super::inactive::{COMPARE, HISTORY};
use super::{act, icons, lucide, menus};
use crate::app::{Action, App};
use crate::reference::{LISTED, LOAD_ORDER, Line};

/// A list's compare button: against the load order.
pub fn compare_button(name: &str, key: &str, k: &Kit) -> El {
    let name = name.to_string();
    IconButton::new(&COMPARE)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr!("Compare {} with the load order", name))
        .help(tr("Compare with the load order, or another list"))
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::ListCompare {
                    name: name.clone(),
                    with: None,
                },
            )
        })
        .build(k)
        .key(format!("lists-compare-{key}"))
}

/// "Reference: <list> ▾" under the name field: the list Inactive marks, to build a load order
/// again from it.
pub fn reference_row(s: &App, k: &Kit) -> Option<El> {
    if s.lists.kept.is_empty() {
        return None;
    }
    let chosen = s.reference.list.clone();
    let said = chosen.clone().unwrap_or_else(|| tr("None").into());
    let button = Button::new(said)
        .icon(&HISTORY)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut App| menus::toggle(s, menus::LIST_REFERENCE))
        .build(k)
        .key("lists-reference")
        .help(tr(
            "Pick a list whose mods Inactive marks, to build the load order again from it",
        ));
    Some(
        row()
            .key("lists-reference-row")
            .w_full()
            .gap(6.0)
            .center_y()
            .child(text(tr("Reference")).font(k.ty.small).color(k.c.text_muted))
            .child(menus::trigger(s, menus::LIST_REFERENCE, button, k))
            .children(chosen.map(|_| {
                text(tr("marked in Inactive"))
                    .font(k.ty.small)
                    .color(k.c.text_faint)
                    .truncate()
                    .shrink()
                    .min_w(0.0)
            })),
    )
}

/// The reference picker's menu: none, or any kept list.
pub fn reference_menu(s: &App, m: Menu) -> Menu {
    let now = s.reference.list.clone();
    let m = m.group_label(tr("Mark the inactive mods of")).item(
        MenuItem::new(tr("No list"))
            .key("menu-reference-none")
            .checked(now.is_none())
            .on_select(|s: &mut App| {
                s.menu = None;
                act(s, Action::ListReference { name: None });
            }),
    );
    s.lists.kept.iter().enumerate().fold(m, |m, (at, kept)| {
        let name = kept.name.clone();
        m.item(
            MenuItem::new(name.clone())
                .key(format!("menu-reference-{at}"))
                .icon(&lucide::LIST)
                .checked(now.as_deref() == Some(name.as_str()))
                .shortcut(crate::filter::list_word(&name))
                .on_select(move |s: &mut App| {
                    s.menu = None;
                    act(
                        s,
                        Action::ListReference {
                            name: Some(name.clone()),
                        },
                    );
                }),
        )
    })
}

/// What the compared list is set against: the load order or another list.
pub fn compare_menu(s: &App, m: Menu) -> Menu {
    let Some((name, with)) = s.reference.compare.clone() else {
        return m;
    };
    let pick = move |label: String, key: String, other: Option<String>, on: bool| {
        let name = name.clone();
        MenuItem::new(label)
            .key(key)
            .checked(on)
            .on_select(move |s: &mut App| {
                s.menu = None;
                act(
                    s,
                    Action::ListCompare {
                        name: name.clone(),
                        with: other.clone(),
                    },
                );
            })
    };
    let compared = s.reference.compare.as_ref().map(|(n, _)| n.clone());
    let mut m = m.group_label(tr("Compare with")).item(pick(
        tr("The load order").into(),
        "menu-compare-load-order".into(),
        None,
        with.is_none(),
    ));
    for (at, kept) in s.lists.kept.iter().enumerate() {
        if compared
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(&kept.name))
        {
            continue;
        }
        let on = with
            .as_deref()
            .is_some_and(|w| w.eq_ignore_ascii_case(&kept.name));
        m = m.item(
            pick(
                kept.name.clone(),
                format!("menu-compare-{at}"),
                Some(kept.name.clone()),
                on,
            )
            .icon(&lucide::LIST),
        );
    }
    m
}

fn heading(t: String, k: &Kit) -> El {
    text(t)
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
        .pt(6.0)
}

fn line(
    glyph: &'static rune::Icon,
    name: &str,
    why: Option<String>,
    tone: rune::Color,
    k: &Kit,
) -> El {
    row()
        .w_full()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .child(icon(glyph, 14.0).color(tone))
        .child(
            text(name.to_owned())
                .font(k.ty.small)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(el().grow(1.0))
        .children(why.map(|w| text(w).font(k.ty.text_xsmall).color(k.c.text_faint)))
}

fn more(hidden: usize, open: bool, k: &Kit) -> El {
    let (label, on) = match open {
        true => (tr!("Show the first {}", LISTED), false),
        false => (tr!("{} more", hidden), true),
    };
    row().child(
        Button::new(label)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::ListCompareShowAll { on }))
            .build(k)
            .key(if on {
                "lists-compare-show-all"
            } else {
                "lists-compare-show-fewer"
            }),
    )
}

/// The comparison asked for, under the lists.
pub fn comparison(s: &App, k: &Kit) -> Option<El> {
    let c = crate::reference::compared(s)?;
    let cut = |n: usize| {
        if s.reference.show_all {
            n
        } else {
            n.min(LISTED)
        }
    };
    let against = Button::new(tr(&c.right))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .icon(&lucide::LIST)
        .on_press(|s: &mut App| menus::toggle(s, menus::LIST_COMPARE))
        .build(k)
        .key("lists-compare-with")
        .help(tr("Compare with the load order or another list"));
    let close = IconButton::new(&icons::CLOSE)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Close the comparison"))
        .on_press(|s: &mut App| act(s, Action::ListCompareClose))
        .build(k)
        .key("lists-compare-close");
    let mut out = col()
        .key("lists-comparison")
        .role("region")
        .label(tr!("{} compared with {}", tr(&c.left), tr(&c.right)))
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(icon(&COMPARE, 14.0).color(k.c.text_muted))
                .child(
                    text(tr(&c.left).to_owned())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong)
                        .truncate()
                        .shrink()
                        .min_w(0.0),
                )
                .child(text(tr("against")).font(k.ty.small).color(k.c.text_muted))
                .child(menus::trigger(s, menus::LIST_COMPARE, against, k))
                .child(el().grow(1.0))
                .child(close),
        )
        .child(
            text(tr!(
                "{} in both · {} only in {} · {} only in {}",
                c.both,
                c.only_left.len(),
                tr(&c.left),
                c.only_right.len(),
                lower(&c.right)
            ))
            .key("lists-compare-summary")
            .font(k.ty.small)
            .color(k.c.text_base)
            .wrap(),
        );
    let section = |out: El, title: String, lines: &[Line], glyph, tone| {
        let mut out = out.child(heading(title, k));
        for l in lines.iter().take(cut(lines.len())) {
            let why = (!l.installed).then(|| tr("not installed").to_string());
            out = out.child(line(glyph, &l.name, why, tone, k));
        }
        if lines.len() > LISTED {
            out = out.child(more(lines.len() - LISTED, s.reference.show_all, k));
        }
        out
    };
    if !c.only_left.is_empty() {
        out = section(
            out,
            tr!(
                "ONLY IN {} · {}",
                tr(&c.left).to_uppercase(),
                c.only_left.len()
            ),
            &c.only_left,
            &lucide::MINUS,
            k.c.warning.fg,
        );
    }
    if !c.only_right.is_empty() {
        out = section(
            out,
            tr!(
                "ONLY IN {} · {}",
                tr(&c.right).to_uppercase(),
                c.only_right.len()
            ),
            &c.only_right,
            &lucide::PLUS,
            k.c.icon_faint,
        );
    }
    if !c.moved.is_empty() {
        out = out.child(heading(tr!("IN ANOTHER PLACE · {}", c.moved.len()), k));
        for m in c.moved.iter().take(cut(c.moved.len())) {
            out = out.child(line(
                &lucide::SORT,
                &m.name,
                Some(format!("#{} → #{}", m.from, m.to)),
                k.c.icon_faint,
                k,
            ));
        }
        if c.moved.len() > LISTED {
            out = out.child(more(c.moved.len() - LISTED, s.reference.show_all, k));
        }
    }
    if c.only_left.is_empty() && c.only_right.is_empty() && c.moved.is_empty() {
        out = out.child(
            text(crate::tr_n!(
                c.both,
                "The same {} mod in the same order",
                "The same {} mods in the same order"
            ))
            .font(k.ty.small)
            .color(k.c.success.fg),
        );
    }
    Some(out)
}

fn lower(name: &str) -> String {
    match name {
        LOAD_ORDER => tr("the load order").into(),
        n => n.into(),
    }
}
