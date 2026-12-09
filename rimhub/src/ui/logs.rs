//! The Logs panel: error groups on the left, the whole log on the right, the selected line in
//! full underneath.
//!
//! Built to stay smooth on a 200,000-line log. Both lists are `virtual_rows` with one fixed row
//! height (given to Rune up front, so it never measures a row it hasn't shown), keyed by line
//! number, and re-keyed only when the rows change (`Logs::revision`). A row cuts its line at
//! `logs::LISTED_CHARS` before it reaches the text shaper; the detail strip wraps it whole.

use crate::language::tr;
use crate::{tr, tr_count, tr_n};
use std::borrow::Cow;

use rimstack_core::rimworld::logs::Level;
use rune::{Color, El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar,
    SegmentedControl, Switch, TextInput,
};

use super::{act, lucide};
use crate::app::{Action, App};
use crate::launches::Pick;
use crate::logs::{LISTED_CHARS, Loaded, View, cut};

/// One log line. Fixed, so a jump lands exactly and nothing is measured ahead.
pub const LINE: f32 = 20.0;
/// Lines in one virtual row of the log.
const BLOCK: usize = 32;
/// An error group's row: its title, the rest of its first line, where it points.
const GROUP: f32 = 62.0;
/// A mod's row in the Mods view.
const CULPRIT: f32 = 50.0;
/// How many lines of a problem's stack trace its pane shows.
const TRACE_SHOWN: usize = 60;
/// The selected problem's pane.
const PROBLEM: f32 = 340.0;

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
    let Some(loaded) = &s.logs.loaded else {
        return empty(s, k);
    };
    let launches = super::launches::column(s, k);
    let main = row()
        .key("logs-main")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .children(launches);
    let main = match s.logs.record_shown() {
        Some(launch) => main.child(super::launches::record(s, launch, k)),
        None => main
            .child(groups(s, loaded, k))
            .child(
                col()
                    .key("logs-right")
                    .grow(1.0)
                    .min_w(0.0)
                    .h_full()
                    .min_h(0.0)
                    .child(filter_bar(s, loaded, k))
                    .child(lines(s, k))
                    .child(detail(s, loaded, k)),
            )
            .child(problem(s, loaded, k)),
    };
    col()
        .key("logs")
        .w_full()
        .min_h(0.0)
        .child(header(s, loaded, k))
        .child(main)
}

fn buttons(s: &App, k: &Kit) -> El {
    let game = Button::new(tr("Open game log"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .disabled(s.game.is_none() || s.logs.is_reading())
        .on_press(|s: &mut App| act(s, Action::LogsOpen { path: None }))
        .build(k)
        .key("logs-open")
        .help(match s.game {
            Some(_) => tr("Read the newest log the game wrote"),
            None => tr("Made-up mods have no game log: start with --installed"),
        });
    let sample = Button::new(tr("Sample log"))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(s.logs.is_reading())
        .on_press(|s: &mut App| act(s, Action::LogsGenerate { lines: 200_000 }))
        .build(k)
        .key("logs-sample")
        .help(tr("A made-up 200,000-line log, to try the panel on"));
    row().gap(6.0).center_y().child(game).child(sample)
}

fn empty(s: &App, k: &Kit) -> El {
    let says = if s.logs.is_reading() {
        tr("Reading the log…")
    } else {
        tr("No log is open")
    };
    col()
        .key("logs-empty")
        .w_full()
        .center()
        .gap(12.0)
        .padding(24.0)
        .child(text(says).font(k.ty.ui_medium).color(k.c.text_base))
        .child(
            text(tr("Open the game's newest log, or a sample one."))
                .font(k.ty.ui)
                .color(k.c.text_muted),
        )
        .child(buttons(s, k))
}

fn header(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let reading = s.logs.is_reading().then(|| {
        text(tr("Reading…"))
            .font(k.ty.small_medium)
            .color(k.c.text_accent)
    });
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
    let title = match (launch, when) {
        (Some(launch), Some(when)) => tr!("{} · {}", launch, when),
        (Some(launch), None) => launch,
        (None, Some(when)) => when,
        (None, None) => loaded.name.clone(),
    };
    // Every count named, so none reads as another: the different errors are what the Errors
    // tab, the launches and the screen's tab show.
    let version = loaded
        .version
        .as_ref()
        .map(|v| format!("RimWorld {v} · "))
        .unwrap_or_default();
    let summary = tr!(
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
        (
            tr("No log was kept for this launch").to_string(),
            String::new(),
        )
    } else {
        (summary, loaded.name.clone())
    };
    let facts = col()
        .gap(2.0)
        .shrink()
        .min_w(0.0)
        .child(
            text(title)
                .key("logs-title")
                .font(k.ty.ui_medium)
                .color(k.c.text_strong)
                .truncate(),
        )
        .child(
            row()
                .gap(10.0)
                .min_w(0.0)
                .center_y()
                .child(
                    text(summary)
                        .key("logs-summary")
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .truncate(),
                )
                .child(
                    text(path)
                        .key("logs-path")
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .shrink()
                        .truncate(),
                ),
        );
    row()
        .key("logs-header")
        .w_full()
        .h(54.0)
        .px(14.0)
        .gap(12.0)
        .center_y()
        .border(1.0, k.c.border_weak)
        .child(facts)
        .child(el().grow(1.0))
        .children(reading)
        .children(hunt(s, k))
        .child(buttons(s, k))
}

/// RimStack's "Find the broken mod" beside the log: a log full of errors is where the hunt
/// starts. Not offered while one runs.
fn hunt(s: &App, k: &Kit) -> Option<El> {
    s.hunt.is_none().then(|| {
        Button::new(tr("Find the broken mod"))
            .icon(&lucide::SEARCH)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::HuntStart))
            .build(k)
            .key("logs-hunt")
            .help(format!(
                "{}. {}",
                tr("Find the broken mod"),
                tr("Deactivates half of the mods; you play and say whether it still breaks. This repeats until one mod is left. Your list is kept and comes back at the end.")
            ))
    })
}

