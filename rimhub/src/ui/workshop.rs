//! The Workshop browser, laid out as RimStack's: the search on top, the filters at the left, the
//! results as cards with their pictures, and the opened item in a column at the right. A narrow
//! window puts the filters behind a Filters button, as RimStack does, and the details cover the
//! results when there's no room beside them.
//!
//! The logic is in `crate::workshop`; this only builds actions. The results come a page at a
//! time, grouped into virtual rows of cards sized to the window's width.

use crate::language::{tr, upper};
use crate::tr;
use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use rune::{El, GrowthSpec, KeyEvent, ScrollSpec, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    Menu, MenuItem, ScrollBar, TextInput,
};

use super::{act, empty, lucide, menus, surfaces};
use crate::app::{Action, App};
use crate::prefs::Nav;
use crate::workshop::{
    Facet, Mode, Origin, Picture, Reading, Related, Row, Shown, Standing, Switch, standing,
};

const PAD: f32 = 16.0;
const GAP: f32 = 12.0;
const SIDE: f32 = 236.0;
const DETAILS: f32 = 372.0;
const CARD_LEAST: f32 = 212.0;
/// From this width the filters stay at the side; below it they're behind a button.
const WIDE: f32 = 1180.0;

thread_local! {
    static WIDTH: Cell<f32> = const { Cell::new(1440.0) };
}

/// The window's width in view points, noted by `ui::view` each run.
pub fn note_width(width: f32) {
    WIDTH.with(|w| w.set(width));
}

pub fn reset_scroll(s: &mut App, tx: &mut Tx) -> bool {
    if s.screen == crate::layout::Screen::Workshop && std::mem::take(&mut s.workshop.scroll_reset) {
        tx.scroll_to_instant("workshop-grid", 0.0, 0.0);
    }
    false
}

/// The window's width less the rail, as the Hub reckons how much room its notes have.
pub fn window_width(s: &App) -> f32 {
    width(s)
}

fn width(s: &App) -> f32 {
    let rail = match s.settings.prefs.nav {
        Nav::Rail => super::chrome::RAIL,
        Nav::Tabs => 0.0,
    };
    WIDTH.with(Cell::get) - rail
}

/// The panel header's count (only when the screen is split).
pub fn count(s: &App) -> Option<String> {
    let w = &s.workshop;
    w.searched.then(|| {
        crate::tr_count!(
            w.total,
            "{} result",
            "{} results",
            super::logs::thousands(w.total)
        )
    })
}

/// Keys once nothing else claimed them: Escape closes the details, then a related list.
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if tx.text_focused() || ev.key != Key::Escape {
        return false;
    }
    if s.workshop.selected.is_some() {
        act(s, Action::WorkshopSelect { id: None });
        return true;
    }
    if s.workshop.related.is_some() {
        act(s, Action::WorkshopBack);
        return true;
    }
    false
}

/// How the screen is cut at this width.
struct Cut {
    side: bool,
    results: bool,
    details: bool,
    across: usize,
    card: f32,
}

fn cut(s: &App) -> Cut {
    let w = &s.workshop;
    let avail = width(s);
    let wide = avail >= WIDE;
    let side = wide || w.filters_open;
    let opened = w.selected.is_some();
    let mut room = avail - PAD * 2.0;
    if wide {
        room -= SIDE + GAP;
    }
    // Narrow with the filters open, they take the room; details wait.
    let narrow_filters = !wide && w.filters_open;
    let mut details = opened && !narrow_filters;
    let mut results = !narrow_filters;
    if details {
        if room - DETAILS - GAP >= CARD_LEAST {
            room -= DETAILS + GAP;
        } else {
            results = false;
        }
    }
    if !results && !narrow_filters {
        details = true;
    }
    // The scroll bar's gutter.
    let usable = (room - 12.0).max(CARD_LEAST);
    let across = (((usable + GAP) / (CARD_LEAST + GAP)).floor() as usize).max(1);
    let card = ((usable + GAP) / across as f32 - GAP).floor();
    Cut {
        side,
        results,
        details: details && opened,
        across,
        card,
    }
}

pub fn body(s: &App, k: &Kit) -> El {
    if let Mode::Off(why) = &s.workshop.mode {
        return empty::state(
            "workshop-off",
            &lucide::LIBRARY,
            tr(why),
            Some(tr("Open RimHub's window to search the Workshop.")),
            k,
        );
    }
    let c = cut(s);
    let main = row()
        .key("workshop-main")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(PAD)
        .pb(PAD)
        .gap(GAP)
        .children(c.side.then(|| side(s, &c, k)))
        .children(c.results.then(|| results(s, &c, k)))
        .children(c.details.then(|| details(s, &c, k)));
    col()
        .key("workshop")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(header(s, k))
        .children(banner(s, k))
        .child(main)
}

fn header(s: &App, k: &Kit) -> El {
    let w = &s.workshop;
    let wide = width(s) >= WIDE;
    let mut query = TextInput::new(&w.query)
        .placeholder(tr(
            "Search, or w: id  t: tag  d: expansion  m: needs a mod  a: author  or a link",
        ))
        .label(tr("Search the Workshop"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .on_edit(|s: &mut App| &mut s.workshop.query)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.workshop.query.text.clone();
            act(s, Action::WorkshopQuery { text });
        })
        .on_submit(|s: &mut App, _: &mut Tx| act(s, Action::WorkshopSearch { text: None }));
    if !w.query.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        query = query.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::WorkshopQuery {
                    text: String::new(),
                },
            )
        });
    }
    let filters = (!wide).then(|| {
        let open = w.filters_open;
        Button::new(tr("Filters"))
            .icon(&lucide::FUNNEL)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .pressed(open)
            .on_press(move |s: &mut App| act(s, Action::WorkshopFilters { open: !open }))
            .build(k)
            .key("workshop-filters-toggle")
            .help(tr("Show or hide the filters"))
    });
    let queued = s.downloads.count(|st| !st.finished());
    let downloads = Button::new(match queued {
        0 => tr("Downloads").to_string(),
        n => tr!("Downloads · {}", n),
    })
    .icon(&lucide::DOWNLOAD)
    .variant(ButtonVariant::Neutral)
    .control_size(ControlSize::Small)
    .on_press(|s: &mut App| {
        act(
            s,
            Action::Screen {
                screen: crate::layout::Screen::Downloads,
            },
        );
        let section = crate::downloads::Section::Queue;
        act(s, Action::DownloadsSection { section });
    })
    .build(k)
    .key("workshop-downloads")
    .help(tr(
        "The Downloads queue: what's added here waits there for Download",
    ));
    row()
        .key("workshop-header")
        .w_full()
        .h(52.0)
        .px(PAD)
        .gap(10.0)
        .center_y()
        .children(filters)
        .child(
            row()
                .w(640.0)
                .shrink()
                .min_w(180.0)
                .child(query.build(k).key("workshop-query").w_full()),
        )
        .child(
            Button::new(tr("Search"))
                .icon(&lucide::SEARCH)
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .disabled(w.source().is_none())
                .on_press(|s: &mut App| act(s, Action::WorkshopSearch { text: None }))
                .build(k)
                .key("workshop-search")
                .help(tr("Search the Workshop")),
        )
        .child(el().grow(1.0))
        .child(downloads)
}

