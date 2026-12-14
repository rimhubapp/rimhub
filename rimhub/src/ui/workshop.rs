//! The Workshop in Atlas (`design/Atlas.md`, view contract 2): the search and the saved searches
//! above a responsive grid of 16:9 covers (or a dense list), the filters at the left of a wide
//! window, and the opened item in an inspector beside the results. A narrow window puts the
//! filters and the inspector into views of their own, each with a Back.
//!
//! The logic is in `crate::workshop`; this only builds actions. Results come a page at a time as
//! virtual rows sized from the room the page has, less the docked panes.

use crate::language::tr;
use crate::tr;
use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use rune::{El, GrowthSpec, KeyEvent, ScrollSpec, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Menu, MenuItem, ScrollBar, TextInput};

use super::atlas::{self, Kind, Tone};
use super::{act, cards, lucide, menus, surfaces};
use crate::app::{Action, App};
use crate::layout::Screen;
use crate::workshop::{Facet, Mode, Origin, Reading, Related, Shown, Standing, Switch, standing};

const PAD: f32 = 16.0;
const GAP: f32 = 16.0;
/// The filters' column beside the results on a wide window.
const FILTERS: f32 = 240.0;
/// The inspector's column beside the results.
const INSPECTOR: f32 = 360.0;
/// Inside the inspector's own padding.
const INSPECT_PAD: f32 = 16.0;
/// From this width the filters sit beside the results; below it they're a view of their own.
const WIDE: f32 = 1100.0;
/// The grid's scroll bar gutter.
const SCROLL: f32 = 12.0;
/// Saved searches the store keeps; `WorkshopBookmark` refuses one more.
const SAVED: usize = 12;
/// A card's width is kept within these, the columns made from the room that's left.
const CARD_LEAST: f32 = 220.0;
const CARD_MOST: f32 = 310.0;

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
    WIDTH.with(Cell::get) - super::atlas::rail_width(s)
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

/// Whether the filters sit beside the results at this width.
fn docked_filters(s: &App) -> bool {
    atlas::content_width(s) >= WIDE
}

/// How the screen is cut at this width: which parts show, and how the results are gridded.
struct Cut {
    /// The filters beside the results.
    filters_docked: bool,
    /// The filters in place of the results (a narrow window, filters open).
    filters_view: bool,
    /// The results are shown.
    results: bool,
    /// The inspector beside the results.
    inspector_docked: bool,
    /// The inspector in place of the results (a narrow window).
    inspector_view: bool,
    /// Cards across a line, and each card's width.
    across: usize,
    card: f32,
    /// The results as a dense list rather than cards.
    dense: bool,
}

fn cut(s: &App) -> Cut {
    let w = &s.workshop;
    let room = atlas::content_width(s);
    let narrow = atlas::narrow(s);
    let filters_docked = docked_filters(s);
    let filters_view = !filters_docked && w.filters_open;
    let opened = w.selected.is_some() && !filters_view;
    let inspector_docked = opened && !narrow;
    let inspector_view = opened && narrow;
    // The room the grid has: the page less its gutters, the scroll bar, and any docked pane.
    let mut room = room - atlas::gutter(s) * 2.0 - SCROLL;
    if filters_docked {
        room -= FILTERS + GAP;
    }
    if inspector_docked {
        room -= INSPECTOR + GAP;
    }
    let room = room.max(1.0);
    let across = (((room + GAP) / (CARD_LEAST + GAP)).floor() as usize).max(1);
    let card = ((room - GAP * ((across - 1) as f32)) / across as f32)
        .min(CARD_MOST)
        .floor();
    Cut {
        filters_docked,
        filters_view,
        results: !filters_view && !inspector_view,
        inspector_docked,
        inspector_view,
        across,
        card,
        dense: w.dense,
    }
}

pub fn body(s: &App, k: &Kit) -> El {
    if let Mode::Off(why) = &s.workshop.mode {
        return atlas::page("workshop")
            .child(atlas::header(
                s,
                "workshop",
                tr("Workshop"),
                None,
                Vec::new(),
            ))
            .child(atlas::empty(
                "workshop-off",
                &lucide::LIBRARY,
                tr(why),
                tr("Open RimHub's window to search the Workshop."),
                None,
            ));
    }
    let c = cut(s);
    let main = row()
        .key("workshop-main")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(atlas::gutter(s))
        .pb(PAD)
        .gap(GAP)
        .children(c.filters_docked.then(|| side(s, &c, k)))
        .children(c.filters_view.then(|| side(s, &c, k)))
        .children(c.results.then(|| results(s, &c, k)))
        .children((c.inspector_docked || c.inspector_view).then(|| details(s, &c, k)));
    atlas::page("workshop")
        .child(header(s))
        .child(search(s, k))
        .children(pinned(s))
        .child(main)
}

fn header(s: &App) -> El {
    let queued = s.downloads.count(|st| !st.finished());
    let downloads = atlas::button(
        "workshop-downloads",
        match queued {
            0 => tr("Downloads").to_owned(),
            n => tr!("Downloads · {}", n),
        },
        Kind::Secondary,
        Some(&lucide::DOWNLOAD),
    )
    .on_press(|s: &mut App| {
        act(
            s,
            Action::Screen {
                screen: Screen::Downloads,
            },
        );
        act(
            s,
            Action::DownloadsSection {
                section: crate::downloads::Section::Queue,
            },
        );
    })
    .help(tr(
        "The Downloads queue: what's added here waits there for Download",
    ));
    atlas::header(
        s,
        "workshop",
        tr("Workshop"),
        Some(subtitle(s)),
        vec![downloads],
    )
}

