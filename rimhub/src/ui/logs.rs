//! The Logs screen (`design/Atlas.md`, view 5): the launch history beside a report with three
//! views, Overview, Errors and Raw log.
//!
//! Built to stay smooth on a 200,000-line log. Both lists are `virtual_rows` with one fixed row
//! height (given to Rune up front, so it never measures a row it hasn't shown), keyed by line
//! number, and re-keyed only when the rows change (`Logs::revision`). A row cuts its line at
//! `logs::LISTED_CHARS` before it reaches the text shaper; the evidence reader wraps it whole.
//! Row heights follow the text size (`SCALE`), and `ROWS` bumps the list versions whenever a row's
//! design or height changes.

use crate::language::tr;
use crate::{tr, tr_count, tr_n};
use std::borrow::Cow;
use std::cell::Cell;

use rimstack_core::rimworld::logs::Level;
use rune::{
    Color, Drag, DragAutoScroll, El, GrowthSpec, Key, KeyEvent, Phase, ScrollSpec, Tx, col, el,
    icon, row, text,
};
use rune_kit::{Kit, ScrollBar, SegmentedControl, TextInput};

use super::atlas::{self, Kind, Tone};
use super::{act, icons, lucide, menus};
use crate::app::{Action, App};
use crate::launches::Pick;
use crate::logs::Page;
use crate::logs::{Group, LISTED_CHARS, LineSelection, Loaded, View, cut};

/// One log line at the default text size: mono 14/21.
pub const LINE: f32 = 21.0;
/// Lines in one virtual row of the log.
const BLOCK: usize = 32;
/// An error group's row: its title, the rest of its first line, and where it points.
const GROUP: f32 = 80.0;
/// A mod's row in the Mods view.
const CULPRIT: f32 = 64.0;
/// The error list's width beside the evidence reader, and its height above the reader where the
/// window is narrow; folded, the list keeps only its header.
const GROUPS: f32 = 340.0;
const GROUPS_NARROW: f32 = 240.0;
const FOLDED: f32 = 48.0;
/// The raw log's selected-line strip.
const DETAIL: f32 = 96.0;
/// How many lines of a problem's stack trace its reader shows.
const TRACE_SHOWN: usize = 60;
/// How much of a line a wrapped row shows; the detail strip shows the rest.
const WRAPPED_CHARS: usize = 2_000;
/// Rows a Page Up or Page Down moves.
const PAGE: usize = 10;
/// Bumped when a row's design or height changes, so Rune rebuilds the lists' keys and heights.
const ROWS: u32 = 2;
/// Width of the line-number column in the raw log, at the default text size.
const NUMBERS: f32 = 56.0;

thread_local! {
    /// The text scale in use, noted by `body` each run: the rows' heights follow it.
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

fn scaled(points: f32) -> f32 {
    points * SCALE.with(Cell::get)
}

fn scale_bits() -> u32 {
    SCALE.with(Cell::get).to_bits()
}

fn line_h() -> f32 {
    scaled(LINE)
}

fn block_h() -> f32 {
    scaled(LINE) * BLOCK as f32
}

fn group_h() -> f32 {
    scaled(GROUP)
}

fn culprit_h() -> f32 {
    scaled(CULPRIT)
}

/// Where an arrow, Home, End or Page key moves from `at` in a list of `count`.
pub fn step(ev: &KeyEvent, at: Option<usize>, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    if ev.mods.alt || ev.mods.ctrl {
        return None;
    }
    Some(match (&ev.key, at) {
        (Key::Home, _) => 0,
        (Key::End, _) => last,
        (Key::Up | Key::Down | Key::PageUp | Key::PageDown, None) => 0,
        (Key::Up, Some(at)) => at.saturating_sub(1),
        (Key::Down, Some(at)) => (at + 1).min(last),
        (Key::PageUp, Some(at)) => at.saturating_sub(PAGE),
        (Key::PageDown, Some(at)) => (at + PAGE).min(last),
        _ => return None,
    })
}

fn group_keys(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let listed = s.logs.listed();
    let at = s
        .logs
        .group
        .and_then(|g| listed.iter().position(|&l| l == g));
    // Right opens a selected run's look-alikes, Left folds them away.
    if matches!(ev.key, Key::Left | Key::Right)
        && let Some(group) = s.logs.group
        && let Some((_, open)) = s.logs.run(group)
        && open == (ev.key == Key::Left)
    {
        act(s, Action::LogsToggleRun { at: group });
        return true;
    }
    let Some(to) = step(ev, at, listed.len()) else {
        return false;
    };
    let group = listed[to];
    act(s, Action::LogsSelectGroup { at: group });
    tx.scroll_into_view_in("logs-groups", format!("logs-group-{group}"));
    true
}

fn culprit_keys(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Enter {
        if let Some(c) = s.logs.culprit.and_then(|at| s.logs.culprits().get(at)) {
            let name = c.name.clone();
            act(s, Action::LogsOnlyMod { name });
        }
        return true;
    }
    let Some(to) = step(ev, s.logs.culprit, s.logs.culprits().len()) else {
        return false;
    };
    act(s, Action::LogsSelectMod { at: to });
    tx.scroll_into_view_in("logs-culprits", format!("logs-culprit-{to}"));
    true
}

fn line_keys(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::ContextMenu || (ev.key == Key::Function(10) && ev.mods.shift) {
        act(s, Action::LogsLineMenu { line: None });
        return true;
    }
    if ev.is_command('c') {
        super::lists::act_copying(s, Action::LogsCopySelection, tx);
        return true;
    }
    let at = s.logs.line.and_then(|l| s.logs.row_of(l));
    let Some(line) = step(ev, at, s.logs.rows()).and_then(|row| s.logs.line_at(row)) else {
        return false;
    };
    act(
        s,
        Action::LogsSelectLine {
            line: line + 1,
            how: Default::default(),
        },
    );
    // A step moves the view by as little as shows the line; a jump from elsewhere centres it.
    s.logs.reveal = None;
    if let Some(key) = line_key(s, line) {
        tx.scroll_into_view_in("logs-lines", key);
    }
    true
}

/// `n` with a comma between each three digits: 200,000.
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The title bar's count.
pub fn count(s: &App) -> Option<String> {
    let loaded = s.logs.loaded.as_ref()?;
    let n = loaded.distinct();
    Some(tr_n!(n, "{} different error", "{} different errors"))
}

/// Brings a line asked for (by a group, an action or a key) into view. Runs from `poll`, the one
/// place outside a handler that has the window's `Tx`.
pub fn reveal(s: &mut App, tx: &mut Tx) -> bool {
    if s.logs.page != Page::Raw || s.logs.record_shown().is_some() {
        return false;
    }
    let Some(line) = s.logs.reveal.take() else {
        return false;
    };
    // A clicked row is already in view and stays put; a jump to one out of view centres it.
    if let Some(key) = line_key(s, line) {
        tx.scroll_center_unless_visible_in_instant("logs-lines", key);
    }
    true
}

pub fn body(s: &App, k: &Kit) -> El {
    SCALE.with(|c| c.set(k.text_size(1.0)));
    let Some(loaded) = &s.logs.loaded else {
        return empty(s);
    };
    let narrow = atlas::narrow(s);
    let record = s.logs.record_shown();
    let content = match record {
        Some(launch) => super::launches::record(s, launch, k),
        None => match s.logs.page {
            Page::Overview => overview(s, loaded, k),
            Page::Errors => errors(s, loaded, k, narrow),
            Page::Raw => raw(s, loaded, k),
        },
    };
    // The launch history: beside the report, or in its place where the window is narrow.
    let side = s
        .logs
        .history_open
        .unwrap_or(!narrow)
        .then(|| super::launches::column(s, k, narrow))
        .flatten();
    let main = row()
        .key("logs-main")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0);
    let main = match side {
        Some(side) if narrow => main.child(side),
        Some(side) => main.child(side).child(content),
        None => main.child(content),
    };
    atlas::page("logs")
        .child(header(s, loaded))
        .child(navigation(s, loaded, record.is_some()))
        .child(main)
}