/// A related list in place of the results: what it is, and the way back.
fn banner(s: &App, k: &Kit) -> Option<El> {
    let (which, _, name) = s.workshop.related.as_ref()?;
    Some(
        row()
            .key("workshop-related")
            .mx(PAD)
            .mb(10.0)
            .px(10.0)
            .py(6.0)
            .gap(10.0)
            .radius(6.0)
            .center_y()
            .fill(k.c.info.bg)
            .border_sides([0.0, 0.0, 0.0, 2.0], k.c.info.fg)
            .child(icon(&lucide::INFO, 13.0).color(k.c.info.fg))
            .child(
                text(which.said(name))
                    .font(k.ty.small_medium)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                Button::new(tr("Back to results"))
                    .icon(&lucide::ARROW_LEFT)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::WorkshopBack))
                    .build(k)
                    .key("workshop-back"),
            ),
    )
}

fn heading(t: &str, k: &Kit) -> El {
    row().h(26.0).pt(8.0).center_y().child(
        text(t.to_owned())
            .font(k.ty.small_medium)
            .color(k.c.text_strong),
    )
}

/// A key for an element from an id a player may type (`1.6`, an app id).
fn slug(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// One tick: + shows only those, − hides them.
fn tick(
    key: String,
    label: String,
    glyph: &'static rune::Icon,
    on: bool,
    danger: bool,
    action: Action,
    k: &Kit,
) -> El {
    let sf = surfaces();
    let tone = if danger { k.c.danger.fg } else { k.c.bg_accent };
    let mut t = row()
        .key(key)
        .role("checkbox")
        .label(label.clone())
        .checked(on)
        .focusable(true)
        .size(22.0, 22.0)
        .radius(5.0)
        .center()
        .child(icon(glyph, 12.0).color(if on {
            k.c.icon_contrast
        } else {
            k.c.icon_faint
        }))
        .on_press(move |s: &mut App| act(s, action.clone()))
        .help(label);
    t = if on {
        t.fill(tone)
    } else {
        t.fill(sf.ctl).hover(k.c.hover)
    };
    t
}

fn facet(f: &Facet, dlc: bool, k: &Kit) -> El {
    let make = |include: bool| match dlc {
        true => Action::WorkshopDlc {
            app: f.id.clone(),
            include,
        },
        false => Action::WorkshopTag {
            tag: f.id.clone(),
            include,
        },
    };
    let stem = format!("{}-{}", if dlc { "dlc" } else { "tag" }, slug(&f.id));
    row()
        .key(format!("workshop-facet-{stem}"))
        .w_full()
        .h(26.0)
        .gap(6.0)
        .center_y()
        .child(
            text(tr(&f.label))
                .font(k.ty.small)
                .color(if f.exclude {
                    k.c.text_faint
                } else {
                    k.c.text_base
                })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .children(f.count.map(|n| {
            text(super::logs::thousands(n))
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint)
        }))
        .child(tick(
            format!("workshop-keep-{stem}"),
            tr!("Only show {}", tr(&f.label)),
            &lucide::PLUS,
            f.include,
            false,
            make(true),
            k,
        ))
        .child(tick(
            format!("workshop-hide-{stem}"),
            tr!("Hide {}", tr(&f.label)),
            &lucide::MINUS,
            f.exclude,
            true,
            make(false),
            k,
        ))
}

fn switch(key: &str, on: bool, label: &str, switch: Switch, k: &Kit) -> El {
    super::leading_switch(key, on, label, k, move |s| {
        act(s, Action::WorkshopSwitch { switch, on: None })
    })
}

fn side(s: &App, c: &Cut, k: &Kit) -> El {
    let w = &s.workshop;
    let bar = &w.sidebar;
    let mut body = col()
        .key("workshop-side-body")
        .w_full()
        .px(12.0)
        .pb(14.0)
        .gap(2.0)
        .child(heading(tr("Filters"), k))
        .child(switch(
            "workshop-hide-installed",
            s.settings.prefs.workshop_hide_installed,
            tr("Hide installed"),
            Switch::HideInstalled,
            k,
        ))
        .child(switch(
            "workshop-hide-unowned",
            w.asked.picked.hide_unowned,
            tr("Only expansions I own"),
            Switch::HideUnowned,
            k,
        ))
        .child(switch(
            "workshop-show-incompatible",
            w.asked.picked.show_incompatible,
            tr("Show banned or removed"),
            Switch::ShowIncompatible,
            k,
        ))
        .children(w.key_mode().then(|| {
            switch(
                "workshop-mature",
                s.settings.prefs.show_mature,
                tr("Show adult content"),
                Switch::Mature,
                k,
            )
        }))
        .child(el().w_full().h(1.0).mt(8.0).fill(k.c.border_weak))
        .child(heading(tr("TYPE"), k))
        .children(bar.types.iter().map(|f| facet(f, false, k)));
    if !bar.versions.is_empty() {
        body = body
            .child(heading(tr("GAME VERSION"), k))
            .children(bar.versions.iter().map(|f| facet(f, false, k)));
    }
    if !bar.dlc.is_empty() {
        body = body
            .child(heading(tr("NEEDS EXPANSION"), k))
            .children(bar.dlc.iter().map(|f| facet(f, true, k)));
    }
    body = body.child(source_section(s, k));
    let mut side = col()
        .key("workshop-side")
        .h_full()
        .min_h(0.0)
        .radius(8.0)
        .fill(surfaces().panel)
        .border(1.0, k.c.border_weak)
        .scroll(ScrollSpec::default())
        .child(body)
        .scroll_bar(k);
    side = match c.results || c.details {
        true => side.w(SIDE),
        false => side.grow(1.0),
    };
    side
}

/// Where results come from, and the key: Steam with a key, or the database.
fn source_section(s: &App, k: &Kit) -> El {
    let w = &s.workshop;
    let mut sec = col()
        .key("workshop-source")
        .w_full()
        .gap(6.0)
        .child(heading(tr("SOURCE"), k));
    let line = |t: String| text(t).font(k.ty.text_xsmall).color(k.c.text_muted).wrap();
    match w.origin() {
        Origin::MadeUp => sec = sec.child(line(tr("Made-up items, for made-up mods").into())),
        // The same words as Settings' Workshop section, so the two never disagree.
        Origin::Steam => {
            sec = sec.child(
                line(tr(crate::workshop::key_status(s).said()).into()).key("workshop-key-status"),
            )
        }
        _ => {}
    }
    if let Some(db) = &w.database {
        sec = sec.child(line(tr!(
            "Workshop database: {} mods · {}",
            super::logs::thousands(db.items),
            crate::info::date(db.at)
        )));
        if !w.key_mode() {
            sec = sec.child(
                Button::new(if w.downloading {
                    tr("Downloading…")
                } else {
                    tr("Download again")
                })
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(w.downloading)
                .on_press(|s: &mut App| act(s, Action::WorkshopDatabaseDownload))
                .build(k)
                .key("workshop-database-again")
                .help(tr(
                    "Download the Workshop database again, for what's new since",
                )),
            );
        }
    }
    if w.key_mode() {
        return sec.child(
            Button::new(tr("Forget the key"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::WorkshopKeyForget))
                .build(k)
                .key("workshop-key-forget")
                .help(tr(
                    "Remove the key from the credential store; search the database",
                )),
        );
    }
    let input = TextInput::new(&w.key_input)
        .secure()
        .placeholder(tr("Steam Web API key"))
        .label(tr("Steam Web API key"))
        .width(None)
        .on_edit(|s: &mut App| &mut s.workshop.key_input)
        .on_submit(|s: &mut App, _: &mut Tx| act(s, Action::WorkshopKeyKeep { key: None }))
        .build(k)
        .key("workshop-key");
    sec = sec
        .child(line(
            tr("Search Steam directly, with trending sorts, collections and votes: keep your Steam Web API key here. It stays in the system's credential store.")
                .into(),
        ))
        .child(input)
        .child(
            Button::new(if w.key.checking { tr("Checking…") } else { tr("Keep the key") })
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(w.key.checking || w.key_input.text.trim().is_empty())
                .on_press(|s: &mut App| act(s, Action::WorkshopKeyKeep { key: None }))
                .build(k)
                .key("workshop-key-keep")
                .help(tr("Check the key with Steam, then keep it")),
        );
    if let Some(note) = &w.key.note {
        sec = sec.child(
            text(note.clone())
                .key("workshop-key-note")
                .font(k.ty.text_xsmall)
                .color(k.c.danger.fg)
                .wrap(),
        );
    }
    sec
}

/// Settings' Steam Web API key block: where the key stands, the key itself only as dots, a box
/// to keep a new one (checked with Steam, then kept in the credential store, replacing any kept
/// before) and Forget. The same `workshop_key_*` actions as the Workshop's side, so a key
/// RimHub found on its own can still be replaced or forgotten once the side hides its box.
pub fn settings_key(s: &App, k: &Kit) -> El {
    use crate::workshop::KeyStatus;
    let w = &s.workshop;
    let status = crate::workshop::key_status(s);
    let off = match &w.mode {
        Mode::Off(why) => Some(tr(why).to_owned()),
        _ => None,
    };
    let tone = match status {
        KeyStatus::Configured | KeyStatus::Stored | KeyStatus::Imported => k.c.success.fg,
        KeyStatus::Refused => k.c.danger.fg,
        KeyStatus::None | KeyStatus::Checking | KeyStatus::Waiting => k.c.text_muted,
    };
    let held = status.has_key();
    let line = row()
        .key("settings-steam-key-status")
        .role("status")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(icon(&lucide::KEY, 14.0).color(if held { tone } else { k.c.icon_faint }))
        // Never the key: dots of a fixed length, so not even its length shows.
        .children(held.then(|| {
            row()
                .key("settings-steam-key-mask")
                .role("img")
                .label(tr("Steam Web API key, hidden"))
                .h(22.0)
                .px(8.0)
                .center_y()
                .radius(5.0)
                .fill(surfaces().well)
                .border(1.0, k.c.border_weak)
                .child(text("••••••••••••").font(k.ty.small).color(k.c.text_muted))
        }))
        .child(
            text(tr(status.said()))
                .font(k.ty.small)
                .color(tone)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    let checking = w.key.checking;
    let typed = !w.key_input.text.trim().is_empty();
    let input = TextInput::new(&w.key_input)
        .secure()
        .placeholder(if held {
            tr("Paste a new key to replace it")
        } else {
            tr("Steam Web API key")
        })
        .label(tr("Steam Web API key"))
        .width(None)
        .read_only(off.is_some())
        .on_edit(|s: &mut App| &mut s.workshop.key_input)
        .on_submit(|s: &mut App, _: &mut Tx| act(s, Action::WorkshopKeyKeep { key: None }))
        .build(k)
        .key("settings-steam-key")
        .grow(1.0)
        .min_w(0.0);
    let keep = Button::new(match (checking, held) {
        (true, _) => tr("Checking…"),
        (false, true) => tr("Replace the key"),
        (false, false) => tr("Keep the key"),
    })
    .variant(ButtonVariant::Neutral)
    .control_size(ControlSize::Small)
    .disabled(checking || !typed || off.is_some())
    .on_press(|s: &mut App| act(s, Action::WorkshopKeyKeep { key: None }))
    .build(k)
    .key("settings-steam-key-keep")
    .help(tr("Check the key with Steam, then keep it"));
    let forget = held.then(|| {
        Button::new(tr("Forget the key"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .disabled(checking)
            .on_press(|s: &mut App| act(s, Action::WorkshopKeyForget))
            .build(k)
            .key("settings-steam-key-forget")
            .help(tr(
                "Remove the key from the credential store; search the database",
            ))
    });
    let note = w.key.note.as_ref().filter(|_| status != KeyStatus::Refused);
    col()
        .key("settings-steam")
        .w_full()
        .gap(6.0)
        .child(
            text(tr("Steam Web API key"))
                .font(k.ty.small_medium)
                .color(k.c.text_muted)
                .mt(4.0),
        )
        .child(line)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(input)
                .child(keep)
                .children(forget),
        )
        .children(note.map(|note| {
            text(note.clone())
                .key("settings-steam-key-note")
                .font(k.ty.small)
                .color(k.c.danger.fg)
                .wrap()
        }))
        .child(
            text(off.unwrap_or_else(|| {
                tr("Lets the Workshop search Steam directly, with trending sorts, collections and votes. The key stays in the system's credential store: never shown, logged or written to a file.").into()
            }))
            .font(k.ty.small)
            .color(k.c.text_faint)
            .wrap(),
        )
}

fn results(s: &App, c: &Cut, k: &Kit) -> El {
    let w = &s.workshop;
    let visible: Vec<_> = crate::workshop::visible_rows(s)
        .map(|(index, _)| index)
        .collect();
    let area = match empty_results(s, visible.is_empty(), k) {
        Some(state) => state,
        None => grid(s, c, visible, k),
    };
    col()
        .key("workshop-results")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .children(w.notice.as_ref().map(|n| {
            text(n.clone())
                .key("workshop-notice")
                .font(k.ty.small)
                .color(k.c.warning.fg)
                .wrap()
        }))
        .children((w.searched && w.problem.is_none()).then(|| results_bar(s, k)))
        .children(w.watch_notice.as_ref().map(|notice| {
            text(notice.clone())
                .key("workshop-watch-notice")
                .font(k.ty.small)
                .color(k.c.text_strong)
                .wrap()
        }))
        .children(chips(s, k))
        .child(area)
}

/// How many, the sort, and that a search runs.
fn results_bar(s: &App, k: &Kit) -> El {
    let w = &s.workshop;
    let found = match &w.related {
        Some(_) => crate::tr_n!(w.rows.len(), "{} item", "{} items"),
        None => w.sidebar.found(),
    };
    let offers = w.sort_offers();
    // Always there over a search's results, as in RimStack, even when the source offers one
    // sort: the order in use is worth seeing. A related list keeps its source's order.
    let sort = (w.related.is_none() && !offers.is_empty()).then(|| {
        let button = Button::new(tr(w.sort_label()))
            .icon(&lucide::SORT)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| menus::toggle(s, menus::WORKSHOP_SORT))
            .build(k)
            .key("workshop-sort")
            .help(tr("Sort the results"));
        menus::trigger(s, menus::WORKSHOP_SORT, button, k)
    });
    row()
        .key("workshop-results-bar")
        .w_full()
        .h(30.0)
        .gap(10.0)
        .center_y()
        .child(
            text(found)
                .key("workshop-found")
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .children(w.searching.then(|| {
            text(tr("Searching…"))
                .font(k.ty.small)
                .color(k.c.text_accent)
        }))
        .child(el().grow(1.0))
        .children(sort)
}

/// The sort menu's items, for `menus`.
pub fn sort_menu(s: &App, mut m: Menu) -> Menu {
    let chosen = s.workshop.sort_id();
    for offer in s.workshop.sort_offers() {
        let id = offer.id;
        m = m.item(
            MenuItem::new(tr(offer.label))
                .key(format!("menu-workshop-sort-{id}"))
                .checked(id == chosen)
                .on_select(move |s: &mut App| {
                    s.menu = None;
                    act(
                        s,
                        Action::WorkshopSort {
                            sort: id.to_string(),
                        },
                    )
                }),
        );
    }
    m
}

/// The filters in use, each with its clear; Items or Collections with the key.
fn chips(s: &App, k: &Kit) -> Option<El> {
    let w = &s.workshop;
    let bar = &w.sidebar;
    let keyed = w.key_mode() && w.related.is_none();
    if (bar.chips.is_empty() && !keyed) || !w.searched {
        return None;
    }
    let chip = |key: String, label: String, danger: bool, action: Action| {
        let tone = if danger {
            k.c.danger.fg
        } else {
            k.c.text_accent
        };
        row()
            .key(key)
            .role("button")
            .label(tr!("Remove the filter {}", label))
            .focusable(true)
            .h(24.0)
            .px(8.0)
            .gap(5.0)
            .radius(12.0)
            .center_y()
            .fill(surfaces().ctl)
            .border(1.0, k.c.border_weak)
            .hover(k.c.hover)
            .child(text(label).font(k.ty.small).color(tone))
            .child(icon(&super::icons::CLOSE, 10.0).color(k.c.icon_faint))
            .on_press(move |s: &mut App| act(s, action.clone()))
    };
    let mut r = row()
        .key("workshop-chips")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .center_y();
    for ch in &bar.chips {
        r = r.child(chip(
            format!("workshop-chip-{}", slug(&ch.id)),
            if ch.exclude {
                tr!("Not {}", tr(&ch.label))
            } else {
                tr(&ch.label).to_owned()
            },
            ch.exclude,
            Action::WorkshopClear {
                chip: Some(ch.id.clone()),
            },
        ));
    }
    if bar.chips.len() > 1 {
        r = r.child(
            Button::new(tr("Clear filters"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::WorkshopClear { chip: None }))
                .build(k)
                .key("workshop-clear-filters"),
        );
    }
    if keyed {
        let on = w.asked.collections;
        r = r.child(el().grow(1.0)).child(
            rune_kit::SegmentedControl::new(
                &[tr("Items"), tr("Collections")],
                Some(usize::from(on)),
            )
            .label(tr("Items or collections"))
            .fit()
            .on_pick(|s: &mut App, at: usize, _: &mut Tx| {
                act(
                    s,
                    Action::WorkshopSwitch {
                        switch: Switch::Collections,
                        on: Some(at == 1),
                    },
                )
            })
            .build(k)
            .key("workshop-collections"),
        );
    }
    Some(r)
}

/// What the results area says when it has no cards to show, with what to do next.
fn empty_results(s: &App, no_visible_rows: bool, k: &Kit) -> Option<El> {
    let w = &s.workshop;
    let button = |label: &str, key: &str, variant: ButtonVariant, action: Action| {
        Button::new(label.to_owned())
            .variant(variant)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, action.clone()))
            .build(k)
            .key(key.to_owned())
    };
    if w.source().is_none() {
        return Some(match w.reading {
            Reading::Missing => {
                let mut state = empty::state(
                    "workshop-no-database",
                    &lucide::DOWNLOAD,
                    tr("The Workshop database isn't downloaded"),
                    Some(tr("Download the Workshop database (about 100 MB) or add a Steam Web API key in Settings.")),
                    k,
                )
                .child(
                    Button::new(if w.downloading {
                        tr("Downloading…")
                    } else {
                        tr("Download the Workshop database")
                    })
                    .icon(&lucide::DOWNLOAD)
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Small)
                    .disabled(w.downloading)
                    .on_press(|s: &mut App| act(s, Action::WorkshopDatabaseDownload))
                    .build(k)
                    .key("workshop-database-download"),
                );
                if let Some(why) = &w.database_problem {
                    state = state.child(
                        text(why.clone())
                            .font(k.ty.small)
                            .color(k.c.danger.fg)
                            .wrap(),
                    );
                }
                state
            }
            _ => empty::state(
                "workshop-reading",
                &lucide::LIBRARY,
                tr("Reading the Workshop database…"),
                None,
                k,
            ),
        });
    }
    if !w.searched {
        return Some(
            empty::state(
                "workshop-start",
                &lucide::SEARCH,
                tr("Search the Workshop"),
                Some(tr("Press Enter to search.")),
                k,
            )
            .child(button(
                tr("Show the newest mods"),
                "workshop-newest",
                ButtonVariant::Neutral,
                Action::WorkshopSearch {
                    text: Some(String::new()),
                },
            )),
        );
    }
    if let Some(why) = &w.problem {
        return Some(
            empty::state(
                "workshop-problem",
                &lucide::CIRCLE_ALERT,
                tr("The search didn't work"),
                Some(tr(why)),
                k,
            )
            .child(button(
                tr("Try again"),
                "workshop-retry",
                ButtonVariant::Neutral,
                Action::WorkshopSearch { text: None },
            )),
        );
    }
    if no_visible_rows && !w.more {
        if w.searching {
            return Some(empty::state(
                "workshop-searching",
                &lucide::SEARCH,
                tr("Searching…"),
                None,
                k,
            ));
        }
        if !w.rows.is_empty() {
            return Some(
                empty::state(
                    "workshop-none-uninstalled",
                    &lucide::SEARCH,
                    tr("All matching mods are installed"),
                    None,
                    k,
                )
                .child(button(
                    tr("Show installed"),
                    "workshop-show-installed",
                    ButtonVariant::Neutral,
                    Action::WorkshopSwitch {
                        switch: Switch::HideInstalled,
                        on: Some(false),
                    },
                )),
            );
        }
        let filtered = !w.sidebar.chips.is_empty();
        let mut state = empty::state(
            "workshop-none",
            &lucide::SEARCH,
            tr("No mods match"),
            Some(tr(if w.origin() == crate::workshop::Origin::Database {
                "Local database only. Try fewer words or use a Steam API key for live search."
            } else {
                "Try fewer words, or clear some filters."
            })),
            k,
        );
        if filtered {
            state = state.child(button(
                tr("Clear filters"),
                "workshop-none-clear",
                ButtonVariant::Neutral,
                Action::WorkshopClear { chip: None },
            ));
        }
        return Some(state);
    }
    None
}

