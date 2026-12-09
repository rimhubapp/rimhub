//! The window's dropdown menus. Each is built from state twice: its trigger where it sits (a
//! panel header, the top bar), and its open surface at the window's root, so a menu opened from
//! a clipped panel isn't clipped with it. Which menu is open is view state (`App::menu`).

use rune::{El, PopupItem, PopupMenu, Tx};
use rune_kit::{Kit, Menu, MenuItem};

use super::{act, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Screen;
use crate::model::Side;

pub const LIST: &str = "list-menu";
pub const MORE: &str = "active-more";
pub const CATEGORIES: &str = "inactive-categories";
pub const RECENT: &str = "find-recent";
pub const WORKSHOP_SORT: &str = "workshop-sort";
pub const INACTIVE_ORDER: &str = "inactive-order";
pub const LIST_COMPARE: &str = "lists-compare-with";
pub const LIST_REFERENCE: &str = "lists-reference";
pub const SELECTION_LIST: &str = "selection-list";
const ALL: [&str; 9] = [
    LIST,
    MORE,
    CATEGORIES,
    RECENT,
    WORKSHOP_SORT,
    INACTIVE_ORDER,
    LIST_COMPARE,
    LIST_REFERENCE,
    SELECTION_LIST,
];

/// Opens `key`'s menu (or closes it, pressed again): for a trigger's `on_press`.
pub fn toggle(s: &mut App, key: &'static str) {
    s.menu = if s.menu == Some(key) { None } else { Some(key) };
}

/// A mod's menu (right-click, the Menu key, Shift+F10): its entries are built in `mod_menu`,
/// where they can be read without a window; this draws them as a pop-up anchored at `anchor`.
pub fn mod_context(s: &mut App, uid: u32, anchor: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    popup(crate::mod_menu::mod_entries(s, uid), anchor, tx);
}

/// A tag heading's menu.
pub fn tag_context(
    s: &mut App,
    side: Side,
    first: u32,
    anchor: impl Into<rune::PopupAnchor>,
    tx: &mut Tx,
) {
    popup(crate::mod_menu::tag_entries(s, side, first), anchor, tx);
}

/// Opens the menu an action or a key asked for (`App::mod_menu`), anchored on its row. Runs from
/// `open_pending`, which has the window's `Tx`; true when one was opened.
pub fn open_wanted(s: &mut App, tx: &mut Tx) -> bool {
    use crate::mod_menu::Wanted;
    let Some(wanted) = s.mod_menu.wanted.take() else {
        return false;
    };
    match wanted {
        Wanted::Mod(uid) => mod_context(s, uid, format!("mod-{uid}"), tx),
        Wanted::Tag(side, first) => {
            tag_context(s, side, first, format!("{}-tag-{first}", side.key()), tx)
        }
    }
    true
}

/// The entries as a pop-up; a pick runs the action of the entry it names.
fn popup(entries: Vec<crate::mod_menu::Entry>, anchor: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    use crate::mod_menu::Entry;
    fn build(entries: &[Entry], picks: &mut Vec<(String, Action)>) -> PopupMenu {
        let mut menu = PopupMenu::new();
        for entry in entries {
            menu = match entry {
                Entry::Item(i) => {
                    picks.push((i.id.clone(), i.action.clone()));
                    menu.item(
                        PopupItem::new(i.id.clone(), i.title.clone())
                            .enabled(i.enabled)
                            .checked(i.checked),
                    )
                }
                Entry::Separator => menu.separator(),
                Entry::Sub(title, inside) => {
                    let inner = build(inside, picks);
                    menu.submenu(title.clone(), inner)
                }
            };
        }
        menu
    }
    if entries.is_empty() {
        return;
    }
    let mut picks = Vec::new();
    let menu = build(&entries, &mut picks);
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, _| {
        if let Some((_, action)) = picks.iter().find(|(id, _)| Some(id.as_str()) == picked) {
            act(s, action.clone());
        }
    });
}

pub(super) fn item(label: impl Into<String>, key: &str, action: Action) -> MenuItem {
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
        .on_close(|s: &mut App| {
            s.menu = None;
            s.inactive.categories_open = false;
        });
    match key {
        LIST => list_menu(s, m),
        MORE => more_menu(s, m),
        RECENT => recent_menu(s, m),
        WORKSHOP_SORT => super::workshop::sort_menu(s, m),
        INACTIVE_ORDER => super::inactive::order_menu(s, m),
        LIST_COMPARE => super::reference::compare_menu(s, m),
        LIST_REFERENCE => super::reference::reference_menu(s, m),
        SELECTION_LIST => super::selection::list_menu(s, m),
        _ => categories_menu(s, m),
    }
}

/// Find in files' recent searches, newest first, each run again with the options it had.
fn recent_menu(s: &App, m: Menu) -> Menu {
    let m = m.group_label(tr("Search again"));
    s.find
        .recent
        .all()
        .iter()
        .enumerate()
        .fold(m, |m, (at, kept)| {
            let place = crate::find::Place::of(&kept.place).unwrap_or_default();
            let mut label = format!(
                "{} · {} · {}",
                kept.text,
                tr(place.label()),
                kept.types.trim()
            );
            for (on, said) in [
                (kept.case, tr("match case")),
                (kept.whole_word, tr("whole word")),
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
        m = m.group_label(tr("No lists kept yet"));
    } else {
        m = m.group_label(tr("Load a list into the load order"));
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
            tr("Manage lists…"),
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
        m = m.item(item(tr("Revert to saved"), "revert", Action::Revert).icon(&lucide::REVERT));
    }
    let (errors, advisories) = s.issues();
    if !errors.is_empty() || !advisories.is_empty() {
        m = m.item(
            item(
                tr("Show issues"),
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
            tr("Show version advisories again"),
            "advisories-unhide",
            Action::IgnoreAdvisories { on: false },
        ));
    }
    m = match &s.hunt {
        None => m.item(
            item(
                format!("{}…", tr("Find the broken mod")),
                "hunt-start",
                Action::HuntStart,
            )
            .icon(&lucide::SEARCH),
        ),
        Some(_) => m.item(
            item(tr("Stop the mod hunt"), "hunt-cancel", Action::HuntCancel).icon(&lucide::SEARCH),
        ),
    };
    m.item(item(
        tr("Collapse every category"),
        "active-collapse",
        Action::CollapseAll {
            side: Side::Active,
            collapsed: true,
        },
    ))
    .item(item(
        tr("Open every category"),
        "active-expand",
        Action::CollapseAll {
            side: Side::Active,
            collapsed: false,
        },
    ))
    .separator()
    .item(item(tr("Customize layout…"), "customize", Action::Customize).icon(&lucide::LAYOUT))
}

/// Inactive's filter menu: the filter's words, then each heading to open or collapse.
fn categories_menu(s: &App, m: Menu) -> Menu {
    super::inactive::filter_menu(s, m)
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