/// The launch's title, its summary and where its log is; the page's actions on the right.
fn header(s: &App, loaded: &Loaded) -> El {
    let reading = s
        .logs
        .is_reading()
        .then(|| atlas::status("logs-reading", Tone::Accent, tr("Reading…")));
    // The launch shown and when its log was written, as RimStack heads it.
    // A recorded launch is named by when it started; a game log by when it was written.
    let written = match s.logs.picked {
        Some(pick @ Pick::Recorded(_)) => s.logs.history.time(pick).unwrap_or(0),
        Some(pick) => s.logs.history.time(pick).unwrap_or(loaded.written),
        None => loaded.written,
    };
    let when = (written > 0).then(|| crate::launches::moment(written));
    // Without a kept log, the facts below would be another log's.
    let record = s.logs.record_shown().is_some();
    let launch = match s.logs.picked {
        Some(pick @ (Pick::Last | Pick::Previous)) => {
            Some(super::launches::title(&s.logs.history, pick))
        }
        Some(Pick::Recorded(_)) => Some(tr("Recorded launch").into()),
        None => None,
    };
    // The launch names the page; when it ran or was written leads the line of facts under it.
    let title = launch.unwrap_or_else(|| tr("Launch report").into());
    let when = when.map(|w| format!("{w} · ")).unwrap_or_default();
    // Every count named, so none reads as another: the different errors are what the Errors
    // tab, the launches and the screen's tab show.
    let version = loaded
        .version
        .as_ref()
        .map(|v| format!("RimWorld {v} · "))
        .unwrap_or_default();
    let summary = when
        + &tr!(
            "{}{} · {}, logged {} · {}",
            version,
            tr_count!(
                loaded.lines(),
                "{} line",
                "{} lines",
                thousands(loaded.lines())
            ),
            tr_count!(
                loaded.distinct(),
                "{} different error",
                "{} different errors",
                thousands(loaded.distinct())
            ),
            tr_count!(
                loaded.errors,
                "{} time",
                "{} times",
                thousands(loaded.errors)
            ),
            tr_count!(
                loaded.warnings,
                "{} warning",
                "{} warnings",
                thousands(loaded.warnings)
            )
        );
    let (summary, path) = if record {
        (tr("No log was kept for this launch").to_string(), None)
    } else {
        (summary, Some(loaded.name.clone()))
    };
    let narrow = atlas::narrow(s);
    let facts = col()
        .gap(2.0)
        .grow(1.0)
        .min_w(220.0)
        .child(atlas::display("logs-title", title))
        .child(atlas::meta(summary).key("logs-summary"))
        .children(path.map(|path| atlas::meta(path).key("logs-path")));
    let actions = row()
        .key("logs-actions")
        .flex_wrap()
        .gap(8.0)
        .center_y()
        .children(reading)
        .child(file_controls(s, loaded))
        .children(hunt(s))
        .child(buttons(s));
    row()
        .key("logs-header")
        .w_full()
        .flex_wrap()
        .gap(12.0)
        .px(atlas::gutter(s))
        .pt(if narrow { 16.0 } else { 24.0 })
        .pb(16.0)
        .items_end()
        .child(facts)
        .child(actions)
}

/// The launch history's toggle, and Overview, Errors and Raw log, and Back to errors.
fn navigation(s: &App, loaded: &Loaded, record: bool) -> El {
    let mut nav = row()
        .key("logs-navigation")
        .w_full()
        .px(atlas::gutter(s))
        .pb(12.0)
        .gap(8.0)
        .center_y()
        .flex_wrap();
    if s.logs.history.len() > 0 {
        let open = s.logs.history_open.unwrap_or(!atlas::narrow(s));
        let toggle = atlas::button(
            "logs-history",
            if open {
                tr("Hide launches")
            } else {
                tr("Launch history")
            },
            Kind::Secondary,
            Some(&lucide::PANEL_LEFT),
        )
        .on_press(|s: &mut App| act(s, Action::LogsHistory));
        nav = nav.child(toggle);
    }
    if record {
        return nav;
    }
    let page = s.logs.page;
    let tabs = atlas::tabs(
        "logs-pages",
        tr("Logs"),
        vec![
            tab(s, Page::Overview, "logs-tab-overview", tr("Overview")),
            tab(
                s,
                Page::Errors,
                "logs-tab-errors",
                &tr!("Errors {}", thousands(loaded.distinct())),
            ),
            tab(s, Page::Raw, "logs-tab-raw", tr("Raw log")),
        ],
    );
    nav = nav.child(tabs);
    if page == Page::Raw && s.logs.return_filter.is_some() {
        // Back to the errors: the group still selected, the errors' filters and their scroll.
        let back = atlas::button(
            "logs-back",
            tr("Back to errors"),
            Kind::Secondary,
            Some(&lucide::ARROW_LEFT),
        )
        .on_press_tx(|s: &mut App, tx: &mut Tx| {
            act(s, Action::LogsPage { page: Page::Errors });
            if let Some(at) = s.logs.group {
                tx.scroll_into_view_in("logs-groups", format!("logs-group-{at}"));
            }
        });
        nav = nav.child(back);
    }
    nav
}

fn tab(s: &App, page: Page, key: &str, says: &str) -> El {
    atlas::tab(key, says, s.logs.page == page)
        .on_press(move |s: &mut App| act(s, Action::LogsPage { page }))
}

/// What the page shows before a log is read: reading, or how to open one.
fn empty(s: &App) -> El {
    let page = atlas::page("logs");
    if s.logs.is_reading() {
        return page.child(atlas::loading("logs-loading", tr("Reading the log…")));
    }
    page.child(atlas::empty(
        "logs-empty",
        &lucide::FOLDER,
        tr("No log is open"),
        tr("Open the game's newest log, or a sample one."),
        Some(buttons(s)),
    ))
}

/// Open the game's newest log, or a made-up one to try the panel on.
fn buttons(s: &App) -> El {
    let game = atlas::when(
        atlas::button(
            "logs-open",
            tr("Open game log"),
            Kind::Secondary,
            Some(&lucide::FOLDER),
        ),
        s.game.is_some() && !s.logs.is_reading(),
        |s: &mut App| act(s, Action::LogsOpen { path: None }),
    )
    .help(match s.game {
        Some(_) => tr("Read the newest log the game wrote"),
        None => tr("Made-up mods have no game log: start with --installed"),
    });
    let sample = atlas::when(
        atlas::button("logs-sample", tr("Sample log"), Kind::Secondary, None),
        !s.logs.is_reading(),
        |s: &mut App| act(s, Action::LogsGenerate { lines: 200_000 }),
    )
    .help(tr("A made-up 200,000-line log, to try the panel on"));
    row()
        .gap(8.0)
        .flex_wrap()
        .center_y()
        .child(game)
        .child(sample)
}

/// Read again, Open file and Copy path, for the log shown.
fn file_controls(s: &App, loaded: &Loaded) -> El {
    let no_file = loaded.file.is_none() || s.logs.record_shown().is_some();
    let reading = s.logs.is_reading();
    row()
        .gap(2.0)
        .center_y()
        .child(press(
            !reading,
            atlas::icon_button("logs-reread", &lucide::REFRESH, tr("Read the log again")),
            reread_press,
        ))
        .child(press(
            !no_file,
            atlas::icon_button("logs-open-file", &lucide::EXTERNAL, tr("Open file")),
            open_file_press,
        ))
        .child(press(
            !no_file,
            atlas::icon_button("logs-copy-path", &lucide::COPY, tr("Copy path")),
            copy_path_press,
        ))
}

