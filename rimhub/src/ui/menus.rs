//! The window's dropdown menus. Each is built from state twice: its trigger where it sits (a
//! panel header, the top bar), and its open surface at the window's root, so a menu opened from
//! a clipped panel isn't clipped with it. Which menu is open is view state (`App::menu`).

use rune::{El, PopupItem, PopupMenu, Tx};
use rune_kit::{Kit, Menu, MenuEntry, MenuItem};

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
pub const ACTIVE_ORDER: &str = "active-order";
pub const COLUMNS: &str = "active-columns-menu";
pub const INACTIVE_COLUMNS: &str = "inactive-columns-menu";
pub const DETAILS_MORE: &str = "details-more";
const ALL: [&str; 13] = [
    ACTIVE_ORDER,
    COLUMNS,
    INACTIVE_COLUMNS,
    LIST,
    MORE,
    CATEGORIES,
    RECENT,
    WORKSHOP_SORT,
    INACTIVE_ORDER,
    LIST_COMPARE,
    LIST_REFERENCE,
    SELECTION_LIST,
    DETAILS_MORE,
];

const BLANK: rune::Icon = rune::Icon {
    name: "blank",
    view: 24.0,
    body: "",
};

/// Opens `key`'s menu (or closes it, pressed again): for a trigger's `on_press`.
pub fn toggle(s: &mut App, key: &'static str) {
    s.menu = if s.menu == Some(key) { None } else { Some(key) };
}

/// A mod's menu (right-click, the Menu key, Shift+F10): its entries are built in `mod_menu`,
/// where they can be read without a window. A pop-up is asked for only so Rune finds where it
/// goes (the click, or the row when a key asked); `row_menu` draws the entries in the window.
pub fn mod_context(s: &mut App, uid: u32, anchor: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    if crate::mod_menu::mod_entries(s, uid).is_empty() {
        return;
    }
    s.mod_menu.open = Some(crate::mod_menu::Wanted::Mod(uid));
    place(anchor, tx);
}

/// A tag heading's menu.
pub fn tag_context(
    s: &mut App,
    side: Side,
    first: u32,
    anchor: impl Into<rune::PopupAnchor>,
    tx: &mut Tx,
) {
    if crate::mod_menu::tag_entries(s, side, first).is_empty() {
        return;
    }
    s.mod_menu.open = Some(crate::mod_menu::Wanted::Tag(side, first));
    place(anchor, tx);
}

/// A log line's menu.
pub fn line_context(s: &mut App, line: usize, anchor: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    s.mod_menu.open = Some(crate::mod_menu::Wanted::LogLine(line));
    place(anchor, tx);
}

fn row_more(s: &mut App, wanted: crate::mod_menu::Wanted, anchor: String, tx: &mut Tx) {
    s.mod_menu.open = Some(wanted);
    place(anchor, tx);
}

fn place(anchor: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    let nothing = PopupMenu::new().item(PopupItem::new("menu", "menu"));
    tx.popup_menu(nothing, anchor, |_: &mut App, _, _| {});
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
        Wanted::Replacement(uid) => {
            row_more(s, wanted, format!("downloads-replacement-{uid}-more"), tx)
        }
        Wanted::Download(id) => row_more(s, wanted, format!("download-{id}-more"), tx),
        Wanted::Changed(uid) => row_more(s, wanted, format!("downloads-changed-more-{uid}"), tx),
        Wanted::HubItem(hash) => {
            if crate::mod_menu::hub_item(s, hash).is_some() {
                row_more(s, wanted, format!("hub-row-{hash:08x}-menu"), tx);
            }
        }
        Wanted::LogLine(line) => {
            if let Some(key) = super::logs::line_key(s, line) {
                line_context(s, line, key, tx);
            }
        }
    }
    true
}

/// The glyph a menu entry wears, by its id: one small monochrome icon per line, as RimStack's.
fn glyph(id: &str) -> Option<&'static rune::Icon> {
    Some(match id {
        "toggle-on" | "group-new" => &lucide::PLUS,
        "toggle-off" | "unsubscribe" => &lucide::MINUS,
        "open-folder" => &lucide::FOLDER,
        "open-page" | "git-page" => &lucide::LINK,
        "show-old" | "show" => &lucide::SEARCH,
        "change-notes" => &lucide::EXTERNAL,
        "ignore" => &lucide::X,
        "copy-name" | "copy-id" | "copy-link" | "copy-local" | "copy-line" => &lucide::COPY,
        "page-steam" | "page-browser" | "replacement" => &lucide::EXTERNAL,
        "subscribe" | "git-update" | "requirements" => &lucide::DOWNLOAD,
        "warn-again" | "version-warn" => &lucide::ALERT,
        "version-ignore" | "hub-read" => &lucide::CHECK,
        // Their state is the tick on the right; the space keeps the text lined up.
        "answer-worked" | "answer-didnt" => &BLANK,
        "answer-remove" => &lucide::X,
        "hub-open" => &lucide::EXTERNAL,
        "hub-show" => &lucide::SEARCH,
        "hub-copy" => &lucide::COPY,
        "hub-mute" => &lucide::EYE_OFF,
        "textures" => &lucide::IMAGE,
        "bin" => &lucide::TRASH,
        "group-remove" | "tag-off" => &lucide::X,
        "colours" => &lucide::PALETTE,
        id if id.starts_with("group-") => &lucide::TAG,
        "tag-fold" => &lucide::LAYERS,
        _ => return None,
    })
}

