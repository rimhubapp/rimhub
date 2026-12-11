//! The Inactive panel's order and filter menus, its All / New tabs, the filter's pills, its
//! reference chip, and the quiet marks on its rows ("New", in the reference list). The logic is in `crate::inactive`,
//! `crate::filter` and `crate::reference`; this only builds actions.

use crate::language::tr;
use crate::tr;
use rune::{Color, El, Icon, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, Menu, MenuEntry, MenuItem};

use super::{act, icons, lucide, menus};
use crate::app::{Action, App};
use crate::filter::{self, WORDS};
use crate::inactive::{self, KEYS, REFERENCE};
use crate::layout::Panel;
use crate::model::Side;
use rimstack_core::mods::list::SortKey;

/// Lucide's arrow-down-up, for the Inactive list's order.
pub static ORDER: Icon = Icon {
    name: "lucide-arrow-down-up",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m3 16 4 4 4-4"/><path d="M7 20V4"/><path d="m21 8-4-4-4 4"/><path d="M17 4v16"/></g>"#,
};

/// Lucide's history, for a mod in the reference list.
pub static HISTORY: Icon = Icon {
    name: "lucide-history",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/></g>"#,
};

/// Lucide's git-compare-arrows, to compare two lists.
pub static COMPARE: Icon = Icon {
    name: "lucide-git-compare-arrows",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="5" cy="6" r="3"/><path d="M12 6h5a2 2 0 0 1 2 2v7"/><path d="m15 9-3-3 3-3"/><circle cx="19" cy="18" r="3"/><path d="M12 18H7a2 2 0 0 1-2-2V9"/><path d="m9 15 3 3-3 3"/></g>"#,
};

fn set_filter(s: &mut App, text: String) {
    s.menu = None;
    act(s, Action::Filter { text });
}

/// The order button in Inactive's header: lit when the list isn't by category.
pub fn order_trigger(s: &App, k: &Kit) -> El {
    let now = s.mods.inactive_by();
    let said = inactive::said(now);
    let button = IconButton::new(&ORDER)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr!("Order inactive mods: {}", said))
        .help(tr!("Order: {}", said))
        .pressed(now.is_some())
        .expanded(s.menu == Some(menus::INACTIVE_ORDER))
        .on_press(|s: &mut App| menus::toggle(s, menus::INACTIVE_ORDER))
        .build(k);
    menus::trigger(s, menus::INACTIVE_ORDER, button, k)
}

/// The order menu: by category under headings, or flat by one of RimStack's keys; picking the
/// key on show again turns it round.
pub fn order_menu(s: &App, m: Menu) -> Menu {
    let now = s.mods.inactive_by();
    let m = m.group_label(tr("Order inactive mods by"));
    std::iter::once(None)
        .chain(KEYS.into_iter().map(Some))
        .fold(m, |m, key| {
            let on = now.map(|(k, _)| k) == key;
            let by = inactive::then(now, key);
            let mut item = MenuItem::new(tr(inactive::label(key)))
                .key(format!(
                    "menu-order-{}",
                    key.map_or("category", |k| k.key())
                ))
                .checked(on)
                .on_select(move |s: &mut App| {
                    s.menu = None;
                    act(s, Action::InactiveOrder { by: by.clone() });
                });
            // Group, like category, is headings only: it has no direction to say.
            if key != Some(SortKey::Group)
                && let (true, Some((key, down))) = (on, now)
            {
                item = item.shortcut(tr(inactive::way(key, down)));
            }
            if key.is_none() {
                item = item.description(tr("Under headings"));
            } else if key == Some(SortKey::Group) {
                item = item.description(tr("Under categories and tags"));
            }
            m.item(item)
        })
}