/// Attaches `press` when `on`; otherwise dims the control and leaves it without a handler.
fn press(on: bool, control: El, press: fn(&mut App, &mut Tx)) -> El {
    if on {
        control.on_press_tx(move |s: &mut App, tx: &mut Tx| press(s, tx))
    } else {
        control.disabled(true).opacity(0.45)
    }
}

fn reread_press(s: &mut App, tx: &mut Tx) {
    super::lists::act_copying(s, Action::LogsReread, tx);
}

fn open_file_press(s: &mut App, tx: &mut Tx) {
    super::lists::act_copying(s, Action::LogsOpenFile, tx);
}

fn copy_path_press(s: &mut App, tx: &mut Tx) {
    super::lists::act_copying(s, Action::LogsCopyPath, tx);
}

/// RimStack's "Find the broken mod" beside the log: a log full of errors is where the hunt
/// starts. Not offered while one runs.
fn hunt(s: &App) -> Option<El> {
    s.hunt.is_none().then(|| {
        atlas::button(
            "logs-hunt",
            tr("Find the broken mod"),
            Kind::Secondary,
            Some(&lucide::SEARCH),
        )
        .on_press(|s: &mut App| act(s, Action::HuntStart))
        .help(format!(
            "{}. {}",
            tr("Find the broken mod"),
            tr(
                "Test half the mods per run to isolate the issue. The original list is restored afterward."
            )
        ))
    })
}

// ---- Overview ----

/// The launch at a glance: its counts, the comparison with a retained launch, the review draft,
/// the most frequent errors, and for the launch picked what changed and the startup report.
fn overview(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let wide = !atlas::narrow(s);
    let fit = |c: El, grow: f32| {
        if wide {
            c.grow(grow).min_w(0.0)
        } else {
            c.w_full()
        }
    };
    let frequent = col()
        .key("logs-frequent")
        .gap(28.0)
        .child(counts(loaded, k))
        .child(compare(s, loaded, k))
        .children(review(loaded))
        .child(top(loaded, k));
    let right = s.logs.picked.map(|pick| comparison(s, pick, k));
    let body = if wide {
        row()
            .w_full()
            .gap(32.0)
            .child(fit(frequent, 7.0))
            .children(right.map(|r| fit(r, 5.0)))
    } else {
        col().w_full().gap(28.0).child(frequent).children(right)
    };
    atlas::scroll(s, "logs-overview").h_full().child(body)
}

/// The outcome, then the counts a launch's log is made of. Unknowns are said as unknown.
fn counts(loaded: &Loaded, k: &Kit) -> El {
    let distinct = loaded.distinct();
    let stats = [
        (tr("Different errors"), thousands(distinct)),
        (tr("Times logged"), thousands(loaded.errors)),
        (tr("Warnings"), thousands(loaded.warnings)),
        (tr("Lines"), thousands(loaded.lines())),
    ];
    let mut figures = row().key("logs-counts").w_full().flex_wrap().gap(32.0);
    for (at, (label, value)) in stats.into_iter().enumerate() {
        figures = figures.child(
            col()
                .gap(2.0)
                .min_w(96.0)
                .child(atlas::heading(&format!("logs-count-{at}"), value))
                .child(
                    text(label)
                        .font(k.ty.text_small)
                        .color(atlas::t().sub)
                        .wrap(),
                ),
        );
    }
    col()
        .gap(12.0)
        .child(atlas::status(
            "logs-outcome",
            if distinct == 0 {
                Tone::Ready
            } else {
                Tone::Error
            },
            super::launches::outcome(Some(distinct)),
        ))
        .child(figures)
        .children(
            (loaded.version.is_none()).then(|| {
                atlas::meta(tr("RimWorld version not logged")).key("logs-version-unknown")
            }),
        )
}

/// Pin this launch, then open another to compare its errors with it; clear the pin.
fn compare(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let pinned = s.logs.baseline.is_some();
    let note: String = match &s.logs.baseline {
        Some(base) => tr!("Compared with {}", base.label),
        None => tr("Pin this launch, then open another to compare its errors with it.").into(),
    };
    let pin = atlas::button(
        "logs-pin",
        if pinned {
            tr("Clear comparison")
        } else {
            tr("Compare launches")
        },
        Kind::Secondary,
        Some(&lucide::LAYERS),
    )
    .on_press(move |s: &mut App| act(s, Action::LogsPin { on: !pinned }));
    let mut section = atlas::section("logs-compare", tr("Compare launches"), None)
        .child(atlas::meta(note).key("logs-compare-note"))
        .child(row().gap(8.0).flex_wrap().child(pin));
    if let Some(base) = &s.logs.baseline {
        match &base.delta {
            Some(delta) => {
                section = section.child(atlas::meta(tr!(
                    "Exact error messages · {} new · {} shared · {} absent",
                    delta.added.len(),
                    delta.shared,
                    delta.gone
                )));
                for &at in delta.added.iter().take(5) {
                    let Some(g) = loaded.groups.get(at) else {
                        continue;
                    };
                    section = section.child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(
                                text(cut(&g.head, 120))
                                    .font(k.ty.text_small)
                                    .color(atlas::t().ink)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .truncate(),
                            )
                            .child(
                                atlas::button(
                                    &format!("logs-new-{at}"),
                                    tr("Inspect"),
                                    Kind::Quiet,
                                    None,
                                )
                                .on_press(move |s: &mut App| {
                                    act(s, Action::LogsSelectGroup { at })
                                }),
                            ),
                    );
                }
            }
            None => {
                let said = if loaded.signatures_available() {
                    tr("Choose another launch to compare")
                } else {
                    tr("Too many error groups to compare")
                };
                section = section.child(atlas::meta(said));
            }
        }
    }
    section
}

/// The review draft: opt-in, and nothing is sent from it until the assistant's Send.
fn review(loaded: &Loaded) -> Option<El> {
    (!loaded.groups.is_empty()).then(|| {
        atlas::section("logs-review", tr("Review with assistant"), None)
            .child(
                atlas::meta(tr(
                    "Opens the assistant with this launch's errors as a draft. Nothing is sent until you press Send, and What's sent shows the summary first.",
                ))
                .key("logs-review-note"),
            )
            .child(
                atlas::button(
                    "logs-review-launch",
                    tr("Review launch with assistant"),
                    Kind::Secondary,
                    Some(&lucide::SPARKLES),
                )
                .on_press(|s: &mut App| act(s, Action::AssistantLaunch))
                .help(tr("Prepare an error summary for inspection before sending.")),
            )
    })
}

/// The five most frequent error groups, each opening its evidence.
fn top(loaded: &Loaded, k: &Kit) -> El {
    loaded.groups.iter().take(5).enumerate().fold(
        atlas::section("logs-top-errors", tr("Most frequent errors"), None),
        |section, (at, g)| {
            let (title, _) = g.title_and_detail();
            section.child(
                atlas::item(
                    &format!("logs-top-{at}"),
                    tr!("{} times: {}", g.count, cut(&g.head, 120)),
                    false,
                )
                .on_press(move |s: &mut App| act(s, Action::LogsSelectGroup { at }))
                .child(atlas::pill(
                    &format!("logs-top-count-{at}"),
                    Tone::Error,
                    tr!("×{}", thousands(g.count)),
                ))
                .child(
                    col().grow(1.0).min_w(0.0).child(
                        text(title.to_string())
                            .font(k.ty.text_small_medium)
                            .color(atlas::t().ink)
                            .truncate(),
                    ),
                )
                .child(
                    atlas::button(
                        &format!("logs-inspect-{at}"),
                        tr("Inspect"),
                        Kind::Quiet,
                        None,
                    )
                    .on_press(move |s: &mut App| act(s, Action::LogsSelectGroup { at })),
                ),
            )
        },
    )
}

