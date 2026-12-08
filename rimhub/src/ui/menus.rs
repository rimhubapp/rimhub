//! The window's dropdown menus. Each is built from state twice: its trigger where it sits (a
//! panel header, the top bar), and its open surface at the window's root, so a menu opened from
//! a clipped panel isn't clipped with it. Which menu is open is view state (`App::menu`).

use rimstack_core::mods::list::Category;
use rune::El;
use rune_kit::{Kit, Menu, MenuItem};

use super::{act, icons, lucide};
use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::Side;

pub const LIST: &str = "list-menu";
pub const MORE: &str = "active-more";
pub const CATEGORIES: &str = "inactive-categories";
pub const RECENT: &str = "find-recent";
pub const WORKSHOP_SORT: &str = "workshop-sort";
const ALL: [&str; 5] = [LIST, MORE, CATEGORIES, RECENT, WORKSHOP_SORT];

/// Opens `key`'s menu (or closes it, pressed again): for a trigger's `on_press`.
pub fn toggle(s: &mut App, key: &'static str) {
    s.menu = if s.menu == Some(key) { None } else { Some(key) };
}

fn item(label: impl Into<String>, key: &str, action: Action) -> MenuItem {
    MenuItem::new(label)
        .key(format!("menu-{key}"))
        .on_select(move |s: &mut App| {
            s.menu = None;
            act(s, action.clone());
        })
}

fn menu(s: &App, key: &'static str) -> Menu {
    let open = s.menu == Some(key);
    let m = Menu::new(key)
        .open(open)
        .min_width(220.0)
        .on_close(|s: &mut App| s.menu = None);
    match key {
        LIST => list_menu(s, m),
        MORE => more_menu(s, m),
        RECENT => recent_menu(s, m),
        WORKSHOP_SORT => super::workshop::sort_menu(s, m),
        _ => categories_menu(s, m),
    }
}

/// Find in files' recent searches, newest first, each run again with the options it had.
fn recent_menu(s: &App, m: Menu) -> Menu {
    let m = m.group_label("Search again");
    s.find
        .recent
        .all()
        .iter()
        .enumerate()
        .fold(m, |m, (at, kept)| {
            let place = crate::find::Place::of(&kept.place).unwrap_or_default();
            let mut label = format!("{} · {} · {}", kept.text, place.label(), kept.types.trim());
            for (on, said) in [
                (kept.case, "match case"),
                (kept.whole_word, "whole word"),
                (kept.regex, "pattern"),
            ] {
                if on {
                    label.push_str(" · ");
                    label.push_str(said);
                }
            }
            m.item(
                item(label, &format!("recent-{at}"), Action::FindRecent { at })
                    .icon(&lucide::CLOCK),
            )
        })
}

/// The list selector's: each kept list to load, and the way to the Lists screen.
fn list_menu(s: &App, mut m: Menu) -> Menu {
    if s.lists.kept.is_empty() {
        m = m.group_label("No lists kept yet");
    } else {
        m = m.group_label("Load a list into the load order");
    }
    for (i, kept) in s.lists.kept.iter().enumerate() {
        let name = kept.name.clone();
        m = m.item(
            item(
                name.clone(),
                &format!("list-{i}"),
                Action::ListLoad { name },
            )
            .icon(&lucide::LIST)
            .checked(s.lists.chosen.as_deref() == Some(kept.name.as_str())),
        );
    }
    m.separator().item(
        item(
            "Manage lists…",
            "lists-manage",
            Action::Screen {
                screen: Screen::Lists,
            },
        )
        .icon(&lucide::SAVE),
    )
}

/// The load order's overflow: what's used less than Sort and Save.
fn more_menu(s: &App, mut m: Menu) -> Menu {
    if s.mods.changes() > 0 {
        m = m.item(item("Revert to saved", "revert", Action::Revert).icon(&lucide::REVERT));
    }
    let (errors, advisories) = s.issues();
    if !errors.is_empty() || !advisories.is_empty() {
        m = m.item(
            item(
                "Show issues",
                "issues",
                Action::Inspect {
                    view: crate::workbench::Inspector::Issues,
                },
            )
            .icon(&lucide::ALERT),
        );
    }
    if s.settings.prefs.ignored_version.is_some() {
        m = m.item(item(
            "Show version advisories again",
            "advisories-unhide",
            Action::IgnoreAdvisories { on: false },
        ));
    }
    m = match &s.hunt {
        None => m.item(
            item("Find the broken mod…", "hunt-start", Action::HuntStart).icon(&lucide::SEARCH),
        ),
        Some(_) => m.item(
            item("Stop the mod hunt", "hunt-cancel", Action::HuntCancel).icon(&lucide::SEARCH),
        ),
    };
    m.item(item(
        "Collapse every category",
        "active-collapse",
        Action::CollapseAll {
            side: Side::Active,
            collapsed: true,
        },
    ))
    .item(item(
        "Open every category",
        "active-expand",
        Action::CollapseAll {
            side: Side::Active,
            collapsed: false,
        },
    ))
    .separator()
    .item(item("Customize layout…", "customize", Action::Customize).icon(&lucide::LAYOUT))
}

/// Inactive's category filter: open or collapse each heading, or all of them.
fn categories_menu(s: &App, m: Menu) -> Menu {
    let m = m
        .item(item(
            "Open every category",
            "inactive-expand",
            Action::CollapseAll {
                side: Side::Inactive,
                collapsed: false,
            },
        ))
        .item(item(
            "Collapse every category",
            "inactive-collapse",
            Action::CollapseAll {
                side: Side::Inactive,
                collapsed: true,
            },
        ))
        .separator()
        .group_label("Show");
    Category::ALL.into_iter().fold(m, |m, category| {
        let shown = !s.mods.is_collapsed(Side::Inactive, category);
        m.item(
            MenuItem::new(category.label())
                .key(format!("menu-category-{}", category.key()))
                .icon(icons::category(category))
                .checked(shown)
                // Opening or collapsing a heading is view state, as clicking the heading is.
                .on_select(move |s: &mut App| s.mods.toggle_category(Side::Inactive, category)),
        )
    })
}

/// `key`'s trigger: `button` wired to open the menu.
pub fn trigger(s: &App, key: &'static str, button: El, k: &Kit) -> El {
    menu(s, key).trigger(button).build_trigger(k)
}

/// Every open menu's surface, for the window's overlay layer.
pub fn overlays(s: &App, k: &Kit, layer: &mut Vec<El>) {
    for key in ALL {
        if s.menu == Some(key) {
            menu(s, key).build_overlay(k, layer);
        }
    }
}