/// The filter menu: RimStack's filter words that say something about a mod, each checked while
/// it's in the filter, its word beside it; the reference list's word; the categories.
pub fn filter_menu(s: &App, mut m: Menu) -> Menu {
    let text = s.mods.filter().to_string();
    m = m.group_label(tr("Show only"));
    for w in WORDS {
        let word = w.word;
        let on = filter::has_word(&text, word);
        let count = match word {
            filter::NEW => Some(s.inactive.new.len()).filter(|n| *n > 0),
            _ => None,
        };
        let mut item = MenuItem::new(tr(w.label))
            .key(format!("menu-word-{}", word.replace(':', "-")))
            .checked(on)
            .shortcut(word)
            .help(capital(tr(w.about)))
            .on_select(move |s: &mut App| {
                let text = filter::toggled(s.mods.filter(), word);
                set_filter(s, text);
            });
        if let Some(n) = count {
            item = item.badge(n.to_string());
        }
        m = m.item(item);
    }
    if let Some(name) = s.reference.list.clone() {
        let word = filter::list_word(&name);
        let on = filter::has_word(&text, &word);
        m = m.item(
            MenuItem::new(tr!("In {}", name))
                .key("menu-word-reference")
                .icon(&HISTORY)
                .checked(on)
                .shortcut(word.clone())
                .help(tr("The mods your reference list has"))
                .on_select(move |s: &mut App| {
                    let text = filter::toggled(s.mods.filter(), &word);
                    set_filter(s, text);
                }),
        );
    }
    m = m.separator().item(
        MenuItem::new(tr("Categories"))
            .key("menu-categories")
            .icon(&lucide::LAYERS)
            .submenu(categories(s), s.inactive.categories_open)
            .on_submenu(|s: &mut App, open| s.inactive.categories_open = open),
    );
    if !s.inactive.new.is_empty() {
        m = m.item(
            MenuItem::new(tr("Mark new mods as seen"))
                .key("menu-new-seen")
                .icon(&lucide::CHECK)
                .on_select(|s: &mut App| {
                    s.menu = None;
                    act(s, Action::NewSeen);
                }),
        );
    }
    if !text.is_empty() {
        m = m.item(
            MenuItem::new(tr("Clear filter"))
                .key("menu-filter-clear")
                .icon(&icons::CLOSE)
                .on_select(|s: &mut App| set_filter(s, String::new())),
        );
    }
    m
}

/// Open or collapse each heading, or all of them.
fn categories(s: &App) -> Vec<MenuEntry> {
    use rimstack_core::mods::list::Category;
    let all = |label: &str, key: &str, collapsed: bool| {
        MenuEntry::item(MenuItem::new(label).key(format!("menu-{key}")).on_select(
            move |s: &mut App| {
                s.menu = None;
                s.inactive.categories_open = false;
                act(
                    s,
                    Action::CollapseAll {
                        side: Side::Inactive,
                        collapsed,
                    },
                );
            },
        ))
    };
    let mut out = vec![
        all(tr("Open every category"), "inactive-expand", false),
        all(tr("Collapse every category"), "inactive-collapse", true),
        MenuEntry::Separator,
    ];
    for category in Category::ALL {
        let shown = !s.mods.is_collapsed(Side::Inactive, category);
        out.push(MenuEntry::item(
            MenuItem::new(tr(category.label()))
                .key(format!("menu-category-{}", category.key()))
                .icon(icons::category(category))
                .checked(shown)
                // Opening or collapsing a heading is view state, as clicking the heading is.
                .on_select(move |s: &mut App| s.mods.toggle_category(Side::Inactive, category)),
        ));
    }
    out
}