/// The launch picked beside the last launch with no errors: its errors, its load order against
/// that launch's, what the current list changed by, and the startup report of the newest.
fn comparison(s: &App, pick: Pick, k: &Kit) -> El {
    let cmp = crate::logs::compare_launch(&s.logs.history, pick, &str::to_owned);
    let mut picked = atlas::section("logs-picked", tr("This launch"), None);
    picked = picked.child(atlas::meta(match cmp.errors {
        Ok(n) => tr!("{} different errors", thousands(n)),
        Err(_) => tr("Unknown: this log hasn't been read").into(),
    }));
    picked = picked.child(atlas::meta(match cmp.time {
        Some(time) => crate::launches::moment(time),
        None => tr("Unknown: when it started isn't recorded").into(),
    }));
    let mut clean = atlas::section("logs-clean", tr("Last clean launch"), None);
    match cmp.clean_time {
        Err(_) => {
            clean = clean.child(atlas::meta(tr("Unknown: no clean launch is recorded")));
        }
        Ok(time) => {
            clean = clean.child(atlas::meta(crate::launches::moment(time)));
            match cmp.order {
                Ok(change) => {
                    let said: String = if change.is_none() {
                        tr("Same load order").into()
                    } else {
                        tr!(
                            "{} added · {} removed",
                            change.added.len(),
                            change.removed.len()
                        )
                    };
                    clean = clean.child(atlas::meta(said));
                    if change.reordered {
                        clean = clean.child(atlas::meta(tr("Load order changed")));
                    }
                    for (mark, ids) in [("+", change.added), ("−", change.removed)] {
                        for id in ids.into_iter().take(5) {
                            clean = clean.child(atlas::meta(format!("{mark} {id}")));
                        }
                    }
                }
                Err(_) => {
                    clean = clean.child(atlas::meta(tr(
                        "Unknown: the load order of this launch wasn't recorded",
                    )));
                }
            }
        }
    }
    let mut body = col()
        .key("logs-comparison")
        .gap(28.0)
        .child(picked)
        .child(clean);
    if pick_has_current_order(s) {
        body = body.child(
            atlas::section("logs-current", tr("Current mod list"), None).children(since(s, k)),
        );
    }
    // StartupImpactData is a separate report. Never attribute it to a historical launch.
    if pick == Pick::Last {
        let mut startup = atlas::section("logs-startup", tr("Latest startup report"), None);
        match s
            .columns
            .loads
            .as_ref()
            .filter(|r| r.loading_ms.is_finite() && r.loading_ms > 0.)
        {
            Some(report) => {
                use rimstack_core::rimworld::startup::seconds;
                startup = startup.child(atlas::meta(tr!(
                    "Measured loading time · {}",
                    seconds(report.loading_ms)
                )));
                for (id, ms) in slowest(report) {
                    startup = startup.child(atlas::meta(format!(
                        "{} · {}",
                        seconds(ms),
                        crate::logs::cut(id, 96)
                    )));
                }
            }
            None => {
                startup = startup.child(atlas::meta(tr("Unknown: no load times are recorded")));
            }
        }
        body = body.child(startup);
    }
    body
}

fn slowest(report: &rimstack_core::rimworld::startup::Measured) -> Vec<(&str, f64)> {
    let mut top: Vec<(&str, f64)> = Vec::with_capacity(4);
    for (id, &ms) in &report.by_mod {
        if !ms.is_finite() || ms <= 0.0 || id.is_empty() {
            continue;
        }
        let at = top.partition_point(|&(name, duration)| {
            duration > ms || (duration == ms && name < id.as_str())
        });
        if at < 3 {
            top.insert(at, (id.as_str(), ms));
            top.truncate(3);
        }
    }
    top
}

#[test]
fn startup_report_keeps_three_largest_valid_measurements() {
    let mut report = rimstack_core::rimworld::startup::Measured::default();
    for (id, ms) in [
        ("b", 3.),
        ("a", 3.),
        ("c", 2.),
        ("d", 1.),
        ("bad", f64::NAN),
        ("invalid", -1.),
    ] {
        report.by_mod.insert(id.into(), ms);
    }
    assert_eq!(slowest(&report), [("a", 3.), ("b", 3.), ("c", 2.)]);
}

fn pick_has_current_order(s: &App) -> bool {
    s.logs.picked == Some(Pick::Last) && s.logs.history.clean.is_some()
}

/// What changed since the last launch with no errors, over the newest log's errors.
fn since(s: &App, k: &Kit) -> Option<El> {
    if s.logs.picked != Some(Pick::Last) {
        return None;
    }
    let since = crate::logs::since(s)?;
    let same = since.added.is_empty() && since.removed.is_empty() && !since.reordered;
    let open = s.logs.since_open;
    let listable = !since.added.is_empty() || !since.removed.is_empty();
    let use_it = (!same).then(|| {
        atlas::button("logs-since-use", tr("Use"), Kind::Secondary, None)
            .on_press(|s: &mut App| act(s, Action::LogsUseList { launch: None }))
            .help(tr(
                "Uses the load order of the last clean launch as the list on the Mods screen. Save writes it.",
            ))
    });
    let head = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(tr("Since the last clean launch"))
                        .font(k.ty.text_small_medium)
                        .color(atlas::t().ink)
                        .truncate(),
                )
                .child(atlas::meta(crate::launches::moment(since.time))),
        )
        .children(use_it);
    let counts = if same {
        row().child(atlas::meta(tr("Same load order").to_string()))
    } else {
        let mut counts = row()
            .key("logs-since-expand")
            .w_full()
            .gap(10.0)
            .center_y()
            .flex_wrap();
        if listable {
            let chevron = if open {
                &lucide::CHEVRON_DOWN
            } else {
                &lucide::CHEVRON_RIGHT
            };
            counts = counts
                .role("button")
                .label(if open {
                    tr("Hide what changed")
                } else {
                    tr("List what changed")
                })
                .focusable(true)
                .on_press(move |s: &mut App| act(s, Action::LogsSinceList { on: !open }))
                .child(icon(chevron, 12.0).color(atlas::t().sub));
        }
        counts
            .child(atlas::meta(tr!("Added {}", since.added.len())))
            .child(atlas::meta(tr!("Removed {}", since.removed.len())))
            .child(atlas::meta(if since.reordered {
                tr("Order changed").to_string()
            } else {
                tr("Same order").to_string()
            }))
    };
    let names = (open && listable).then(|| {
        let group = |title: &str, names: &[String]| {
            (!names.is_empty()).then(|| {
                names.iter().fold(
                    col()
                        .w_full()
                        .gap(2.0)
                        .child(atlas::label(title.to_string())),
                    |c, name| {
                        c.child(
                            text(name.clone())
                                .font(k.ty.text_small)
                                .color(atlas::t().ink)
                                .truncate(),
                        )
                    },
                )
            })
        };
        col()
            .key("logs-since-list")
            .w_full()
            .max_h(160.0)
            .gap(6.0)
            .scroll(ScrollSpec::default())
            .children(group(tr("Added"), &since.added))
            .children(group(tr("Removed"), &since.removed))
    });
    Some(
        col()
            .key("logs-since")
            .role("region")
            .label(tr("Since the last clean launch"))
            .w_full()
            .gap(8.0)
            .child(head)
            .child(counts)
            .children(names),
    )
}

// ---- Errors ----

/// The error list beside its evidence reader; where the window is narrow, the list above it,
/// which folds to its header so the reader has the page.
fn errors(s: &App, loaded: &Loaded, k: &Kit, narrow: bool) -> El {
    let folded = narrow && s.logs.list_folded;
    let split = if narrow {
        col().key("logs-errors").grow(1.0).min_h(0.0).w_full()
    } else {
        row().key("logs-errors").grow(1.0).min_h(0.0).w_full()
    };
    split
        .child(groups(s, loaded, k, narrow, folded))
        .child(problem(s, loaded, k, narrow))
}