/// Where the results come from, and how fresh the local copy is.
fn subtitle(s: &App) -> String {
    match s.workshop.origin() {
        Origin::MadeUp => tr("Made-up items, for made-up mods").to_owned(),
        Origin::Steam => tr("Live search on Steam, with your key").to_owned(),
        Origin::Database => match cached(s) {
            Some(age) => tr!("Local database · cached {}", age),
            None => tr("Local database").to_owned(),
        },
        Origin::Nothing => tr("Nothing to search yet").to_owned(),
        Origin::Off => tr("Searching is off here").to_owned(),
    }
}

/// How long ago the local database was made: the age of the offline copy.
fn cached(s: &App) -> Option<String> {
    let db = s.workshop.database.as_ref()?;
    let ago = rimstack_core::base::elapsed::ago(crate::saves::now().saturating_sub(db.at));
    Some(crate::language::put(&ago))
}

fn search(s: &App, k: &Kit) -> El {
    let w = &s.workshop;
    let mut query = TextInput::new(&w.query)
        .placeholder(tr(
            "Search, or w: id  t: tag  d: expansion  m: needs a mod  a: author  or a link",
        ))
        .label(tr("Search the Workshop"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .height(atlas::control_height())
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
    let field = query.build(k).key("workshop-query").grow(1.0).min_w(160.0);
    let open = w.filters_open;
    let filters = (!docked_filters(s)).then(|| {
        atlas::chip("workshop-filters-toggle", tr("Filters"), open)
            .on_press(move |s: &mut App| act(s, Action::WorkshopFilters { open: !open }))
            .help(tr("Show or hide the filters"))
    });
    let search = atlas::when(
        atlas::button(
            "workshop-search",
            tr("Search"),
            Kind::Secondary,
            Some(&lucide::SEARCH),
        ),
        w.source().is_some(),
        |s: &mut App| act(s, Action::WorkshopSearch { text: None }),
    )
    .help(tr("Search the Workshop"));
    row()
        .key("workshop-search-row")
        .w_full()
        .px(atlas::gutter(s))
        .pb(12.0)
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(field)
        .children(filters)
        .child(search)
        .child(save_search(s))
}

/// Save search: keeps the current search and its filters, up to `SAVED`. At the limit it is
/// disabled, and says why.
fn save_search(s: &App) -> El {
    let w = &s.workshop;
    let full = s.settings.prefs.workshop_searches.len() >= SAVED;
    let saveable = !w.query.text.trim().is_empty() && !full;
    atlas::when(
        atlas::button(
            "workshop-bookmark",
            tr("Save search"),
            Kind::Quiet,
            Some(&lucide::SAVE),
        ),
        saveable,
        |s: &mut App| act(s, Action::WorkshopBookmark),
    )
    .help(if full {
        tr("Remove a saved search first")
    } else {
        tr("Keep this search and its filters")
    })
}

/// The saved searches, pinned above the results once there are any: each recalls its search and
/// filters, and has its own remove.
fn pinned(s: &App) -> Option<El> {
    let w = &s.workshop;
    let saved = &s.settings.prefs.workshop_searches;
    if saved.is_empty() {
        return None;
    }
    let mut r = row()
        .key("workshop-pinned")
        .w_full()
        .px(atlas::gutter(s))
        .pb(12.0)
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(atlas::label(tr("Saved searches")));
    for (at, item) in saved.iter().take(SAVED).enumerate() {
        let on = item.text == w.query.text;
        r = r.child(
            row()
                .gap(2.0)
                .center_y()
                .child(
                    atlas::chip(
                        &format!("workshop-recall-{at}"),
                        crate::logs::cut(&item.text, 24),
                        on,
                    )
                    .on_press(move |s: &mut App| act(s, Action::WorkshopRecall { at }))
                    .help(item.text.clone()),
                )
                .child(
                    atlas::icon_button(
                        &format!("workshop-forget-{at}"),
                        &lucide::X,
                        tr!("Remove {}", item.text),
                    )
                    .on_press(move |s: &mut App| act(s, Action::WorkshopForget { at })),
                ),
        );
    }
    Some(r.child(atlas::meta(tr!("{} of {} saved", saved.len(), SAVED))))
}

/// A related list in place of the results: what it is, and the way back.
fn banner(s: &App, k: &Kit) -> Option<El> {
    let (which, _, name) = s.workshop.related.as_ref()?;
    Some(
        row()
            .key("workshop-related")
            .w_full()
            .px(12.0)
            .py(8.0)
            .gap(10.0)
            .center_y()
            .flex_wrap()
            .border_sides([0.0, 0.0, 0.0, 2.0], atlas::t().accent)
            .child(
                text(which.said(name))
                    .font(k.ty.small_medium)
                    .color(atlas::t().ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                atlas::button(
                    "workshop-back",
                    tr("Back to results"),
                    Kind::Quiet,
                    Some(&lucide::ARROW_LEFT),
                )
                .on_press(|s: &mut App| act(s, Action::WorkshopBack)),
            ),
    )
}

/// A group label in the filters: short, capitals, quiet.
fn heading(t: &str) -> El {
    atlas::label(t).pt(14.0).pb(2.0)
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
        .min_h(28.0)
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

/// The filters: the switches, the tags, the game versions, the expansions, and where results
/// come from. Beside the results on a wide window; a view of its own on a narrow one.
fn side(s: &App, c: &Cut, k: &Kit) -> El {
    let w = &s.workshop;
    let bar = &w.sidebar;
    let mut body = col()
        .key("workshop-side-body")
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(4.0)
        .children(c.filters_view.then(|| {
            atlas::button(
                "workshop-filters-back",
                tr("Back to results"),
                Kind::Quiet,
                Some(&lucide::ARROW_LEFT),
            )
            .on_press(|s: &mut App| act(s, Action::WorkshopFilters { open: false }))
        }))
        .child(heading(tr("Filters")))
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
        .child(atlas::divider().mt(12.0))
        .child(heading(tr("TYPE")))
        .children(bar.types.iter().map(|f| facet(f, false, k)));
    if !bar.versions.is_empty() {
        body = body
            .child(heading(tr("GAME VERSION")))
            .children(bar.versions.iter().map(|f| facet(f, false, k)));
    }
    if !bar.dlc.is_empty() {
        body = body
            .child(heading(tr("NEEDS EXPANSION")))
            .children(bar.dlc.iter().map(|f| facet(f, true, k)));
    }
    body = body.child(source_section(s, k));
    let side = col()
        .key("workshop-side")
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(body)
        .scroll_bar(k);
    match c.filters_docked {
        true => side
            .w(FILTERS)
            .border_sides([0.0, 1.0, 0.0, 0.0], atlas::t().line),
        false => side.grow(1.0).min_w(0.0),
    }
}

/// Where results come from, and the key: Steam with a key, or the database.
fn source_section(s: &App, k: &Kit) -> El {
    let w = &s.workshop;
    let mut sec = col()
        .key("workshop-source")
        .w_full()
        .gap(8.0)
        .child(heading(tr("SOURCE")));
    let line = |said: String| {
        text(said)
            .font(k.ty.text_xsmall)
            .color(k.c.text_muted)
            .wrap()
    };
    match w.origin() {
        Origin::Database => {
            sec = sec.child(
                line(tr("Local results may be out of date. Refresh to check for changes.").into())
                    .key("workshop-local-note"),
            )
        }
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
                atlas::when(
                    atlas::button(
                        "workshop-database-again",
                        if w.downloading {
                            tr("Downloading…")
                        } else {
                            tr("Download again")
                        },
                        Kind::Secondary,
                        None,
                    ),
                    !w.downloading,
                    |s: &mut App| act(s, Action::WorkshopDatabaseDownload),
                )
                .help(tr(
                    "Download the Workshop database again, for what's new since",
                )),
            );
        }
    }
    if w.key_mode() {
        return sec.child(
            atlas::button(
                "workshop-key-forget",
                tr("Forget the key"),
                Kind::Secondary,
                None,
            )
            .on_press(|s: &mut App| act(s, Action::WorkshopKeyForget))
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
            atlas::when(
                atlas::button(
                    "workshop-key-keep",
                    if w.key.checking {
                        tr("Checking…")
                    } else {
                        tr("Keep the key")
                    },
                    Kind::Secondary,
                    None,
                ),
                !(w.key.checking || w.key_input.text.trim().is_empty()),
                |s: &mut App| act(s, Action::WorkshopKeyKeep { key: None }),
            )
            .help(tr("Check the key with Steam, then keep it")),
        );
    if let Some(note) = &w.key.note {
        sec = sec.child(
            text(note.clone())
                .key("workshop-key-note")
                .font(k.ty.text_xsmall)
                .color(atlas::t().error)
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
    .control_size(ControlSize::Large)
    .disabled(checking || !typed || off.is_some())
    .on_press(|s: &mut App| act(s, Action::WorkshopKeyKeep { key: None }))
    .build(k)
    .key("settings-steam-key-keep")
    .help(tr("Check the key with Steam, then keep it"));
    let forget = held.then(|| {
        Button::new(tr("Forget the key"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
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

/// The results: the notices, the results bar, the filters in use, and the grid, list or the
/// state that stands in for them.
fn results(s: &App, c: &Cut, k: &Kit) -> El {
    let w = &s.workshop;
    let visible: Vec<usize> = crate::workshop::visible_rows(s)
        .map(|(index, _)| index)
        .collect();
    let area = match empty_results(s, visible.is_empty(), k) {
        Some(state) => col()
            .key("workshop-area")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(state),
        None => grid(s, c, visible, k),
    };
    col()
        .key("workshop-results")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .children(banner(s, k))
        .children(w.notice.as_ref().map(|n| {
            text(n.clone())
                .key("workshop-notice")
                .font(k.ty.small)
                .color(atlas::t().warn)
                .wrap()
        }))
        .children((w.searched && w.problem.is_none()).then(|| results_bar(s, c, k)))
        .children(w.watch_notice.as_ref().map(|notice| {
            text(notice.clone())
                .key("workshop-watch-notice")
                .font(k.ty.small)
                .color(atlas::t().ink)
                .wrap()
        }))
        .children(chips(s, k))
        .child(area)
}

/// How many, the sort, the view and the source's collections, and that a search runs.
fn results_bar(s: &App, c: &Cut, k: &Kit) -> El {
    let w = &s.workshop;
    let found = match &w.related {
        Some(_) => crate::tr_n!(w.rows.len(), "{} item", "{} items"),
        None => w.sidebar.found(),
    };
    // Always there over a search's results, as in RimStack, even when the source offers one
    // sort: the order in use is worth seeing. A related list keeps its source's order.
    let offers = w.sort_offers();
    let sort = (w.related.is_none() && !offers.is_empty()).then(|| {
        let button = atlas::button(
            "workshop-sort",
            tr(w.sort_label()),
            Kind::Quiet,
            Some(&lucide::SORT),
        )
        .on_press(|s: &mut App| menus::toggle(s, menus::WORKSHOP_SORT))
        .help(tr("Sort the results"));
        menus::trigger(s, menus::WORKSHOP_SORT, button, k)
    });
    let keyed = w.key_mode() && w.related.is_none();
    let collections = keyed.then(|| {
        let on = w.asked.collections;
        rune_kit::SegmentedControl::new(&[tr("Items"), tr("Collections")], Some(usize::from(on)))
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
            .key("workshop-collections")
    });
    let dense = c.dense;
    let view = atlas::tabs(
        "workshop-view",
        tr("Results view"),
        vec![
            atlas::tab("workshop-view-grid", tr("Grid"), !dense).on_press(|s: &mut App| {
                act(
                    s,
                    Action::WorkshopSwitch {
                        switch: Switch::Dense,
                        on: Some(false),
                    },
                )
            }),
            atlas::tab("workshop-view-list", tr("List"), dense).on_press(|s: &mut App| {
                act(
                    s,
                    Action::WorkshopSwitch {
                        switch: Switch::Dense,
                        on: Some(true),
                    },
                )
            }),
        ],
    );
    row()
        .key("workshop-results-bar")
        .w_full()
        .min_h(atlas::control_height())
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(
            text(found)
                .key("workshop-found")
                .font(k.ty.small_medium)
                .color(atlas::t().ink)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .children(
            (w.origin() == Origin::Database)
                .then(|| atlas::meta(tr("Local database")).key("workshop-local")),
        )
        .children(
            w.searching
                .then(|| atlas::status("workshop-searching-note", Tone::Accent, tr("Searching…"))),
        )
        .child(el().grow(1.0))
        .child(view)
        .children(collections)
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

/// The filters in use, each a pressed chip that clears it; and Clear filters beside two or more.
fn chips(s: &App, _: &Kit) -> Option<El> {
    let w = &s.workshop;
    let bar = &w.sidebar;
    if bar.chips.is_empty() || !w.searched {
        return None;
    }
    let mut r = row()
        .key("workshop-chips")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .center_y();
    for ch in &bar.chips {
        let label = if ch.exclude {
            tr!("Not {}", tr(&ch.label))
        } else {
            tr(&ch.label).to_owned()
        };
        let id = ch.id.clone();
        r = r.child(
            atlas::chip(
                &format!("workshop-chip-{}", slug(&ch.id)),
                label.clone(),
                true,
            )
            .help(tr!("Remove the filter {}", label))
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::WorkshopClear {
                        chip: Some(id.clone()),
                    },
                )
            }),
        );
    }
    if bar.chips.len() > 1 {
        r = r.child(
            atlas::button(
                "workshop-clear-filters",
                tr("Clear filters"),
                Kind::Quiet,
                None,
            )
            .on_press(|s: &mut App| act(s, Action::WorkshopClear { chip: None })),
        );
    }
    Some(r)
}

/// What the results area says when it has no cards to show, with what to do next.
fn empty_results(s: &App, no_visible_rows: bool, k: &Kit) -> Option<El> {
    let w = &s.workshop;
    if w.source().is_none() {
        return Some(match w.reading {
            Reading::Missing => {
                let download = atlas::when(
                    atlas::button(
                        "workshop-database-download",
                        if w.downloading {
                            tr("Downloading…")
                        } else {
                            tr("Download the Workshop database")
                        },
                        Kind::Primary,
                        Some(&lucide::DOWNLOAD),
                    ),
                    !w.downloading,
                    |s: &mut App| act(s, Action::WorkshopDatabaseDownload),
                );
                let problem = w.database_problem.as_ref().map(|why| {
                    text(why.clone())
                        .key("workshop-database-problem")
                        .font(k.ty.small)
                        .color(atlas::t().error)
                        .align(rune::Align::Center)
                        .wrap()
                });
                atlas::empty(
                    "workshop-no-database",
                    &lucide::DOWNLOAD,
                    tr("The Workshop database isn't downloaded"),
                    tr(
                        "Download the Workshop database (about 100 MB) or add a Steam Web API key in Settings.",
                    ),
                    Some(
                        col()
                            .items_center()
                            .gap(8.0)
                            .child(download)
                            .children(problem),
                    ),
                )
            }
            _ => atlas::loading("workshop-reading", tr("Reading the Workshop database…")),
        });
    }
    if !w.searched {
        return Some(atlas::empty(
            "workshop-start",
            &lucide::SEARCH,
            tr("Search the Workshop"),
            tr("Press Enter to search."),
            Some(
                atlas::button(
                    "workshop-newest",
                    tr("Show the newest mods"),
                    Kind::Secondary,
                    None,
                )
                .on_press(|s: &mut App| {
                    act(
                        s,
                        Action::WorkshopSearch {
                            text: Some(String::new()),
                        },
                    )
                }),
            ),
        ));
    }
    if let Some(why) = &w.problem {
        return Some(atlas::failure(
            "workshop-problem",
            tr("The search didn't work"),
            tr(why),
            Some(
                atlas::button(
                    "workshop-retry",
                    tr("Try again"),
                    Kind::Secondary,
                    Some(&lucide::REFRESH),
                )
                .on_press(|s: &mut App| act(s, Action::WorkshopSearch { text: None })),
            ),
        ));
    }
    if no_visible_rows && !w.more {
        if w.searching {
            return Some(atlas::loading("workshop-searching", tr("Searching…")));
        }
        if !w.rows.is_empty() {
            return Some(atlas::empty(
                "workshop-none-uninstalled",
                &lucide::SEARCH,
                tr("All matching mods are installed"),
                tr("Hide installed is on, so they're left out."),
                Some(
                    atlas::button(
                        "workshop-show-installed",
                        tr("Show installed"),
                        Kind::Secondary,
                        None,
                    )
                    .on_press(|s: &mut App| {
                        act(
                            s,
                            Action::WorkshopSwitch {
                                switch: Switch::HideInstalled,
                                on: Some(false),
                            },
                        )
                    }),
                ),
            ));
        }
        let hint = if w.origin() == Origin::Database {
            tr("Local database only. Try fewer words or use a Steam API key for live search.")
        } else {
            tr("Try fewer words, or clear some filters.")
        };
        let filtered = !w.sidebar.chips.is_empty();
        return Some(atlas::empty(
            "workshop-none",
            &lucide::SEARCH,
            tr("No mods match"),
            hint,
            filtered.then(|| {
                atlas::button(
                    "workshop-none-clear",
                    tr("Clear filters"),
                    Kind::Secondary,
                    None,
                )
                .on_press(|s: &mut App| act(s, Action::WorkshopClear { chip: None }))
            }),
        ));
    }
    None
}

/// The results as virtual rows: lines of cards, or one row a line in the dense list.
fn grid(s: &App, c: &Cut, visible: Vec<usize>, k: &Kit) -> El {
    let w = &s.workshop;
    let dense = c.dense;
    let across = if dense { 1 } else { c.across };
    let card_width = c.card;
    let line_height = match dense {
        true => cards::row_height(k),
        false => cards::card_height(card_width, k) + GAP,
    };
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
            dense,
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
                        let r = &s.workshop.rows[index];
                        line.child(match dense {
                            true => cards::workshop_row(s, r, &kit),
                            false => cards::workshop_card(s, r, card_width, &kit),
                        })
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

fn load_more(s: &App, k: &Kit) -> El {
    let w = &s.workshop;
    col()
        .w_full()
        .items_center()
        .gap(6.0)
        .pt(8.0)
        .children(w.page_problem.as_ref().map(|why| {
            text(tr!("Couldn't load more results: {}", why))
                .font(k.ty.small)
                .color(atlas::t().error)
                .align(rune::Align::Center)
                .wrap()
        }))
        .child(atlas::when(
            atlas::button(
                "workshop-more",
                if w.searching {
                    tr("Loading…")
                } else {
                    tr("Load more")
                },
                Kind::Secondary,
                None,
            ),
            !w.searching,
            |s: &mut App| act(s, Action::WorkshopMore),
        ))
}

/// The item's standing in the Downloads queue.
fn download_state(st: Standing) -> (Tone, String) {
    match st {
        Standing::Installed => (Tone::Ready, tr("Downloaded").to_owned()),
        Standing::Queued => (Tone::Accent, tr("Queued in Downloads").to_owned()),
        Standing::New => (Tone::Neutral, tr("Not downloaded").to_owned()),
    }
}

/// Steam's subscription, as far as RimHub can know it: an installed copy from the Workshop says
/// so, and nothing else does.
fn subscription_state(s: &App, plan: &crate::workshop::Preview) -> (Tone, String) {
    match plan
        .exact
        .and_then(|uid| crate::unsubscribe::workshop_id(s, uid))
    {
        Some(_) => (Tone::Ready, tr("Subscribed on Steam").to_owned()),
        None => (Tone::Neutral, tr("Unknown until installed").to_owned()),
    }
}

/// Whether the item's copy is in the active list: the words for each case.
fn activation_state(s: &App, plan: &crate::workshop::Preview) -> (Tone, String) {
    use crate::model::Side;
    let active = |uid: u32| matches!(s.mods.place(uid), Some((Side::Active, _)));
    match plan.exact {
        Some(uid) if active(uid) => (Tone::Ready, tr("Active in Mods").to_owned()),
        Some(uid) if s.mods.place(uid).is_some() => (
            Tone::Neutral,
            tr("Inactive: not in the active list").to_owned(),
        ),
        _ if plan.alternatives.iter().any(|&other| active(other)) => {
            (Tone::Neutral, tr("Another copy is active").to_owned())
        }
        _ => (Tone::Neutral, tr("Not in Mods").to_owned()),
    }
}

/// One of the inspector's three states: its label, and its word in a tone.
fn state_line(key: &str, label: &str, state: (Tone, String)) -> El {
    let (tone, word) = state;
    row()
        .key(key.to_owned())
        .w_full()
        .gap(12.0)
        .center_y()
        .child(atlas::meta(label.to_owned()).w(104.0))
        .child(atlas::status(&format!("{key}-word"), tone, word))
}

/// A button that does `action` when pressed.
fn act_button(
    key: &str,
    says: impl Into<String>,
    kind: Kind,
    glyph: Option<&'static rune::Icon>,
    action: Action,
) -> El {
    atlas::button(key, says, kind, glyph).on_press(move |s: &mut App| act(s, action.clone()))
}

/// Where the screenshot `n` is among the viewer's pictures: after the preview, when the item has
/// one.
fn gallery_index(w: &crate::workshop::Workshop, shown: &Shown, n: usize) -> usize {
    let at = w
        .shot_urls
        .get(n)
        .and_then(|url| shown.screenshot_urls.iter().position(|u| u == url))
        .unwrap_or(n);
    let preview = !shown.preview_url.is_empty() || w.is_made_up();
    at + usize::from(preview)
}

fn installation(s: &App, plan: &crate::workshop::Preview, k: &Kit) -> Option<El> {
    use crate::model::Side;
    if plan.exact.is_none() && plan.alternatives.is_empty() {
        return None;
    }
    let t = atlas::t();
    let mut panel = col()
        .key("workshop-installed-copies")
        .w_full()
        .gap(8.0)
        .child(atlas::label(tr("Installed copies")));
    let note = |label: String| text(label).font(k.ty.small).color(t.sub).wrap();
    if let Some(uid) = plan.exact
        && let Some(m) = s.mods.get(uid)
        && let Some((side, _)) = s.mods.place(uid)
    {
        let status = if side == Side::Active {
            tr("Active")
        } else {
            tr("Inactive")
        };
        panel = panel.child(note(format!("{} · {} {}", status, m.name, m.version)));
        if side == Side::Active && !s.mods.is_hidden(uid) {
            panel = panel.child(
                act_button(
                    "workshop-deactivate",
                    tr("Deactivate"),
                    Kind::Secondary,
                    None,
                    Action::Deactivate {
                        name: format!("#{uid}"),
                    },
                )
                .help(tr(
                    "Remove this copy from the active list. Save writes the change.",
                )),
            );
        }
        if crate::unsubscribe::available(s, uid)
            && crate::unsubscribe::workshop_id(s, uid).as_deref() == s.workshop.selected.as_deref()
        {
            panel = panel.child(
                act_button(
                    "workshop-unsubscribe",
                    tr("Unsubscribe on Steam"),
                    Kind::Danger,
                    None,
                    Action::Unsubscribe {
                        mods: vec![format!("#{uid}")],
                    },
                )
                .help(tr("Unsubscribe from this Workshop item")),
            );
        }
        if side == Side::Inactive && !s.mods.is_hidden(uid) {
            let graph = s.deps();
            let d = graph.of(uid);
            panel = panel.child(note(tr!(
                "{} inactive dependencies · {} missing · {} conflicts",
                d.inactive_pull_in.len(),
                d.missing_count,
                d.incompatible_active.len()
            )));
            if plan.alternatives.iter().any(|&other| {
                s.mods
                    .place(other)
                    .is_some_and(|(side, _)| side == Side::Active)
            }) {
                panel = panel.child(note(
                    tr("Another copy is active. Switch copies in Mods.").into(),
                ));
            } else if d.missing_count == 0 && d.incompatible_active.is_empty() {
                panel = panel.child(
                    act_button(
                        "workshop-activate",
                        tr("Activate"),
                        Kind::Primary,
                        Some(&lucide::PLUS),
                        Action::Activate {
                            name: format!("#{uid}"),
                        },
                    )
                    .help(tr(
                        "Add this copy to the active list. Save writes the change.",
                    )),
                );
            } else {
                panel = panel.child(note(
                    tr("Review missing requirements and conflicts in Mods.").into(),
                ));
            }
        }
    }
    if !plan.alternatives.is_empty() {
        panel = panel.child(note(tr!(
            "Other copies with the same package ID: {}",
            plan.alternatives.len()
        )));
        for &uid in plan.alternatives.iter().take(4) {
            if let Some(m) = s.mods.get(uid)
                && let Some((side, _)) = s.mods.place(uid)
            {
                let source = if m.git {
                    tr("Git")
                } else if m.workshop {
                    tr("Workshop")
                } else {
                    tr("Local")
                };
                let status = if side == Side::Active {
                    tr("Active")
                } else {
                    tr("Inactive")
                };
                panel = panel.child(note(format!(
                    "{} · {} · {} {}",
                    source, status, m.name, m.version
                )));
            }
        }
    }
    Some(panel)
}

/// The opened item: its cover, what it is, the three states, the one next action, then what it
/// needs, where it goes, its pictures, and its description and facts.
fn about(s: &App, shown: &Shown, inner: f32, k: &Kit) -> El {
    let w = &s.workshop;
    let t = atlas::t();
    let st = standing(s, &shown.id);
    let needs = !shown.requires.is_empty();
    let plan = crate::workshop::preview(s, shown);
    let id = shown.id.clone();
    // A short window keeps the title and the next action in view under the picture.
    let cover_h = (inner * 9.0 / 16.0).min(atlas::window().1 * 0.3).round();
    let hero = match cards::picture(s, w.hero.as_ref(), inner, cover_h, SurfaceFit::Fit, 8.0) {
        Some(p) => p
            .key("workshop-hero")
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
            }),
        None if shown.preview_url.is_empty() => cards::no_cover(&shown.id, inner, cover_h),
        None => cards::loading_cover(inner, cover_h),
    };
    let art_note = (w.hero.is_none() && shown.preview_url.is_empty())
        .then(|| atlas::meta(tr("No preview")).key("workshop-hero-noart"));

    let title = col()
        .w_full()
        .gap(4.0)
        .child(
            text(shown.title.clone())
                .key("workshop-details-title")
                .font(atlas::heading_style())
                .color(t.ink)
                .w_full()
                .wrap(),
        )
        .children(shown.author.as_ref().map(|a| atlas::meta(tr!("by {}", a))))
        .children(stars(&shown.stars, k));

    let (ctone, csaid) = cards::compat_of(s, &shown.versions);
    let mut badges = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(atlas::pill("workshop-details-compat", ctone, csaid));
    if shown.banned {
        badges = badges.child(atlas::pill(
            "workshop-details-banned",
            Tone::Error,
            tr("Banned"),
        ));
    }
    if shown.collection {
        badges = badges.child(atlas::pill(
            "workshop-details-collection",
            Tone::Neutral,
            tr("Collection"),
        ));
    }

    let states = col()
        .key("workshop-states")
        .w_full()
        .gap(8.0)
        .child(state_line(
            "workshop-state-download",
            tr("Download"),
            download_state(st),
        ))
        .child(state_line(
            "workshop-state-subscription",
            tr("Subscription"),
            subscription_state(s, &plan),
        ))
        .child(state_line(
            "workshop-state-activation",
            tr("Activation"),
            activation_state(s, &plan),
        ));

    // The one next action, amber where it's the main thing to do; the rest are secondary.
    let mut next = row()
        .key("workshop-details-actions")
        .w_full()
        .gap(8.0)
        .flex_wrap();
    if st == Standing::New {
        let queue = Action::WorkshopAdd {
            id: Some(id.clone()),
            with_requirements: false,
        };
        if needs && plan.downloads > 0 && !shown.collection {
            next = next
                .child(
                    act_button(
                        "workshop-add-all",
                        tr("Download with requirements"),
                        Kind::Primary,
                        Some(&lucide::DOWNLOAD),
                        Action::WorkshopAdd {
                            id: Some(id.clone()),
                            with_requirements: true,
                        },
                    )
                    .help(tr("Queue missing items on Downloads")),
                )
                .child(
                    act_button(
                        "workshop-add",
                        tr("Download only this"),
                        Kind::Secondary,
                        None,
                        queue,
                    )
                    .help(tr("Queue it on Downloads")),
                );
        } else {
            let (says, help) = match shown.collection {
                true => (
                    tr("Download the collection"),
                    tr("Queue the whole collection on Downloads"),
                ),
                false => (tr("Download"), tr("Queue it on Downloads")),
            };
            next = next.child(
                act_button(
                    "workshop-add",
                    says,
                    Kind::Primary,
                    Some(&lucide::DOWNLOAD),
                    queue,
                )
                .help(help),
            );
        }
    }
    if shown.collection {
        next = next.child(
            act_button(
                "workshop-save-list",
                tr("Save as list"),
                Kind::Secondary,
                Some(&lucide::LIST),
                Action::WorkshopSaveList {
                    id: Some(id.clone()),
                },
            )
            .help(tr(
                "Keep this collection's mods as a list in Lists; installed ones use their package IDs, the rest their Workshop IDs until installed",
            )),
        );
    }
    if let Some(entry) = s.downloads.entries.iter().find(|e| {
        e.source == id
            && e.state == crate::downloads::State::Queued
            && e.kind != crate::downloads::Kind::Unsubscribe
            && !e.update
    }) {
        next = next.child(
            act_button(
                "workshop-unqueue",
                tr("Remove from queue"),
                Kind::Secondary,
                None,
                Action::DownloadsCancel { id: entry.id },
            )
            .help(tr("Cancel this pending download")),
        );
    }
    next = next
        .child(
            act_button(
                "workshop-watch",
                if s.settings.prefs.workshop_watched.contains_key(&id) {
                    tr("Stop watching")
                } else {
                    tr("Watch updates")
                },
                Kind::Quiet,
                None,
                Action::WorkshopWatch {
                    id: Some(id.clone()),
                },
            )
            .help(tr("Toggle update notifications for this mod")),
        )
        .child(
            act_button(
                "workshop-page",
                tr("Workshop page"),
                Kind::Quiet,
                Some(&lucide::EXTERNAL),
                Action::WorkshopOpenPage {
                    id: Some(id.clone()),
                    change_notes: false,
                },
            )
            .help(tr("Open its page on the Steam Workshop")),
        )
        .child(
            act_button(
                "workshop-notes",
                tr("Change notes"),
                Kind::Quiet,
                None,
                Action::WorkshopOpenPage {
                    id: Some(id.clone()),
                    change_notes: true,
                },
            )
            .help(tr("Its change notes on the Workshop")),
        );

    let queue_note = (!shown.collection && (needs || shown.unknown > 0)).then(|| {
        let mut line = tr!(
            "With requirements: {} to queue · {} unknown",
            plan.downloads,
            plan.unknown
        );
        line.push_str(" · ");
        line.push_str(tr("Active list unchanged"));
        atlas::meta(line).key("workshop-queue-preview")
    });

    let destination = col()
        .key("workshop-destination")
        .w_full()
        .gap(6.0)
        .child(atlas::label(tr("Destination")))
        .child(atlas::meta(tr(
            "The Downloads queue, then the Mods list, where it waits inactive until you activate it.",
        )))
        .child(atlas::meta(if s.settings.prefs.workshop_in_steam {
            tr("Its Workshop page opens in the Steam client.")
        } else {
            tr("Its Workshop page opens in your browser.")
        }));

    let link = |key: &str, says: &str, action: Action, help: &str| {
        act_button(key, says, Kind::Quiet, None, action).help(help)
    };
    let mut related = row()
        .key("workshop-details-related")
        .w_full()
        .gap(4.0)
        .flex_wrap();
    if shown.collection {
        related = related.child(link(
            "workshop-in-collection",
            tr("Items in it"),
            Action::WorkshopRelated {
                which: Related::Collection,
                id: Some(id.clone()),
            },
            tr("The items this collection holds"),
        ));
    } else {
        related = related
            .child(link(
                "workshop-requires",
                tr("Requires"),
                Action::WorkshopRelated {
                    which: Related::Requires,
                    id: Some(id.clone()),
                },
                tr("The mods this one needs"),
            ))
            .child(link(
                "workshop-needed-by",
                tr("Needed by"),
                Action::WorkshopRelated {
                    which: Related::NeededBy,
                    id: Some(id.clone()),
                },
                tr("The mods that need this one"),
            ));
    }
    if shown.author.is_some() || w.key_mode() {
        related = related.child(link(
            "workshop-same-author",
            tr("Same author"),
            Action::WorkshopRelated {
                which: Related::SameAuthor,
                id: Some(id.clone()),
            },
            tr("More by whoever made it"),
        ));
    }

    let requires = needs.then(|| {
        col()
            .key("workshop-requires-list")
            .w_full()
            .gap(4.0)
            .child(atlas::label(tr("Requires")))
            .children(shown.requires.iter().map(|need| {
                let st = standing(s, &need.id);
                let nid = need.id.clone();
                row()
                    .key(format!("workshop-need-{}", need.id))
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        act_button(
                            &format!("workshop-need-open-{}", need.id),
                            need.title.clone(),
                            Kind::Quiet,
                            None,
                            Action::WorkshopSelect {
                                id: Some(need.id.clone()),
                            },
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(match st {
                        Standing::New => act_button(
                            &format!("workshop-need-add-{nid}"),
                            tr("Download"),
                            Kind::Quiet,
                            Some(&lucide::DOWNLOAD),
                            Action::WorkshopAdd {
                                id: Some(nid.clone()),
                                with_requirements: false,
                            },
                        )
                        .help(tr("Queue it on Downloads")),
                        _ => {
                            let (tone, word) = cards::standing_word(st);
                            atlas::status(&format!("workshop-need-state-{nid}"), tone, word)
                        }
                    })
            }))
    });

    let unknown = shown
        .unknown_said()
        .map(|said| atlas::status("workshop-unknown-needs", Tone::Warning, said));

    let dlc = (!shown.dlc.is_empty()).then(|| {
        col()
            .key("workshop-dlc")
            .w_full()
            .gap(6.0)
            .child(atlas::label(tr("Needs the expansion")))
            .child(
                shown
                    .dlc
                    .iter()
                    .fold(row().w_full().gap(6.0).flex_wrap(), |r, name| {
                        r.child(atlas::pill(
                            &format!("workshop-dlc-{}", slug(name)),
                            Tone::Warning,
                            name.clone(),
                        ))
                    }),
            )
    });

    let shots = (!w.shots.is_empty()).then(|| {
        let each = ((inner - 12.0) / 3.0).floor();
        let pictures = w.shots.iter().enumerate().fold(
            row().key("workshop-shots").w_full().gap(6.0).flex_wrap(),
            |r, (n, p)| {
                r.children(
                    cards::picture(
                        s,
                        Some(p),
                        each,
                        (each * 9.0 / 16.0).round(),
                        SurfaceFit::Fill,
                        6.0,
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
        );
        col()
            .w_full()
            .gap(6.0)
            .child(atlas::label(tr("Pictures")))
            .child(pictures)
    });

    let description = (!shown.description_text.is_empty()).then(|| {
        let preview = shown.description_preview();
        let expanded = w.description_expanded;
        let content = match (expanded, preview) {
            (false, Some(p)) => format!("{p}…"),
            _ => shown.description_text.clone(),
        };
        col()
            .key("workshop-description")
            .w_full()
            .gap(8.0)
            .child(atlas::label(tr("Description")))
            .child(atlas::body(content))
            .children(preview.map(|_| {
                atlas::button(
                    "workshop-description-toggle",
                    if expanded {
                        tr("Show less")
                    } else {
                        tr("Show more")
                    },
                    Kind::Quiet,
                    None,
                )
                .on_press(|s: &mut App| act(s, Action::WorkshopDescription { expanded: None }))
            }))
    });

    let facts = (!shown.stats.is_empty() || shown.has_facts()).then(|| {
        let mut f = col()
            .key("workshop-facts")
            .w_full()
            .gap(4.0)
            .child(atlas::label(tr("Facts")));
        for (label, value) in &shown.stats {
            f = f.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(atlas::meta(tr(label)).grow(1.0))
                    .child(text(value.clone()).font(k.ty.small).color(t.ink)),
            );
        }
        f.children(
            shown
                .facts()
                .map(|line| text(line).font(k.ty.small).color(t.sub).wrap()),
        )
    });

    col()
        .key("workshop-about")
        .w_full()
        .padding(INSPECT_PAD)
        .gap(16.0)
        .child(hero)
        .children(art_note)
        .child(title)
        .child(badges)
        .children(shown.problem.as_ref().map(|p| {
            text(tr!("Steam couldn't be asked: {}", p))
                .key("workshop-details-problem")
                .font(k.ty.small)
                .color(t.error)
                .wrap()
        }))
        .child(states)
        .child(next)
        .children(queue_note)
        .children(installation(s, &plan, k))
        .child(destination)
        .child(related)
        .children(requires)
        .children(unknown)
        .children(dlc)
        .children(shots)
        .children(description)
        .children(facts)
}

/// The inspector: a column docked beside the results on a wide window, or the whole view with a
/// Back on a narrow one.
fn details(s: &App, c: &Cut, k: &Kit) -> El {
    let w = &s.workshop;
    let t = atlas::t();
    let docked = c.inspector_docked;
    let top = row()
        .key("workshop-details-top")
        .w_full()
        .min_h(atlas::control_height())
        .px(12.0)
        .gap(8.0)
        .center_y()
        .child(
            atlas::label(if w.opening {
                tr("Opening…")
            } else {
                tr("Details")
            })
            .grow(1.0)
            .min_w(0.0),
        )
        .child(
            atlas::button(
                "workshop-details-close",
                if docked { tr("Close") } else { tr("Back") },
                Kind::Quiet,
                Some(if docked {
                    &lucide::X
                } else {
                    &lucide::ARROW_LEFT
                }),
            )
            .on_press(|s: &mut App| act(s, Action::WorkshopSelect { id: None }))
            .help(tr("Close the details")),
        );
    let room = if docked {
        INSPECTOR
    } else {
        atlas::content_width(s) - atlas::gutter(s) * 2.0
    };
    let inner = room.min(680.0) - INSPECT_PAD * 2.0 - SCROLL;
    let content = match &w.shown {
        Some(shown) => about(s, shown, inner, k),
        None => atlas::loading("workshop-details-opening", tr("Opening…")),
    };
    let view = col()
        .key("workshop-details")
        .h_full()
        .min_h(0.0)
        .radius(12.0)
        .fill(if docked { t.raised } else { t.canvas })
        .child(top)
        .child(atlas::divider())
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
    match docked {
        true => view.w(INSPECTOR),
        false => view.grow(1.0).min_w(0.0),
    }
}

/// Stars for a score, as Steam shows it: nothing without votes.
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