/// A mod's or a tag's menu, drawn where its pop-up request says: a compact column of one-line
/// entries with their glyphs, hairlines between groups, a muted heading over a group that needs a
/// name, and destructive entries in the error colour.
pub fn row_menu(
    s: &App,
    k: &Kit,
    request: &rune::PopupMenuRequest,
    wanted: crate::mod_menu::Wanted,
    layer: &mut Vec<El>,
) {
    use crate::mod_menu::{Entry, Wanted};
    let entries = match wanted {
        Wanted::Mod(uid) => crate::mod_menu::mod_entries(s, uid),
        Wanted::Tag(side, first) => crate::mod_menu::tag_entries(s, side, first),
        Wanted::LogLine(line) => crate::mod_menu::line_entries(line),
        Wanted::Replacement(uid) => crate::mod_menu::replacement_entries(s, uid),
        Wanted::Download(id) => crate::mod_menu::download_entries(s, id),
        Wanted::Changed(uid) => crate::mod_menu::changed_entries(uid),
        Wanted::HubItem(hash) => crate::mod_menu::hub_entries(s, hash),
    };
    let close = |s: &mut App, tx: &mut Tx| {
        s.row_popup = None;
        s.mod_menu.open = None;
        s.mod_menu.colours_open = false;
        tx.resolve_popup_menu(None);
    };
    fn line(i: &crate::mod_menu::Item) -> MenuItem {
        let mut m = MenuItem::new(i.title.clone())
            .key(format!("mod-context-item-{}", i.id))
            .danger(i.danger);
        if i.checked {
            m = m.checked(true);
        }
        if let Some(g) = glyph(&i.id) {
            m = m.icon(g);
        }
        m
    }
    let point = request.point();
    let mut menu = Menu::new("mod-context")
        .label(match wanted {
            Wanted::LogLine(_) => tr("Log line menu"),
            Wanted::HubItem(_) => tr("Hub row menu"),
            _ => tr("Mod menu"),
        })
        .min_width(match wanted {
            Wanted::LogLine(_) => 160.0,
            _ => 230.0,
        })
        .open(true)
        .at(point.x, point.y)
        .on_close_tx(move |s: &mut App, tx: &mut Tx| close(s, tx));
    for entry in entries {
        menu = match entry {
            Entry::Item(i) if !i.enabled => menu,
            Entry::Item(i) => {
                let action = i.action.clone();
                menu.item(line(&i).on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    close(s, tx);
                    act(s, action.clone());
                }))
            }
            Entry::Separator => menu.separator(),
            Entry::Heading(text) => menu.group_label(text),
            Entry::Sub(title, inside) => {
                let open = s.mod_menu.colours_open;
                let inside = inside
                    .into_iter()
                    .filter_map(|e| match e {
                        Entry::Item(i) => {
                            let action = i.action.clone();
                            Some(MenuEntry::item(line(&i).on_select_tx(
                                move |s: &mut App, tx: &mut Tx| {
                                    close(s, tx);
                                    act(s, action.clone());
                                },
                            )))
                        }
                        _ => None,
                    })
                    .collect();
                menu.item(
                    MenuItem::new(title)
                        .key("mod-context-item-colours")
                        .icon(&lucide::PALETTE)
                        .submenu(inside, open)
                        .on_submenu(|s: &mut App, open| s.mod_menu.colours_open = open),
                )
            }
        };
    }
    let _ = menu.build(k, layer);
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
        ACTIVE_ORDER => super::columns::order_menu(s, m),
        COLUMNS => super::columns::columns_menu(s, Side::Active, m),
        INACTIVE_COLUMNS => super::columns::columns_menu(s, Side::Inactive, m),
        LIST_COMPARE => super::reference::compare_menu(s, m),
        LIST_REFERENCE => super::reference::reference_menu(s, m),
        SELECTION_LIST => super::selection::list_menu(s, m),
        DETAILS_MORE => super::details::more_menu(s, m),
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
    if crate::columns::compact_active_header(s) {
        m = m
            .item(
                item(tr("Undo"), "undo", Action::Undo)
                    .icon(&super::icons::UNDO)
                    .disabled(!s.mods.can_undo()),
            )
            .item(
                item(tr("Redo"), "redo", Action::Redo)
                    .icon(&super::icons::REDO)
                    .disabled(!s.mods.can_redo()),
            )
            .separator();
    }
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
    if s.settings.prefs.ignored_version.is_some() || s.settings.prefs.version_warnings_off {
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