/// The left side of the Errors view: the picker, the filter, and the list (or the mods).
fn groups(s: &App, loaded: &Loaded, k: &Kit, narrow: bool, folded: bool) -> El {
    let view = s.logs.view;
    let mods = loaded.culprits.iter().filter(|c| c.name.is_some()).count();
    let picker = SegmentedControl::new(
        &[tr!("Errors {}", loaded.groups.len()), tr!("Mods {}", mods)],
        Some(match view {
            View::Errors => 0,
            View::Mods => 1,
        }),
    )
    .label(tr("List the errors by"))
    .fit()
    .on_pick(|s: &mut App, at, _: &mut Tx| {
        let view = [View::Errors, View::Mods][at.min(1)];
        act(s, Action::LogsView { view })
    })
    .build(k)
    .key("logs-view")
    .help(tr(
        "Each error group, or the errors counted by the mod they point at",
    ));
    let fold = narrow.then(|| {
        let (said, on) = if folded {
            (tr("Show errors"), false)
        } else {
            (tr("Fold list"), true)
        };
        atlas::button("logs-list-fold", said, Kind::Quiet, None)
            .on_press(move |s: &mut App| act(s, Action::LogsListFold { on }))
    });
    let head = row()
        .key("logs-groups-head")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .child(picker)
        .child(el().grow(1.0))
        .children(fold);
    let edge = atlas::t().line;
    let frame = if narrow {
        col()
            .w_full()
            .h(scaled(if folded { FOLDED } else { GROUPS_NARROW }))
            .border_sides([0.0, 0.0, 1.0, 0.0], edge)
    } else {
        col()
            .w(scaled(GROUPS))
            .h_full()
            .border_sides([0.0, 1.0, 0.0, 0.0], edge)
    };
    let frame = frame
        .key("logs-groups-side")
        .min_h(0.0)
        .min_w(0.0)
        .child(head);
    if folded {
        return frame;
    }
    let body = match view {
        View::Errors => col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .children((!loaded.groups.is_empty()).then(|| group_filter(s, k, narrow)))
            .children(narrowed(s, k))
            .child(group_list(s, loaded, k)),
        View::Mods => culprit_list(s, loaded, k),
    };
    frame.child(body)
}

/// Narrows the error groups by their first line or the mods they point at.
fn group_filter(s: &App, k: &Kit, narrow: bool) -> El {
    let mut builder = TextInput::new(&s.logs.group_filter)
        .placeholder(tr("Filter by text or mod"))
        .label(tr("Filter by text or mod"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .height(atlas::control_height())
        .width(if narrow {
            None
        } else {
            Some(scaled(GROUPS) - 24.0)
        })
        .on_edit(|s: &mut App| &mut s.logs.group_filter)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.logs.group_filter.text.clone();
            act(s, Action::LogsFilterErrors { text });
        });
    if !s.logs.group_filter.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        builder = builder.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::LogsFilterErrors {
                    text: String::new(),
                },
            )
        });
    }
    row()
        .w_full()
        .px(12.0)
        .pb(8.0)
        .child(builder.build(k).key("logs-group-filter"))
}

fn group_list(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let n = s.logs.listed().len();
    if loaded.groups.is_empty() {
        return atlas::empty(
            "logs-groups-none",
            &lucide::CIRCLE_ALERT,
            tr("No errors in this log"),
            "",
            None,
        );
    }
    if n == 0 {
        return atlas::empty(
            "logs-groups-no-match",
            &lucide::SEARCH,
            tr("No error matches"),
            tr("Change the filter to see the errors again."),
            None,
        );
    }
    let kit = k.clone();
    let list = col()
        .key("logs-groups-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((
            s.logs.groups_revision,
            s.settings.prefs.language.as_deref(),
            ROWS,
            scale_bits(),
        ))
        .virtual_row_heights(|_: &App, _| group_h())
        .virtual_row_heights_version((s.logs.groups_revision, scale_bits()))
        .virtual_rows(
            n,
            group_h(),
            |s: &App, row| {
                let at = s.logs.listed().get(row).copied().unwrap_or(usize::MAX);
                Cow::Owned(format!("logs-group-{at}"))
            },
            move |s: &App, row| match s.logs.listed().get(row) {
                Some(&at) => group_row(s, at, &kit),
                None => el().h(group_h()),
            },
        );
    col()
        .key("logs-groups")
        .role("listbox")
        .label(tr("Error groups"))
        .focusable(true)
        .on_key(group_keys)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar(k)
}

/// The mod the error groups are narrowed to, with the way to it and the way back to them all.
fn narrowed(s: &App, k: &Kit) -> Option<El> {
    let only = s.logs.only.as_ref()?;
    let t = atlas::t();
    let (name, tone) = match only {
        Some(name) => (name.clone(), t.ink),
        None => (tr("No mod recognised").to_string(), t.faint),
    };
    let go = only
        .clone()
        .filter(|name| s.find(name).is_some())
        .map(|name| {
            atlas::button("logs-only-go", tr("Go to mod"), Kind::Quiet, None).on_press_tx(
                move |s: &mut App, tx: &mut Tx| {
                    super::go(s, Action::LogsGoToMod { name: name.clone() }, tx)
                },
            )
        });
    let clear = atlas::icon_button("logs-only-clear", &icons::CLOSE, tr("Show every error"))
        .on_press(|s: &mut App| act(s, Action::LogsEveryMod));
    Some(
        row()
            .key("logs-only")
            .role("status")
            .label(tr!("Only the errors of {}", name))
            .w_full()
            .min_h(atlas::control_height())
            .px(12.0)
            .gap(6.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(icon(&lucide::PACKAGE, 13.0).color(t.sub))
            .child(
                text(name)
                    .font(k.ty.text_small_medium)
                    .color(tone)
                    .shrink()
                    .truncate(),
            )
            .child(el().grow(1.0))
            .children(go)
            .child(clear),
    )
}

/// The errors counted by the mod they point at; picking one lists its errors.
fn culprit_list(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let n = loaded.culprits.len();
    if n == 0 {
        return atlas::empty(
            "logs-culprits-none",
            &lucide::CIRCLE_ALERT,
            tr("No errors in this log"),
            "",
            None,
        );
    }
    let kit = k.clone();
    let list = col()
        .key("logs-culprits-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((
            s.logs.groups_revision,
            s.settings.prefs.language.as_deref(),
            ROWS,
            scale_bits(),
        ))
        .virtual_row_heights(|_: &App, _| culprit_h())
        .virtual_row_heights_version((s.logs.groups_revision, scale_bits()))
        .virtual_rows(
            n,
            culprit_h(),
            |_: &App, at| Cow::Owned(format!("logs-culprit-{at}")),
            move |s: &App, at| culprit_row(s, at, &kit),
        );
    col()
        .key("logs-culprits")
        .role("listbox")
        .label(tr("Mods the errors point at"))
        .focusable(true)
        .on_key(culprit_keys)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar(k)
}

fn culprit_row(s: &App, at: usize, k: &Kit) -> El {
    let Some(c) = s.logs.culprits().get(at) else {
        return el().h(culprit_h());
    };
    let t = atlas::t();
    let (name, tone) = match &c.name {
        Some(name) => (name.clone(), t.ink),
        None => (tr("No mod recognised").to_string(), t.faint),
    };
    let said = tr!(
        "{}, logged {}",
        tr_n!(c.kinds, "{} error", "{} errors"),
        tr_count!(c.times, "{} time", "{} times", thousands(c.times))
    );
    let pick = c.name.clone();
    atlas::item(
        &format!("logs-culprit-{at}"),
        tr!("{}: {}", name, said),
        s.logs.culprit == Some(at),
    )
    .role("option")
    .h(culprit_h())
    .help(tr("Show its errors"))
    .on_press(move |s: &mut App| act(s, Action::LogsOnlyMod { name: pick.clone() }))
    .child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(
                text(name)
                    .font(k.ty.text_small_medium)
                    .color(tone)
                    .truncate(),
            )
            .child(text(said).font(k.ty.text_small).color(t.sub).truncate()),
    )
    .child(atlas::pill(
        &format!("logs-culprit-count-{at}"),
        Tone::Error,
        thousands(c.times),
    ))
}