fn groups(s: &App, loaded: &Loaded, k: &Kit) -> El {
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
    let head = row()
        .key("logs-groups-head")
        .w_full()
        .h(40.0)
        .px(10.0)
        .center_y()
        .child(picker);
    let body = match view {
        View::Errors => col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .children(narrowed(s, k))
            .child(group_list(s, loaded, k)),
        View::Mods => culprit_list(s, loaded, k),
    };
    col()
        .key("logs-groups-side")
        .w(300.0)
        .h_full()
        .min_h(0.0)
        .border(1.0, k.c.border_weak)
        .child(head)
        .child(body)
}

fn group_list(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let n = s.logs.listed().len();
    if loaded.groups.is_empty() {
        return col().w_full().grow(1.0).center().padding(16.0).child(
            text(tr("No errors in this log"))
                .font(k.ty.ui)
                .color(k.c.text_faint),
        );
    }
    let kit = k.clone();
    let list = col()
        .key("logs-groups-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.logs.groups_revision, s.settings.prefs.language.as_deref()))
        .virtual_row_heights(|_: &App, _| GROUP)
        .virtual_row_heights_version(s.logs.groups_revision)
        .virtual_rows(
            n,
            GROUP,
            |s: &App, row| {
                let at = s.logs.listed().get(row).copied().unwrap_or(usize::MAX);
                Cow::Owned(format!("logs-group-{at}"))
            },
            move |s: &App, row| match s.logs.listed().get(row) {
                Some(&at) => group_row(s, at, &kit),
                None => el().h(GROUP),
            },
        );
    col()
        .key("logs-groups")
        .role("listbox")
        .label(tr("Error groups"))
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
    let (name, tone) = match only {
        Some(name) => (name.clone(), k.c.text_base),
        None => (tr("No mod recognised").to_string(), k.c.text_muted),
    };
    let go = only
        .clone()
        .filter(|name| s.find(name).is_some())
        .map(|name| {
            Button::new(tr("Go to mod"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    super::go(s, Action::LogsGoToMod { name: name.clone() }, tx)
                })
                .build(k)
                .key("logs-only-go")
        });
    let clear = IconButton::new(&super::icons::CLOSE)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Show every error"))
        .on_press(|s: &mut App| act(s, Action::LogsEveryMod))
        .build(k)
        .key("logs-only-clear");
    Some(
        row()
            .key("logs-only")
            .role("status")
            .label(tr!("Only the errors of {}", name))
            .w_full()
            .h(34.0)
            .pl(12.0)
            .pr(6.0)
            .gap(6.0)
            .center_y()
            .fill(k.c.layer_01)
            .child(icon(&super::lucide::PACKAGE, 13.0).color(k.c.icon_muted))
            .child(
                text(name)
                    .font(k.ty.small_medium)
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
        return col().w_full().grow(1.0).center().padding(16.0).child(
            text(tr("No errors in this log"))
                .font(k.ty.ui)
                .color(k.c.text_faint),
        );
    }
    let kit = k.clone();
    let list = col()
        .key("logs-culprits-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.logs.groups_revision, s.settings.prefs.language.as_deref()))
        .virtual_row_heights(|_: &App, _| CULPRIT)
        .virtual_row_heights_version(s.logs.groups_revision)
        .virtual_rows(
            n,
            CULPRIT,
            |_: &App, at| Cow::Owned(format!("logs-culprit-{at}")),
            move |s: &App, at| culprit_row(s, at, &kit),
        );
    col()
        .key("logs-culprits")
        .role("listbox")
        .label(tr("Mods the errors point at"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar(k)
}

fn culprit_row(s: &App, at: usize, k: &Kit) -> El {
    let Some(c) = s.logs.culprits().get(at) else {
        return el().h(CULPRIT);
    };
    let (name, tone) = match &c.name {
        Some(name) => (name.clone(), k.c.text_base),
        None => (tr("No mod recognised").to_string(), k.c.text_muted),
    };
    let said = tr!(
        "{}, logged {}",
        tr_n!(c.kinds, "{} error", "{} errors"),
        tr_count!(c.times, "{} time", "{} times", thousands(c.times))
    );
    let pick = c.name.clone();
    row()
        .key(format!("logs-culprit-{at}"))
        .role("option")
        .label(tr!("{}: {}", name, said))
        .help(tr("Show its errors"))
        .w_full()
        .h(CULPRIT)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .hover(k.c.hover)
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text(name).font(k.ty.small_medium).color(tone).truncate())
                .child(
                    text(said)
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint)
                        .truncate(),
                ),
        )
        .child(
            row()
                .min_w(44.0)
                .h(20.0)
                .px(6.0)
                .center()
                .radius(10.0)
                .fill(k.c.danger.bg)
                .child(
                    text(thousands(c.times))
                        .font(k.ty.text_xsmall_medium)
                        .color(k.c.danger.fg),
                ),
        )
        .on_press(move |s: &mut App| act(s, Action::LogsOnlyMod { name: pick.clone() }))
}

fn group_row(s: &App, at: usize, k: &Kit) -> El {
    let Some(g) = s.logs.loaded.as_ref().and_then(|l| l.groups.get(at)) else {
        return el().h(GROUP);
    };
    let selected = s.logs.group == Some(at);
    let (where_, tone) = match (g.mods.first(), g.mods.len()) {
        (Some(name), 1) => (tr!("→ {}", name), k.c.text_accent),
        (Some(name), n) => (tr!("→ {} +{}", name, n - 1), k.c.text_accent),
        (None, _) => (tr!("line {}", g.line + 1), k.c.text_faint),
    };
    // RimStack's problem: a bold title, the rest of the line muted under it, how often.
    let (title, said) = g.title_and_detail();
    let said = (!said.is_empty()).then(|| {
        text(cut(said, LISTED_CHARS).into_owned())
            .font(k.ty.text_xsmall)
            .color(k.c.text_muted)
            .truncate()
    });
    let mut r = row()
        .key(format!("logs-group-{at}"))
        .role("option")
        .label(tr!("{} times: {}", g.count, cut(&g.head, 120)))
        .a11y_selected(selected)
        .w_full()
        .h(GROUP)
        .pl(12.0)
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .hover(k.c.hover)
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(cut(title, LISTED_CHARS).into_owned())
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong)
                        .truncate(),
                )
                .children(said)
                .child(text(where_).font(k.ty.text_xsmall).color(tone).truncate()),
        )
        .child(
            row()
                .min_w(36.0)
                .h(20.0)
                .px(6.0)
                .center()
                .radius(10.0)
                .fill(k.c.danger.bg)
                .child(
                    text(tr!("×{}", thousands(g.count)))
                        .font(k.ty.text_xsmall_medium)
                        .color(k.c.danger.fg),
                ),
        )
        .on_press(move |s: &mut App| act(s, Action::LogsSelectGroup { at }));
    if selected {
        r = r.fill(k.c.bg_accent.alpha(0.28));
    }
    r
}