fn picture_el(s: &App, p: Option<&Picture>, w: f32, h: f32, fit: SurfaceFit) -> Option<El> {
    let pixels = match p? {
        Picture::Painted(px) => px.clone(),
        Picture::File(path) => {
            let want = match fit {
                SurfaceFit::Fit => crate::images::HERO,
                _ => crate::images::Want::Fill((w * 2.0) as u32, (h * 2.0) as u32),
            };
            s.images.get(path, want)?
        }
    };
    Some(
        el().w(w)
            .h(h)
            .radius(6.0)
            .clip_rounded(6.0)
            .pixels_fit(&pixels, fit),
    )
}

/// A card's picture that hasn't come yet: the control colour with a faint picture glyph, the
/// look of a picture on its way.
fn picture_loading(w: f32, h: f32, k: &Kit) -> El {
    el().w(w)
        .h(h)
        .radius(6.0)
        .fill(surfaces().ctl)
        .center()
        .role("img")
        .label(tr("Loading the preview"))
        .child(icon(&lucide::IMAGE, 20.0).color(k.c.icon_faint))
}

/// A card whose item has no picture (most collections), or whose picture couldn't be fetched:
/// sunk into the card with a thin rim, a crossed-out picture and "No preview", so it reads as
/// none rather than as one still loading. Never initials.
fn no_picture(w: f32, h: f32, k: &Kit) -> El {
    col()
        .w(w)
        .h(h)
        .radius(6.0)
        .fill(k.c.hover)
        .border(1.0, k.c.border_weak)
        .center()
        .gap(6.0)
        .role("img")
        .label(tr("No preview"))
        .child(icon(&lucide::IMAGE_OFF, 18.0).color(k.c.icon_faint))
        .child(
            text(tr("No preview"))
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint),
        )
}