fn group_row(s: &App, at: usize, k: &Kit) -> El {
    let Some(g) = s.logs.loaded.as_ref().and_then(|l| l.groups.get(at)) else {
        return el().h(group_h());
    };
    let t = atlas::t();
    let selected = s.logs.group == Some(at);
    let where_ = match (g.mods.first(), g.mods.len()) {
        (Some(name), 1) => tr!("→ {}", name),
        (Some(name), n) => tr!("→ {} +{}", name, n - 1),
        (None, _) => tr!("line {}", g.line + 1),
    };
    let tone = if g.mods.is_empty() { t.faint } else { t.sub };
    // The title bold, the rest of its first line under it, where it points and its look-alikes.
    let (title, said) = g.title_and_detail();
    let said = (!said.is_empty()).then(|| {
        text(cut(said, LISTED_CHARS).into_owned())
            .font(k.ty.text_small)
            .color(t.sub)
            .truncate()
    });
    let more = s.logs.run(at).map(|(more, open)| {
        let said = tr_n!(more, "{} more like it", "{} more like it");
        let chevron = if open {
            &lucide::CHEVRON_DOWN
        } else {
            &lucide::CHEVRON_RIGHT
        };
        row()
            .key(format!("logs-more-{at}"))
            .role("button")
            .label(said.clone())
            .help(tr(
                "Later errors that differ from this one only in their last word",
            ))
            .gap(4.0)
            .center_y()
            .child(icon(chevron, 11.0).color(t.faint))
            .child(text(said).font(k.ty.text_small).color(t.sub))
            .on_press(move |s: &mut App| act(s, Action::LogsToggleRun { at }))
    });
    atlas::item(
        &format!("logs-group-{at}"),
        tr!("{} times: {}", g.count, cut(&g.head, 120)),
        selected,
    )
    .role("option")
    .h(group_h())
    .gap(10.0)
    .child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(0.0)
            .child(
                text(cut(title, LISTED_CHARS).into_owned())
                    .font(k.ty.text_small_medium)
                    .color(t.ink)
                    .truncate(),
            )
            .children(said)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text(where_)
                            .font(k.ty.text_small)
                            .color(tone)
                            .shrink()
                            .truncate(),
                    )
                    .children(more),
            ),
    )
    .child(atlas::pill(
        &format!("logs-count-{at}"),
        Tone::Error,
        tr!("×{}", thousands(g.count)),
    ))
    .on_press(move |s: &mut App| act(s, Action::LogsSelectGroup { at }))
}

/// The evidence reader for the selected error. Direct evidence is what the log logged; possible
/// sources are clues that don't establish a cause; unknowns say what the log can't tell.
fn problem(s: &App, loaded: &Loaded, k: &Kit, narrow: bool) -> El {
    let pane = col()
        .key("logs-problem")
        .role("region")
        .label(tr("Selected problem"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default());
    let pane = if narrow { pane.w_full() } else { pane.h_full() };
    let picked = s
        .logs
        .group
        .and_then(|at| loaded.groups.get(at).map(|g| (at, g)));
    let Some((at, g)) = picked else {
        return pane.child(atlas::empty(
            "logs-problem-empty",
            &lucide::LIST,
            tr("Select a problem to read it whole"),
            tr("Select an error to see its evidence and possible sources."),
            None,
        ));
    };
    let (title, _) = g.title_and_detail();
    let line = g.line + 1;
    let sources = crate::logs::sources(g);
    let added = crate::logs::added_evidence(&s.logs, g);
    let t = atlas::t();

    // Direct evidence: the title, how often and first where, the line as logged, its trace.
    // One selection across the logged line and every frame of the trace, as in a document.
    let mut direct = col()
        .key("logs-evidence-text")
        .w_full()
        .gap(12.0)
        .selection_group(true)
        .child(atlas::label(tr("Direct evidence")).key("logs-evidence-direct"))
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(caption("logs-problem-logged-title", tr("Logged"), k))
                .child(
                    text(crate::logs::breakable(g.head.trim_end()))
                        .key("logs-problem-logged")
                        .font(k.ty.mono)
                        .color(t.ink)
                        .wrap()
                        .selectable(true),
                ),
        );
    if !g.trace.is_empty() {
        direct = direct.child(trace_block(s, g, k));
    }

    // Possible sources: clues the log points at. Each may be the cause, and none is proof.
    let mut possible = col()
        .w_full()
        .gap(8.0)
        .child(atlas::label(tr("Possible sources")).key("logs-evidence-sources"));
    if !g.mods.is_empty() {
        possible = possible.child(caption(
            "logs-problem-mods",
            tr("Mods this error points at"),
            k,
        ));
        for (at, name) in g.mods.iter().enumerate() {
            possible = possible.child(mod_row(s, g, at, name, k));
        }
    }
    if !sources.is_empty() {
        possible = possible.child(
            text(tr!(
                "Possible sources · {}. Cause unknown.",
                sources.join(", ")
            ))
            .key("logs-source-hints")
            .font(k.ty.text_small)
            .color(t.sub)
            .wrap(),
        );
    }
    if let Some(id) = added {
        possible = possible.child(
            text(tr!(
                "{} was added since the last clean launch and appears in this error. Cause unknown.",
                id
            ))
            .key("logs-added-evidence")
            .font(k.ty.text_small)
            .color(t.ink)
            .wrap(),
        );
    }

    // Unknown: what this log can't tell, said as unknown rather than guessed.
    let mut unknown = col()
        .w_full()
        .gap(6.0)
        .child(atlas::label(tr("Unknown")).key("logs-evidence-unknown"))
        .child(
            text(tr(
                "The log does not establish the cause. Possible sources are not confirmed.",
            ))
            .font(k.ty.text_small)
            .color(t.sub)
            .wrap(),
        );
    if g.mods.is_empty() {
        unknown = unknown.child(
            text(tr("None recognised"))
                .key("logs-problem-none")
                .font(k.ty.text_small)
                .color(t.sub)
                .help(tr(
                    "No loaded mod's code is in the stack trace, and the error names no mod's package ID or Workshop folder.",
                ))
                .wrap(),
        );
    }
    if g.trace.is_empty() {
        unknown = unknown.child(
            text(tr("No stack trace was logged."))
                .font(k.ty.text_small)
                .color(t.sub)
                .wrap(),
        );
    }
    if loaded.version.is_none() {
        unknown = unknown.child(
            text(tr("The game version wasn't logged."))
                .font(k.ty.text_small)
                .color(t.sub)
                .wrap(),
        );
    }

    pane.child(
        col()
            .w_full()
            .gap(20.0)
            .padding(24.0)
            .child(
                text(crate::logs::breakable(title))
                    .key("logs-problem-title")
                    .font(atlas::heading_style())
                    .color(t.ink)
                    .wrap(),
            )
            .child(
                atlas::meta(tr_count!(
                    g.count,
                    "{} time, first at line {}",
                    "{} times, first at line {}",
                    thousands(g.count),
                    thousands(line)
                ))
                .key("logs-problem-count"),
            )
            .child(problem_actions(at))
            .child(direct)
            .child(possible)
            .child(unknown),
    )
}

/// A small caption over a block of evidence.
fn caption(key: &str, says: &str, k: &Kit) -> El {
    text(says)
        .key(key)
        .font(k.ty.text_small_medium)
        .color(atlas::t().sub)
}