fn capital(words: &str) -> String {
    let mut c = words.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// A small pill that puts a filter word in or takes it out.
fn word_chip(key: &str, said: String, help: String, word: String, on: bool, k: &Kit) -> El {
    let (fg, bg) = (k.c.info.fg, k.c.info.bg);
    row()
        .key(key.to_string())
        .role("button")
        .label(said.clone())
        .checked(on)
        .focusable(true)
        .h(20.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(10.0)
        .fill(if on { bg } else { bg.alpha(0.5) })
        .border(1.0, fg.alpha(if on { 0.6 } else { 0.25 }))
        .hover(bg)
        .child(text(said).font(k.ty.text_xsmall_medium).color(fg))
        .help(help)
        .on_press(move |s: &mut App| {
            let text = filter::toggled(s.mods.filter(), &word);
            set_filter(s, text);
        })
}

/// What sits under the header of the panel holding the filter: Inactive's All / New tabs while
/// any inactive mod is new, and the filter's terms as pills. `None` when there's neither.
pub fn strip(s: &App, p: Panel, k: &Kit) -> Option<El> {
    let holds_filter = match p {
        Panel::Inactive => true,
        Panel::Active => !s.layout.contains(&Panel::Inactive),
        _ => false,
    };
    if !holds_filter || s.is_customizing() {
        return None;
    }
    let tabs = (p == Panel::Inactive).then(|| new_tabs(s, k)).flatten();
    // The New tab says `is:new` already; a pill beside it would say it twice.
    let pills: Vec<(usize, &String)> = s
        .filter_pills
        .iter()
        .enumerate()
        .filter(|(_, w)| tabs.is_none() || *w != filter::NEW)
        .collect();
    let pills = (!pills.is_empty()).then(|| pill_row(&pills, k));
    if tabs.is_none() && pills.is_none() {
        return None;
    }
    Some(
        rune::col()
            .key(format!("panel-{}-strip", p.key()))
            .w_full()
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
            .children(tabs)
            .children(pills),
    )
}

/// All / New: picking New shows only the mods installed since the game was last started
/// (RimStack's "n new" chip), with a way to activate them all or mark them seen.
fn new_tabs(s: &App, k: &Kit) -> Option<El> {
    let n = inactive::new_inactive(s).len();
    if n == 0 {
        return None;
    }
    let showing = inactive::showing_new(s);
    let all = s.mods.list(Side::Inactive).len();
    // Small text tabs rather than a segmented control: the strip costs the list less than one
    // row, so the Inactive list keeps RimStack's density while the tabs show.
    let tab = |key: &str, said: String, count: String, on: bool, count_ink: Color, help: String| {
        let ink = match on {
            true => k.c.text_strong,
            false => k.c.text_muted,
        };
        row()
            .key(key.to_string())
            .role("tab")
            .label(format!("{said} {count}"))
            .checked(on)
            .focusable(true)
            .h(22.0)
            .px(8.0)
            .gap(5.0)
            .center_y()
            .radius(5.0)
            // A wash of the text's own colour, so the picked tab reads in every theme (the
            // contrast theme's borders are as light as its text).
            .fill(if on {
                k.c.text_strong.alpha(0.12)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if on {
                    k.c.border_strong
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover(k.c.text_strong.alpha(0.08))
            .child(text(said).font(k.ty.small_medium).color(ink))
            .child(text(count).font(k.ty.small).color(count_ink))
            .help(help)
    };
    let all_tab = tab(
        "inactive-tab-all",
        tr("All").to_string(),
        super::logs::thousands(all),
        !showing,
        if showing {
            k.c.text_faint
        } else {
            k.c.text_strong
        },
        tr("Every inactive mod").to_string(),
    )
    .on_press(|s: &mut App| act(s, Action::NewShow { on: false }));
    // The New count in the success colour: something arrived since the game last ran.
    let new_tab = tab(
        "inactive-tab-new",
        tr("New").to_string(),
        n.to_string(),
        showing,
        k.c.success.fg,
        tr("Installed since the game was last started from RimHub. Starting the game marks them seen.")
            .to_string(),
    )
    .on_press(|s: &mut App| act(s, Action::NewShow { on: true }));
    let tabs = row()
        .key("inactive-tabs")
        .role("tablist")
        .label(tr("Inactive mods to show"))
        .gap(2.0)
        .center_y()
        .child(all_tab)
        .child(new_tab);
    let mut out = row()
        .key("inactive-tabs-row")
        .w_full()
        .px(8.0)
        .py(2.0)
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(tabs);
    // As RimStack offers it: only while the filter is just `is:new`, so every new mod is in view
    // and "all" means what the list shows.
    let only_new = s.filter_pills.len() == 1 && s.filter.text.trim().is_empty();
    if showing && only_new {
        out = out.child(
            rune_kit::Button::new(tr!("Activate all {}", n))
                .icon(&lucide::PLUS)
                .variant(rune_kit::ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::NewActivate))
                .build(k)
                .key("inactive-new-activate")
                .help(tr(
                    "Each goes where its rules put it in the load order. One Undo takes them all back.",
                )),
        );
    }
    if showing {
        out = out.child(
                rune_kit::Button::new(tr("Mark as seen"))
                    .icon(&lucide::CHECK)
                    .variant(rune_kit::ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::NewSeen))
                    .build(k)
                    .key("inactive-new-seen")
                    .help(tr(
                        "Nothing is new until more mods are installed (starting the game does this too)",
                    )),
            );
    }
    Some(out)
}

/// The filter's terms, each a pill whose × takes just it out; they wrap onto more lines when the
/// panel is narrow.
fn pill_row(pills: &[(usize, &String)], k: &Kit) -> El {
    let (fg, bg) = (k.c.success.fg, k.c.success.bg);
    let mut out = row()
        .key("filter-pills")
        .role("group")
        .label(tr("Filter terms"))
        .w_full()
        .px(10.0)
        .py(5.0)
        .gap(4.0)
        .center_y()
        .flex_wrap();
    for &(at, word) in pills {
        let remove = word.clone();
        out = out.child(
            row()
                .key(format!("filter-pill-{at}"))
                .role("button")
                .label(tr!("Remove {} from the filter", word))
                .focusable(true)
                .h(22.0)
                .pl(8.0)
                .pr(5.0)
                .gap(4.0)
                .center_y()
                .radius(11.0)
                .fill(bg)
                .border(1.0, fg.alpha(0.45))
                .hover(fg.alpha(0.22))
                .child(text(word.clone()).font(k.ty.text_xsmall_medium).color(fg))
                .child(icon(&icons::CLOSE, 10.0).color(fg))
                .help(tr("Remove"))
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::FilterRemove {
                            word: remove.clone(),
                        },
                    )
                }),
        );
    }
    out.child(
        row()
            .key("filter-pills-clear")
            .role("button")
            .label(tr("Clear filter"))
            .focusable(true)
            .h(22.0)
            .px(6.0)
            .center_y()
            .radius(5.0)
            .hover(k.c.border_weak)
            .child(
                text(tr("Clear filter"))
                    .font(k.ty.text_xsmall_medium)
                    .color(k.c.text_muted),
            )
            .on_press(|s: &mut App| set_filter(s, String::new())),
    )
}