fn standing_badge(st: Standing, k: &Kit) -> Option<El> {
    match st {
        Standing::Installed => Some(
            Badge::new(tr("Installed"))
                .variant(BadgeVariant::Success)
                .build(k),
        ),
        Standing::Queued => Some(
            Badge::new(tr("Queued"))
                .variant(BadgeVariant::Accent)
                .build(k),
        ),
        Standing::New => None,
    }
}

fn stars(on: &[bool], k: &Kit) -> Option<El> {
    (!on.is_empty()).then(|| {
        let filled = on.iter().filter(|o| **o).count();
        on.iter().fold(
            row()
                .gap(1.0)
                .role("img")
                .label(tr!("{} of 5 stars", filled)),
            |r, lit| {
                let glyph = if *lit {
                    &rune_kit::glyphs::STAR_FILLED
                } else {
                    &rune_kit::glyphs::STAR
                };
                r.child(icon(glyph, 11.0).color(if *lit { k.c.warning.fg } else { k.c.icon_faint }))
            },
        )
    })
}

fn card(s: &App, r: &Row, each: f32, k: &Kit) -> El {
    let w = &s.workshop;
    let inner = each - 16.0;
    let ph = (inner * 9.0 / 16.0).round();
    let picture = picture_el(s, w.picture(&r.id), inner, ph, SurfaceFit::Fill)
        .unwrap_or_else(|| match w.picture_missing(&r.id) {
            true => no_picture(inner, ph, k),
            false => picture_loading(inner, ph, k),
        })
        .key(format!("workshop-card-picture-{}", r.id));
    let selected = w.selected.as_deref() == Some(r.id.as_str());
    let st = standing(s, &r.id);
    let id = r.id.clone();
    let add_id = r.id.clone();
    let star_row = w.stars.get(&r.id).and_then(|on| stars(on, k));
    let action = match st {
        Standing::New => Some(
            Button::new(tr("Add"))
                .icon(&lucide::PLUS)
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::WorkshopAdd {
                            id: Some(add_id.clone()),
                            with_requirements: false,
                        },
                    )
                })
                .build(k)
                .key(format!("workshop-card-add-{}", r.id))
                .help(tr("Queue it on Downloads")),
        ),
        _ => standing_badge(st, k),
    };
    let mut c = col()
        .key(format!("workshop-card-{}", r.id))
        .role("button")
        .label(r.title.clone())
        .a11y_selected(selected)
        .focusable(true)
        .w(each)
        .padding(8.0)
        .gap(6.0)
        .radius(8.0)
        .fill(surfaces().panel)
        .border(
            if selected { 2.0 } else { 1.0 },
            if selected {
                k.c.border_focus
            } else {
                k.c.border_weak
            },
        )
        .hover(k.c.hover)
        .child(picture)
        .child(
            col()
                .w_full()
                .gap(1.0)
                .child(
                    text(r.title.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong)
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(match &r.author {
                        Some(a) => tr!("by {}", a),
                        None => r
                            .version_for(&w.asked.picked.include_tags)
                            .map_or(String::new(), |v| tr!("for {}", v)),
                    })
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .w_full()
                    .truncate(),
                ),
        )
        .child(
            row()
                .w_full()
                .h(24.0)
                .gap(6.0)
                .center_y()
                .children(star_row)
                .child(el().grow(1.0))
                .children(action),
        )
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::WorkshopSelect {
                    id: Some(id.clone()),
                },
            )
        });
    if selected {
        c = c.fill(k.c.bg_accent.alpha(0.08));
    }
    c
}