/// The selected error's actions: its first line in the log, its report, and the assistant.
fn problem_actions(at: usize) -> El {
    row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .center_y()
        .child(
            atlas::button(
                "logs-problem-show",
                tr("Show in log"),
                Kind::Primary,
                Some(&lucide::SCROLL),
            )
            .on_press(|s: &mut App| act(s, Action::LogsSource))
            .help(tr("Brings its first line into view in the log")),
        )
        .child(
            atlas::button(
                "logs-copy-trace",
                tr("Copy report"),
                Kind::Secondary,
                Some(&lucide::COPY),
            )
            .on_press_tx(|s: &mut App, tx: &mut Tx| {
                super::lists::act_copying(s, Action::LogsCopyTrace, tx)
            })
            .help(tr(
                "The error, its stack trace, the game version and the likely mod, as text.",
            )),
        )
        .child(
            atlas::button(
                "logs-ask-assistant",
                tr("Ask the assistant"),
                Kind::Secondary,
                Some(&lucide::SPARKLES),
            )
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::AssistantAskAbout {
                        about: crate::assistant::chat::About::LogGroup,
                        name: at.to_string(),
                    },
                )
            })
            .help(tr(
                "Open the assistant with this error attached to your next question.",
            )),
        )
}

/// A mod the error points at, with its package ID and a way to its Mods row.
fn mod_row(s: &App, g: &Group, at: usize, name: &String, k: &Kit) -> El {
    let id = g.ids.get(at).filter(|id| !id.is_empty()).cloned();
    let pick = name.clone();
    let go = atlas::button(
        &format!("logs-go-mod-{at}"),
        tr("Go to mod"),
        Kind::Quiet,
        None,
    )
    .help(tr!("Select {} on the Mods screen", name));
    let go = if s.find(name).is_some() {
        go.on_press_tx(move |s: &mut App, tx: &mut Tx| {
            super::go(s, Action::LogsGoToMod { name: pick.clone() }, tx)
        })
    } else {
        go.disabled(true).opacity(0.45)
    };
    row()
        .key(format!("logs-problem-mod-{at}"))
        .w_full()
        .min_h(atlas::control_height())
        .gap(8.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(name.clone())
                        .font(k.ty.text_small_medium)
                        .color(atlas::t().ink)
                        .truncate(),
                )
                .children(id.map(|id| {
                    text(id)
                        .font(k.ty.text_small)
                        .color(atlas::t().faint)
                        .truncate()
                })),
        )
        .child(go)
}

/// The stack trace, with its wrap switch; the lines past `TRACE_SHOWN` are counted, not shown.
fn trace_block(s: &App, g: &Group, k: &Kit) -> El {
    let t = atlas::t();
    let wrap = s.logs.wrap_trace;
    let more = g.trace.len().saturating_sub(TRACE_SHOWN);
    let lines =
        g.trace
            .iter()
            .take(TRACE_SHOWN)
            .enumerate()
            .fold(col().w_full(), |c, (i, line)| {
                let line = text(if wrap {
                    crate::logs::breakable(line.trim_end())
                } else {
                    line.trim_end().to_string()
                })
                .key(format!("logs-trace-{i}"))
                .font(k.ty.mono)
                .color(t.sub)
                .selectable(true);
                c.child(if wrap { line.wrap() } else { line.truncate() })
            });
    col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(caption("logs-problem-trace-title", tr("Stack trace"), k))
                .child(el().grow(1.0))
                .child(
                    super::leading_switch("logs-wrap-trace", wrap, tr("Wrap lines"), k, move |s| {
                        act(s, Action::LogsWrapTrace { on: !wrap })
                    })
                    .help(tr("Wrap long lines in the stack trace")),
                ),
        )
        .child(
            col()
                .key("logs-problem-trace")
                .w_full()
                .padding(10.0)
                .radius(8.0)
                .fill(t.well)
                .child(lines)
                .children(
                    (more > 0).then(|| atlas::meta(tr_n!(more, "{} more line", "{} more lines"))),
                ),
        )
}

// ---- Raw log ----

/// The raw log: its filter, the lines, and the selected line whole.
fn raw(s: &App, loaded: &Loaded, k: &Kit) -> El {
    col()
        .key("logs-right")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(filter_bar(s, loaded, k))
        .child(lines(s, k))
        .child(detail(s, loaded, k))
}

fn filter_bar(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let narrow = atlas::narrow(s);
    let t = atlas::t();
    let mut builder = TextInput::new(&s.logs.filter)
        .placeholder(tr("Filter the log"))
        .label(tr("Filter the log"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .height(atlas::control_height())
        .width(Some(scaled(if narrow { 200.0 } else { 320.0 })))
        .on_edit(|s: &mut App| &mut s.logs.filter)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.logs.filter.text.clone();
            act(s, Action::LogsFilter { text });
        });
    if !s.logs.filter.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        builder = builder.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::LogsFilter {
                    text: String::new(),
                },
            )
        });
    }
    let input = builder.build(k).key("logs-filter");
    let shown = s.logs.rows();
    let said = if s.logs.is_filtering() {
        tr("Filtering…").to_string()
    } else if s.logs.filter.text.is_empty() {
        tr!("{} lines", thousands(loaded.lines()))
    } else {
        tr!(
            "{} of {} lines",
            thousands(shown),
            thousands(loaded.lines())
        )
    };
    let wrap = s.logs.wrap_lines;
    row()
        .key("logs-filter-bar")
        .w_full()
        .h(atlas::control_height() + 8.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(input)
        // Narrow, the header already says how many lines there are: only a filter's count stays.
        .children(
            (!narrow || s.logs.is_filtering() || !s.logs.filter.text.is_empty()).then(|| {
                text(said)
                    .key("logs-shown")
                    .font(k.ty.text_small)
                    .color(t.sub)
                    .shrink()
                    .truncate()
            }),
        )
        .child(el().grow(1.0))
        .child(
            super::leading_switch(
                "logs-wrap-lines-track",
                wrap,
                tr("Wrap lines"),
                k,
                move |s| act(s, Action::LogsWrapLines { on: !wrap }),
            )
            .key("logs-wrap-lines")
            .help(tr("Wrap long lines in the log")),
        )
}

fn lines(s: &App, k: &Kit) -> El {
    let rows = s.logs.rows();
    let kit = k.clone();
    // A virtual row is a block of lines: Rune keeps a key per virtual row and walks them all
    // whenever the rows change, so landing a filter on a 200,000-line log re-keys 6,250 blocks
    // rather than 200,000 lines (27 ms a filter in release, before).
    let list = col()
        .key("logs-lines-rows")
        .w_full()
        .growth(GrowthSpec::default())
        // Keys change only when the rows do, so a commit never walks the blocks to find out.
        .virtual_rows_version((
            s.logs.revision,
            s.settings.prefs.language.as_deref(),
            ROWS,
            scale_bits(),
        ))
        // Wrapped, this is only the estimate: a block built is measured.
        // Every block but the last is full; a known height lets a jump land exactly.
        .virtual_row_heights(|s: &App, b| block_lines(s, b).len() as f32 * line_h())
        .virtual_row_heights_version((s.logs.revision, scale_bits()))
        .virtual_rows(
            rows.div_ceil(BLOCK),
            block_h(),
            |s: &App, b| {
                #[cfg(test)]
                work::keyed();
                Cow::Owned(block_key(s, b))
            },
            move |s: &App, b| block(s, b, &kit),
        );
    let viewport = col()
        .key("logs-lines")
        .role("listbox")
        .label(tr("Log lines"))
        .focusable(true)
        .on_key(line_keys)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(atlas::t().well)
        .scroll(ScrollSpec::default())
        .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
        .child(list)
        .scroll_bar(k);
    let none = (rows == 0).then(|| {
        col().w_full().grow(1.0).center().child(
            text(tr!("No line holds {}", format!("{:?}", s.logs.filter.text)))
                .font(k.ty.text_small)
                .color(atlas::t().sub),
        )
    });
    match none {
        Some(none) => none,
        None => viewport,
    }
}

fn tone(level: Option<Level>) -> Color {
    let t = atlas::t();
    match level {
        Some(Level::Error) => t.error,
        Some(Level::Warning) => t.warn,
        None => t.ink,
    }
}