/// Backspace in an empty filter box takes the last pill out, as RimStack's does.
pub fn filter_key(s: &mut App, ev: &rune::KeyEvent) -> bool {
    if ev.key != rune::Key::Backspace || !s.filter.text.is_empty() {
        return false;
    }
    let Some(word) = s.filter_pills.last().cloned() else {
        return false;
    };
    act(s, Action::FilterRemove { word });
    true
}

/// The reference list's chip: how many of its mods are inactive, and a way to see only them.
pub fn reference_chip(s: &App, k: &Kit) -> Option<El> {
    let name = s.reference.list.clone()?;
    let n = s
        .mods
        .list(Side::Inactive)
        .iter()
        .filter(|&&u| s.mods.is_marked(REFERENCE, u))
        .count();
    let word = filter::list_word(&name);
    let on = filter::has_word(s.mods.filter(), &word);
    Some(word_chip(
        "inactive-reference",
        tr!("{} in {}", n, name),
        crate::tr_count!(
            n,
            "{} inactive mod {} has: show only them ({})",
            "{} inactive mods {} has: show only them ({})",
            n,
            name,
            word
        ),
        word,
        on,
        k,
    ))
}

/// An inactive row's quiet marks: "New", and the reference list's glyph.
pub fn row_marks(s: &App, uid: u32, k: &Kit) -> Option<El> {
    let new = s.mods.is_marked(filter::NEW, uid);
    let referenced = s
        .reference
        .list
        .as_deref()
        .filter(|_| s.mods.is_marked(REFERENCE, uid));
    if !new && referenced.is_none() {
        return None;
    }
    let mut out = row()
        .key(format!("mod-{uid}-inactive-marks"))
        .gap(5.0)
        .center_y();
    if new {
        out = out.child(
            row()
                .key(format!("mod-{uid}-new"))
                .role("img")
                .label(tr("New: installed since the game was last started"))
                .h(16.0)
                .px(5.0)
                .center_y()
                .radius(4.0)
                .fill(k.c.info.bg)
                .child(
                    text(tr("New"))
                        .font(k.ty.text_xsmall_medium)
                        .color(k.c.info.fg),
                )
                .help(tr("Installed since the game was last started")),
        );
    }
    if let Some(name) = referenced {
        out = out.child(
            row()
                .key(format!("mod-{uid}-reference"))
                .role("img")
                .label(tr!("In {}", name))
                .child(icon(&HISTORY, 11.0).color(k.c.text_faint))
                .help(tr!("In your reference list, {}", name)),
        );
    }
    Some(out)
}