fn load_more(s: &App, k: &Kit) -> El {
    let w = &s.workshop;
    col()
        .w_full()
        .center()
        .gap(4.0)
        .children(w.page_problem.as_ref().map(|why| {
            text(tr!("Couldn't load more results: {}", why))
                .font(k.ty.small)
                .color(k.c.danger.fg)
                .truncate()
        }))
        .child(
            Button::new(if w.searching {
                tr("Loading…")
            } else {
                tr("Load more")
            })
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .disabled(w.searching)
            .on_press(|s: &mut App| act(s, Action::WorkshopMore))
            .build(k)
            .key("workshop-more"),
        )
}

fn grid(s: &App, c: &Cut, visible: Vec<usize>, k: &Kit) -> El {
    let w = &s.workshop;
    let across = c.across;
    let card_width = c.card;
    let card_height =
        ((card_width - 16.0) * 9.0 / 16.0).round() + 54.0 + 38.0 * s.settings.prefs.text_scale;
    let line_height = card_height + GAP;
    let lines = visible.len().div_ceil(across);
    let has_more = w.more;
    let kit = k.clone();
    let visible: Rc<[usize]> = visible.into();
    let rendered = visible.clone();
    let list = col()
        .key("workshop-lines")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((
            &rendered,
            w.revision,
            &w.selected,
            w.searching,
            has_more,
            card_width.to_bits(),
            s.downloads.revision,
            s.mods.revision(),
            s.settings.prefs.language.as_deref(),
            s.settings.prefs.text_scale.to_bits(),
        ))
        .virtual_rows(
            lines + usize::from(has_more),
            line_height,
            |_: &App, n| Cow::Owned(format!("workshop-line-{n}")),
            move |s: &App, n| {
                if n == lines {
                    return load_more(s, &kit);
                }
                let start = n * across;
                rendered[start..(start + across).min(rendered.len())]
                    .iter()
                    .fold(row().gap(GAP).h(line_height), |line, &index| {
                        line.child(
                            card(s, &s.workshop.rows[index], card_width, &kit).h(card_height),
                        )
                    })
            },
        )
        .on_visible_rows(move |s: &mut App, range| {
            let start = (range.start * across).min(visible.len());
            let end = (range.end * across).min(visible.len());
            crate::workshop::fetch_pictures_for(s, visible[start..end].iter().copied());
            if s.workshop.can_load_more()
                && s.workshop.page_problem.is_none()
                && range.end.saturating_add(range.len()) >= lines
            {
                act(s, Action::WorkshopMore);
                return true;
            }
            false
        });
    col()
        .key("workshop-grid")
        .role("list")
        .label(tr("Workshop results"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar(k)
}

fn details(s: &App, c: &Cut, k: &Kit) -> El {
    let w = &s.workshop;
    let column_w = if c.results { DETAILS } else { 0.0 };
    let inner = (if c.results {
        DETAILS
    } else {
        (width(s) - PAD * 2.0 - if c.side { SIDE + GAP } else { 0.0 }).min(720.0)
    }) - 28.0
        - 12.0;
    let top = row()
        .key("workshop-details-top")
        .w_full()
        .h(36.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            text(if w.opening {
                tr("Opening…")
            } else {
                tr("Details")
            })
            .font(k.ty.small_medium)
            .color(k.c.text_muted)
            .grow(1.0),
        )
        .child(
            IconButton::new(&super::icons::CLOSE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("Close the details"))
                .on_press(|s: &mut App| act(s, Action::WorkshopSelect { id: None }))
                .build(k)
                .key("workshop-details-close"),
        );
    let content = match &w.shown {
        Some(shown) => about(s, shown, inner, k),
        None => col()
            .w_full()
            .padding(24.0)
            .center()
            .child(text(tr("Opening…")).font(k.ty.ui).color(k.c.text_muted)),
    };
    let mut d = col()
        .key("workshop-details")
        .h_full()
        .min_h(0.0)
        .radius(8.0)
        .fill(surfaces().panel)
        .border(1.0, k.c.border_weak)
        .child(top)
        .child(
            col()
                .key("workshop-details-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(content)
                .scroll_bar(k),
        );
    d = match column_w > 0.0 {
        true => d.w(column_w),
        false => d.grow(1.0).min_w(0.0),
    };
    d
}

fn small_button(
    label: &str,
    key: &str,
    glyph: Option<&'static rune::Icon>,
    variant: ButtonVariant,
    action: Action,
    help: &str,
    k: &Kit,
) -> El {
    let mut b = Button::new(label.to_owned())
        .variant(variant)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| act(s, action.clone()));
    if let Some(g) = glyph {
        b = b.icon(g);
    }
    b.build(k).key(key.to_owned()).help(help.to_owned())
}

/// Where screenshot `n` of the details column is among the viewer's pictures: after the
/// preview, when the item has one.
fn gallery_index(w: &crate::workshop::Workshop, shown: &Shown, n: usize) -> usize {
    let at = w
        .shot_urls
        .get(n)
        .and_then(|url| shown.screenshot_urls.iter().position(|u| u == url))
        .unwrap_or(n);
    let preview = !shown.preview_url.is_empty() || w.is_made_up();
    at + usize::from(preview)
}

fn section(title: &str, k: &Kit) -> El {
    text(title.to_owned())
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
}

fn about(s: &App, shown: &Shown, inner: f32, k: &Kit) -> El {
    let w = &s.workshop;
    let st = standing(s, &shown.id);
    let needs = !shown.requires.is_empty();
    let hero = picture_el(
        s,
        w.hero.as_ref(),
        inner,
        (inner * 9.0 / 16.0).round(),
        SurfaceFit::Fit,
    )
    .map(|p| {
        p.key("workshop-hero")
            .role("button")
            .label(tr!("{} preview: show it large", shown.title))
            .focusable(true)
            .help(tr("Show its pictures large"))
            .on_press(|s: &mut App| {
                act(
                    s,
                    Action::GalleryOpen {
                        source: crate::gallery::Source::Workshop,
                        index: 0,
                        name: None,
                    },
                )
            })
    });
    let mut badges = row().w_full().gap(6.0).flex_wrap();
    if let Some(b) = standing_badge(st, k) {
        badges = badges.child(b);
    }
    if shown.banned {
        badges = badges.child(
            Badge::new(tr("Banned"))
                .variant(BadgeVariant::Danger)
                .build(k),
        );
    }
    if shown.collection {
        badges = badges.child(
            Badge::new(tr("Collection"))
                .variant(BadgeVariant::Neutral)
                .build(k),
        );
    }
    for v in &shown.versions {
        badges = badges.child(
            Badge::new(v.clone())
                .variant(BadgeVariant::Neutral)
                .build(k),
        );
    }
    let id = shown.id.clone();
    let mut actions = row()
        .key("workshop-details-actions")
        .w_full()
        .gap(6.0)
        .flex_wrap();
    if st == Standing::New {
        if needs {
            actions = actions.child(small_button(
                tr("Add with requirements"),
                "workshop-add-all",
                Some(&lucide::PLUS),
                ButtonVariant::Submit,
                Action::WorkshopAdd {
                    id: Some(id.clone()),
                    with_requirements: true,
                },
                tr("Queue it on Downloads with what it requires that isn't installed"),
                k,
            ));
        }
        actions = actions.child(small_button(
            tr("Add"),
            "workshop-add",
            Some(&lucide::PLUS),
            if needs {
                ButtonVariant::Neutral
            } else {
                ButtonVariant::Submit
            },
            Action::WorkshopAdd {
                id: Some(id.clone()),
                with_requirements: false,
            },
            tr("Queue it on Downloads"),
            k,
        ));
    }
    actions = actions
        .child(small_button(
            if s.settings.prefs.workshop_watched.contains_key(&id) {
                tr("Stop watching")
            } else {
                tr("Watch updates")
            },
            "workshop-watch",
            None,
            ButtonVariant::GhostMuted,
            Action::WorkshopWatch {
                id: Some(id.clone()),
            },
            tr("Toggle update notifications for this mod"),
            k,
        ))
        .child(small_button(
            tr("Workshop page"),
            "workshop-page",
            Some(&lucide::EXTERNAL),
            ButtonVariant::GhostMuted,
            Action::WorkshopOpenPage {
                id: Some(id.clone()),
                change_notes: false,
            },
            tr("Open its page on the Steam Workshop"),
            k,
        ))
        .child(small_button(
            tr("Change notes"),
            "workshop-notes",
            None,
            ButtonVariant::GhostMuted,
            Action::WorkshopOpenPage {
                id: Some(id.clone()),
                change_notes: true,
            },
            tr("Its change notes on the Workshop"),
            k,
        ));
    let mut related = row()
        .key("workshop-details-related")
        .w_full()
        .gap(6.0)
        .flex_wrap();
    let rel = |label: &str, key: &str, which: Related, help: &str| {
        small_button(
            label,
            key,
            None,
            ButtonVariant::GhostMuted,
            Action::WorkshopRelated {
                which,
                id: Some(id.clone()),
            },
            help,
            k,
        )
    };
    if shown.collection {
        related = related.child(rel(
            tr("Items in it"),
            "workshop-in-collection",
            Related::Collection,
            tr("The items this collection holds"),
        ));
    } else {
        related = related
            .child(rel(
                tr("Requires"),
                "workshop-requires",
                Related::Requires,
                tr("The mods this one needs"),
            ))
            .child(rel(
                tr("Needed by"),
                "workshop-needed-by",
                Related::NeededBy,
                tr("The mods that need this one"),
            ));
    }
    if shown.author.is_some() || w.key_mode() {
        related = related.child(rel(
            tr("Same author"),
            "workshop-same-author",
            Related::SameAuthor,
            tr("More by whoever made it"),
        ));
    }
    let shots = (!w.shots.is_empty()).then(|| {
        let each = ((inner - 12.0) / 3.0).floor();
        w.shots.iter().enumerate().fold(
            row().key("workshop-shots").w_full().gap(6.0).flex_wrap(),
            |r, (n, p)| {
                r.children(
                    picture_el(
                        s,
                        Some(p),
                        each,
                        (each * 9.0 / 16.0).round(),
                        SurfaceFit::Fill,
                    )
                    .map(|e| {
                        let at = gallery_index(w, shown, n);
                        e.key(format!("workshop-shot-{n}"))
                            .role("button")
                            .label(tr!("Screenshot {}: show it large", n + 1))
                            .focusable(true)
                            .on_press(move |s: &mut App| {
                                act(
                                    s,
                                    Action::GalleryOpen {
                                        source: crate::gallery::Source::Workshop,
                                        index: at,
                                        name: None,
                                    },
                                )
                            })
                    }),
                )
            },
        )
    });
    let description = (!shown.description_text.is_empty()).then(|| {
        let preview = shown.description_preview();
        let expanded = w.description_expanded;
        let content = match (expanded, preview) {
            (false, Some(preview)) => format!("{preview}…"),
            _ => shown.description_text.clone(),
        };
        col()
            .key("workshop-description")
            .w_full()
            .gap(8.0)
            .child(section(&upper("Description"), k))
            .child(
                text(content)
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .w_full()
                    .wrap(),
            )
            .children(preview.map(|_| {
                Button::new(if expanded {
                    tr("Show less")
                } else {
                    tr("Show more")
                })
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::WorkshopDescription { expanded: None }))
                .build(k)
                .key("workshop-description-toggle")
            }))
    });
    let requires = needs.then(|| {
        col()
            .key("workshop-requires-list")
            .w_full()
            .gap(4.0)
            .child(section(&upper("Requires"), k))
            .children(shown.requires.iter().map(|need| {
                let st = standing(s, &need.id);
                let nid = need.id.clone();
                let open = need.id.clone();
                row()
                    .key(format!("workshop-need-{}", need.id))
                    .w_full()
                    .h(28.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        row()
                            .role("link")
                            .label(tr!("Open {}", need.title))
                            .focusable(true)
                            .grow(1.0)
                            .min_w(0.0)
                            .child(
                                text(need.title.clone())
                                    .font(k.ty.small)
                                    .color(k.c.text_accent)
                                    .truncate(),
                            )
                            .on_press(move |s: &mut App| {
                                act(
                                    s,
                                    Action::WorkshopSelect {
                                        id: Some(open.clone()),
                                    },
                                )
                            }),
                    )
                    .children(match st {
                        Standing::New => Some(small_button(
                            tr("Add"),
                            &format!("workshop-need-add-{nid}"),
                            Some(&lucide::PLUS),
                            ButtonVariant::GhostMuted,
                            Action::WorkshopAdd {
                                id: Some(nid.clone()),
                                with_requirements: false,
                            },
                            tr("Queue it on Downloads"),
                            k,
                        )),
                        _ => standing_badge(st, k),
                    })
            }))
    });
    let facts = (!shown.stats.is_empty() || shown.has_facts()).then(|| {
        let mut f = col()
            .key("workshop-facts")
            .w_full()
            .gap(3.0)
            .child(section(&upper("Details"), k));
        for (label, value) in &shown.stats {
            f = f.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(
                        text(tr(label))
                            .font(k.ty.small)
                            .color(k.c.text_muted)
                            .grow(1.0),
                    )
                    .child(text(value.clone()).font(k.ty.small).color(k.c.text_base)),
            );
        }
        f.children(
            shown
                .facts()
                .map(|t| text(t).font(k.ty.small).color(k.c.text_muted)),
        )
    });
    let dlc = (!shown.dlc.is_empty()).then(|| {
        col()
            .key("workshop-dlc")
            .w_full()
            .gap(6.0)
            .child(section(&upper("Needs the expansion"), k))
            .child(
                shown
                    .dlc
                    .iter()
                    .fold(row().gap(6.0).flex_wrap(), |r, name| {
                        r.child(
                            Badge::new(name.clone())
                                .variant(BadgeVariant::Warning)
                                .build(k),
                        )
                    }),
            )
    });
    col()
        .key("workshop-about")
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .children(hero)
        .child(
            col()
                .gap(2.0)
                .w_full()
                .child(
                    text(shown.title.clone())
                        .key("workshop-title")
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong)
                        .wrap(),
                )
                .children(shown.author.as_ref().map(|a| {
                    text(tr!("by {}", a))
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .wrap()
                }))
                .children(stars(&shown.stars, k)),
        )
        .child(badges)
        .child(actions)
        .child(related)
        .children(shown.problem.as_ref().map(|p| {
            text(tr!("Steam couldn't be asked: {}", p))
                .key("workshop-details-problem")
                .font(k.ty.small)
                .color(k.c.danger.fg)
                .wrap()
        }))
        .children(shots)
        .children(requires)
        .children(
            shown
                .unknown_said()
                .map(|u| text(u).font(k.ty.small).color(k.c.warning.fg).wrap()),
        )
        .children(dlc)
        .children(description)
        .children(facts)
}