/// RimStack's E and W beside a line, so its level isn't told by colour alone.
fn marker(level: Option<Level>, k: &Kit) -> El {
    let t = atlas::t();
    let slot = row().w(scaled(16.0)).h(scaled(16.0)).radius(4.0).center();
    let (mark, said, colour) = match level {
        Some(Level::Error) => (tr("E"), tr("Error"), t.error),
        Some(Level::Warning) => (tr("W"), tr("Warning"), t.warn),
        None => return slot,
    };
    let slot = match level {
        Some(Level::Error) => slot.fill(colour.alpha(0.14)),
        _ => slot,
    };
    slot.label(said)
        .child(text(mark).font(k.ty.text_small_medium).color(colour))
}

/// Lines a block of rows holds, by row: `BLOCK` of them, fewer in the last.
fn block_lines(s: &App, b: usize) -> std::ops::Range<usize> {
    let rows = s.logs.rows();
    (b * BLOCK).min(rows)..((b + 1) * BLOCK).min(rows)
}

/// A block's key holds the rows' revision: after a filter its rows are other lines.
fn block_key(s: &App, b: usize) -> String {
    format!("logs-block-{}-{b}", s.logs.revision)
}

/// Where a revealed line lives: its block, then the line inside it (`row/mark`, which Rune
/// lands even while the block isn't built).
pub fn line_key(s: &App, line: usize) -> Option<String> {
    let row = s.logs.row_of(line)?;
    Some(format!("{}/log-{line}", block_key(s, row / BLOCK)))
}

fn block(s: &App, b: usize, k: &Kit) -> El {
    block_lines(s, b)
        .filter_map(|row| s.logs.line_at(row))
        .fold(col().w_full(), |c, line| c.child(line_row(s, line, k)))
}

fn drag_line(s: &mut App, from: usize, drag: &Drag, tx: &mut Tx) {
    let mods = drag.press_mods();
    // Modifier clicks and touch retain their usual press and scroll behavior.
    if mods.shift || mods.ctrl || mods.cmd || drag.touch() || drag.cancelled() {
        return;
    }
    if drag.phase == Phase::Down {
        act(
            s,
            Action::LogsSelectRange {
                from: from + 1,
                to: from + 1,
            },
        );
        return;
    }
    let [x, y] = drag.window_point();
    tx.element_at_in_with(
        "logs-lines-rows",
        x,
        y,
        rune::Pick::default().interactive(true),
        move |s: &mut App, hit, _| {
            // Hit-test the drawn row so this also works with wrapped lines and virtual blocks.
            let to = hit
                .as_ref()
                .and_then(|hit| hit.key())
                .and_then(|key| key.strip_prefix("log-"))
                .and_then(|line| line.parse::<usize>().ok());
            if let Some(to) = to
                && s.logs.line != Some(to)
            {
                act(
                    s,
                    Action::LogsSelectRange {
                        from: from + 1,
                        to: to + 1,
                    },
                );
            }
        },
    );
}

fn line_row(s: &App, line: usize, k: &Kit) -> El {
    #[cfg(test)]
    work::built();
    let Some(loaded) = s.logs.loaded.as_ref() else {
        return el().h(line_h());
    };
    let t = atlas::t();
    let level = loaded.level(line);
    let colour = tone(level);
    let selected = s.logs.is_selected(line);
    let wrap = s.logs.wrap_lines;
    let said = if wrap {
        let said = cut(loaded.line(line), WRAPPED_CHARS);
        text(crate::logs::breakable(&said))
            .font(k.ty.mono)
            .color(colour)
            .grow(1.0)
            .min_w(0.0)
            .wrap()
    } else {
        text(cut(loaded.line(line), LISTED_CHARS).into_owned())
            .font(k.ty.mono)
            .color(colour)
            .shrink()
            .truncate()
    };
    let mut r = row()
        .key(format!("log-{line}"))
        .role("option")
        .a11y_selected(selected)
        .w_full()
        .min_h(line_h())
        .pr(12.0)
        .gap(10.0)
        .hover(t.hover)
        .child(
            row()
                .w(scaled(NUMBERS))
                .justify_end()
                .child(text((line + 1).to_string()).font(k.ty.mono).color(t.faint)),
        )
        .child(marker(level, k))
        .child(said)
        .on_drag(move |s: &mut App, drag, tx| drag_line(s, line, drag, tx))
        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
            let held = tx.mods();
            let how = if held.shift {
                LineSelection::Range
            } else if held.ctrl || held.cmd {
                LineSelection::Toggle
            } else {
                LineSelection::Only
            };
            act(
                s,
                Action::LogsSelectLine {
                    line: line + 1,
                    how,
                },
            );
        })
        .on_secondary_press(move |s: &mut App, press, tx| {
            act(
                s,
                Action::LogsSelectLine {
                    line: line + 1,
                    how: Default::default(),
                },
            );
            menus::line_context(s, line, press, tx);
        });
    // One line sits on the row's middle; a wrapped one reads from the top.
    r = if wrap {
        r.py(2.0)
    } else {
        r.h(line_h()).center_y()
    };
    if selected {
        r = r.fill(t.accent_soft);
    }
    r
}

/// The selected line whole, selectable, for copying.
fn detail(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let t = atlas::t();
    let strip = col()
        .key("logs-detail")
        .role("region")
        .label(tr("Selected line"))
        .w_full()
        .h(scaled(DETAIL))
        .px(16.0)
        .py(8.0)
        .gap(4.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .scroll(ScrollSpec::default());
    let Some(line) = s.logs.line else {
        return strip.child(
            text(tr("Select a line or an error group to read it whole"))
                .font(k.ty.text_small)
                .color(t.faint),
        );
    };
    let level = loaded.level(line);
    let colour = tone(level);
    let at = line + 1;
    let about = match level {
        Some(Level::Error) => tr!("Line {} · error", at),
        Some(Level::Warning) => tr!("Line {} · warning", at),
        None => tr!("Line {}", at),
    };
    let count = s.logs.selection_count();
    strip
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text(about)
                        .key("logs-detail-about")
                        .font(k.ty.text_small_medium)
                        .color(t.sub)
                        .grow(1.0)
                        .truncate(),
                )
                .children((count > 1).then(|| {
                    atlas::button(
                        "logs-copy-selection",
                        tr!("Copy {} lines", count),
                        Kind::Secondary,
                        Some(&lucide::COPY),
                    )
                    .on_press_tx(|s: &mut App, tx: &mut Tx| {
                        super::lists::act_copying(s, Action::LogsCopySelection, tx)
                    })
                })),
        )
        .child(
            text(loaded.line(line).to_string())
                .key("logs-detail-text")
                .font(k.ty.mono)
                .color(colour)
                .wrap()
                .selectable(true),
        )
}

/// What the log list's callbacks did, counted so a test can show the work a frame does doesn't
/// grow with the log. Per thread: Rune builds rows on the thread that runs the frame, and tests
/// run side by side.
#[cfg(test)]
#[test]
fn counts_read_with_thousands_separators() {
    assert_eq!(thousands(0), "0");
    assert_eq!(thousands(999), "999");
    assert_eq!(thousands(200_000), "200,000");
    assert_eq!(thousands(1_234_567), "1,234,567");
}

#[cfg(test)]
pub mod work {
    use std::cell::Cell;

    thread_local! {
        static KEYED: Cell<u64> = const { Cell::new(0) };
        static BUILT: Cell<u64> = const { Cell::new(0) };
    }

    #[derive(Debug)]
    pub struct Work {
        /// Block keys Rune asked for.
        pub keyed: u64,
        /// Line rows built.
        pub built: u64,
    }

    pub fn keyed() {
        KEYED.with(|n| n.set(n.get() + 1));
    }

    pub fn built() {
        BUILT.with(|n| n.set(n.get() + 1));
    }

    /// The work since the last call.
    pub fn take() -> Work {
        Work {
            keyed: KEYED.with(Cell::take),
            built: BUILT.with(Cell::take),
        }
    }
}