fn filter_bar(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let mut builder = TextInput::new(&s.logs.filter)
        .placeholder(tr("Filter the log"))
        .label(tr("Filter the log"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(Some(280.0))
        .on_edit(|s: &mut App| &mut s.logs.filter)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.logs.filter.text.clone();
            act(s, Action::LogsFilter { text });
        });
    if !s.logs.filter.text.is_empty() {
        builder = builder.clear_button();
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
    row()
        .key("logs-filter-bar")
        .w_full()
        .h(44.0)
        .px(10.0)
        .gap(12.0)
        .center_y()
        .child(input)
        .child(
            text(said)
                .key("logs-shown")
                .font(k.ty.small)
                .color(k.c.text_faint),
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
        .virtual_rows_version((s.logs.revision, s.settings.prefs.language.as_deref()))
        // Every block but the last is full; a known height lets a jump land exactly.
        .virtual_row_heights(|s: &App, b| block_lines(s, b).len() as f32 * LINE)
        .virtual_row_heights_version(s.logs.revision)
        .virtual_rows(
            rows.div_ceil(BLOCK),
            BLOCK as f32 * LINE,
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
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(k.c.bg_deep)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar(k);
    let none = (rows == 0).then(|| {
        col().w_full().grow(1.0).center().child(
            text(tr!("No line holds {}", format!("{:?}", s.logs.filter.text)))
                .font(k.ty.ui)
                .color(k.c.text_faint),
        )
    });
    match none {
        Some(none) => none,
        None => viewport,
    }
}

fn tone(level: Option<Level>, k: &Kit) -> (Color, Color) {
    match level {
        Some(Level::Error) => (k.c.danger.fg, k.c.danger.fg),
        Some(Level::Warning) => (k.c.warning.fg, k.c.warning.fg),
        None => (
            Color {
                a: 0.0,
                ..k.c.bg_deep
            },
            k.c.text_base,
        ),
    }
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

fn line_row(s: &App, line: usize, k: &Kit) -> El {
    #[cfg(test)]
    work::built();
    let Some(loaded) = s.logs.loaded.as_ref() else {
        return el().h(LINE);
    };
    let level = loaded.level(line);
    let (stripe, colour) = tone(level, k);
    let selected = s.logs.line == Some(line);
    let mut r = row()
        .key(format!("log-{line}"))
        .role("option")
        .a11y_selected(selected)
        .w_full()
        .h(LINE)
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .hover(k.c.hover)
        .child(el().w(3.0).h_full().fill(stripe))
        .child(
            row().w(56.0).justify_end().child(
                text((line + 1).to_string())
                    .font(k.ty.mono)
                    .color(k.c.text_faint),
            ),
        )
        .child(
            text(cut(loaded.line(line), LISTED_CHARS).into_owned())
                .font(k.ty.mono)
                .color(colour)
                .shrink()
                .truncate(),
        )
        .on_press(move |s: &mut App| act(s, Action::LogsSelectLine { line: line + 1 }));
    if selected {
        r = r.fill(k.c.bg_accent.alpha(0.28));
    }
    r
}

/// The selected line whole and wrapped. A problem's whole story is in its pane beside the log.
fn detail(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let strip = col()
        .key("logs-detail")
        .role("region")
        .label(tr("Selected line"))
        .w_full()
        .h(96.0)
        .px(12.0)
        .py(8.0)
        .gap(4.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .scroll(ScrollSpec::default());
    let Some(line) = s.logs.line else {
        return strip.child(
            text(tr("Select a line or an error group to read it whole"))
                .font(k.ty.small)
                .color(k.c.text_faint),
        );
    };
    let level = loaded.level(line);
    let (_, colour) = tone(level, k);
    let at = line + 1;
    let about = match level {
        Some(Level::Error) => tr!("Line {} · error", at),
        Some(Level::Warning) => tr!("Line {} · warning", at),
        None => tr!("Line {}", at),
    };
    strip
        .child(
            text(about)
                .key("logs-detail-about")
                .font(k.ty.small_medium)
                .color(k.c.text_muted)
                .truncate(),
        )
        .child(
            text(loaded.line(line).to_string())
                .key("logs-detail-text")
                .font(k.ty.mono)
                .color(colour)
                .wrap(),
        )
}

fn section(words: &str, key: &str, k: &Kit) -> El {
    text(words)
        .key(key.to_string())
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
}

/// The selected problem, as RimStack shows it beside its errors: its title, how often and
/// first where, the way to it in the log and a report to paste, the mods it points at, the line
/// logged and its stack trace.
fn problem(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let pane = col()
        .key("logs-problem")
        .role("region")
        .label(tr("Selected problem"))
        .w(PROBLEM)
        .h_full()
        .min_h(0.0)
        .border(1.0, k.c.border_weak)
        .scroll(ScrollSpec::default());
    let Some(g) = s.logs.group.and_then(|at| loaded.groups.get(at)) else {
        return pane.child(
            col().w_full().padding(16.0).child(
                text(tr("Select a problem to read it whole"))
                    .font(k.ty.small)
                    .color(k.c.text_faint)
                    .wrap(),
            ),
        );
    };
    let (title, _) = g.title_and_detail();
    let line = g.line + 1;
    let buttons = row()
        .gap(6.0)
        .flex_wrap()
        .child(
            Button::new(tr("Show in log"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| act(s, Action::LogsSelectLine { line }))
                .build(k)
                .key("logs-problem-show")
                .help(tr("Brings its first line into view in the log")),
        )
        .child(
            Button::new(tr("Copy report"))
                .icon(&super::lucide::COPY)
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press_tx(|s: &mut App, tx: &mut Tx| {
                    super::lists::act_copying(s, Action::LogsCopyTrace, tx)
                })
                .build(k)
                .key("logs-copy-trace")
                .help(tr(
                    "The error, its stack trace, the game version and the likely mod, as text.",
                )),
        );
    let mods = if g.mods.is_empty() {
        col().child(
            text(tr("None recognised"))
                .key("logs-problem-none")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .help(tr(
                    "No loaded mod's code is in the stack trace, and the error names no mod's package ID or Workshop folder.",
                )),
        )
    } else {
        g.mods
            .iter()
            .enumerate()
            .fold(col().w_full().gap(2.0), |c, (at, name)| {
                let id = g.ids.get(at).filter(|id| !id.is_empty()).cloned();
                let pick = name.clone();
                let go = Button::new(tr("Go to mod"))
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .disabled(s.find(name).is_none())
                    .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                        super::go(s, Action::LogsGoToMod { name: pick.clone() }, tx)
                    })
                    .build(k)
                    .key(format!("logs-go-mod-{at}"))
                    .help(tr!("Select {} on the Mods screen", name));
                c.child(
                    row()
                        .key(format!("logs-problem-mod-{at}"))
                        .w_full()
                        .min_h(34.0)
                        .gap(8.0)
                        .center_y()
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(
                                    text(name.clone())
                                        .font(k.ty.small_medium)
                                        .color(k.c.text_base)
                                        .truncate(),
                                )
                                .children(id.map(|id| {
                                    text(id)
                                        .font(k.ty.text_xsmall)
                                        .color(k.c.text_faint)
                                        .truncate()
                                })),
                        )
                        .child(go),
                )
            })
    };
    let wrap = s.logs.wrap_trace;
    let trace = (!g.trace.is_empty()).then(|| {
        let more = g.trace.len().saturating_sub(TRACE_SHOWN);
        let lines = g
            .trace
            .iter()
            .take(TRACE_SHOWN)
            .fold(col().w_full(), |c, t| {
                let t = text(if wrap {
                    crate::logs::breakable(t.trim_end())
                } else {
                    t.trim_end().to_string()
                })
                .font(k.ty.mono)
                .color(k.c.text_muted);
                c.child(if wrap { t.wrap() } else { t.truncate() })
            });
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .pt(10.0)
                    .center_y()
                    .child(section(tr("Stack trace"), "logs-problem-trace-title", k))
                    .child(el().grow(1.0))
                    .child(
                        Switch::new(wrap)
                            .label(tr("Wrap long lines"))
                            .on_toggle(move |s: &mut App| {
                                act(s, Action::LogsWrapTrace { on: !wrap })
                            })
                            .build(k)
                            .key("logs-wrap-trace")
                            .help(tr("Wrap long lines in the stack trace")),
                    ),
            )
            .child(
                col()
                    .key("logs-problem-trace")
                    .w_full()
                    .padding(10.0)
                    .radius(6.0)
                    .fill(k.c.bg_deep)
                    .child(lines)
                    .children((more > 0).then(|| {
                        text(tr_n!(more, "{} more line", "{} more lines"))
                            .font(k.ty.text_xsmall)
                            .color(k.c.text_faint)
                    })),
            )
    });
    pane.child(
        col()
            .w_full()
            .padding(16.0)
            .gap(6.0)
            .child(
                text(crate::logs::breakable(title))
                    .key("logs-problem-title")
                    .font(k.ty.ui_medium)
                    .color(k.c.text_strong)
                    .wrap(),
            )
            .child(
                text(tr_count!(
                    g.count,
                    "{} time, first at line {}",
                    "{} times, first at line {}",
                    thousands(g.count),
                    thousands(line)
                ))
                .key("logs-problem-count")
                .font(k.ty.small)
                .color(k.c.text_muted),
            )
            .child(row().pt(4.0).child(buttons))
            .child(
                row()
                    .pt(10.0)
                    .child(section(tr("Mods"), "logs-problem-mods", k)),
            )
            .child(mods)
            .child(
                row()
                    .pt(10.0)
                    .child(section(tr("Logged"), "logs-problem-logged-title", k)),
            )
            .child(
                text(crate::logs::breakable(g.head.trim_end()))
                    .key("logs-problem-logged")
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .wrap(),
            )
            .children(trace),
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
