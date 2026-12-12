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
use rune::{
    Color, Drag, DragAutoScroll, El, GrowthSpec, Key, KeyEvent, Phase, ScrollSpec, Tx, col, el,
    icon, row, text,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar,
    SegmentedControl, Switch, TextInput,
};

use super::{act, lucide, menus};
use crate::app::{Action, App};
use crate::launches::Pick;
use crate::logs::{LISTED_CHARS, LineSelection, Loaded, View, cut};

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
/// The error list's width, and the least the log itself may be given before the problem moves
/// from beside it to under it.
const GROUPS: f32 = 300.0;
const GROUPS_NARROW: f32 = 250.0;
const VIEWER_LEAST: f32 = 340.0;

/// Whether the window is too narrow for the log beside both the list and the problem pane.
fn narrow(s: &App) -> bool {
    let scale = s.settings.prefs.ui_scale.max(0.5);
    let side = if s.logs.history.len() == 0 {
        0.0
    } else {
        super::launches::WIDTH
    };
    super::workshop::window_width(s) / scale - side - GROUPS - PROBLEM < VIEWER_LEAST
}
/// How much of a line a wrapped row shows; the detail strip shows the rest.
const WRAPPED_CHARS: usize = 2_000;
/// Rows a Page Up or Page Down moves.
const PAGE: usize = 10;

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
        None => {
            let narrow = narrow(s);
            let right = col()
                .key("logs-right")
                .grow(1.0)
                .min_w(300.0)
                .h_full()
                .min_h(0.0)
                .child(filter_bar(s, loaded, k, narrow))
                .child(lines(s, k))
                .child(detail(s, loaded, k));
            // Beside the log when there's room; otherwise under it, at the log's width.
            let (right, beside) = if narrow {
                (right.child(problem(s, loaded, k, true)), None)
            } else {
                (right, Some(problem(s, loaded, k, false)))
            };
            main.child(groups(s, loaded, k, narrow))
                .child(right)
                .children(beside)
        }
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
        .child(file_controls(s, loaded, k))
        .children(hunt(s, k))
        .child(buttons(s, k))
}

/// Read again, Open file and Copy path, for the log shown.
fn file_controls(s: &App, loaded: &Loaded, k: &Kit) -> El {
    let no_file = loaded.file.is_none() || s.logs.record_shown().is_some();
    let button = |glyph: &'static rune::Icon, key: &'static str, said: &str, off: bool| {
        IconButton::new(glyph)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(said)
            .disabled(off)
            .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                let action = match key {
                    "logs-reread" => Action::LogsReread,
                    "logs-open-file" => Action::LogsOpenFile,
                    _ => Action::LogsCopyPath,
                };
                super::lists::act_copying(s, action, tx)
            })
            .build(k)
            .key(key)
            .help(said.to_string())
    };
    row()
        .gap(2.0)
        .center_y()
        .child(button(
            &lucide::REFRESH,
            "logs-reread",
            tr("Read the log again"),
            s.logs.is_reading(),
        ))
        .child(button(
            &lucide::EXTERNAL,
            "logs-open-file",
            tr("Open file"),
            no_file,
        ))
        .child(button(
            &lucide::COPY,
            "logs-copy-path",
            tr("Copy path"),
            no_file,
        ))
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

fn groups(s: &App, loaded: &Loaded, k: &Kit, narrow: bool) -> El {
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
            .children(since(s, k))
            .children((!loaded.groups.is_empty()).then(|| group_filter(s, k, narrow)))
            .children(narrowed(s, k))
            .child(group_list(s, loaded, k)),
        View::Mods => culprit_list(s, loaded, k),
    };
    col()
        .key("logs-groups-side")
        .w(if narrow { GROUPS_NARROW } else { GROUPS })
        .h_full()
        .min_h(0.0)
        .border(1.0, k.c.border_weak)
        .child(head)
        .child(body)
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
    let muted = |words: String| text(words).font(k.ty.text_xsmall).color(k.c.text_muted);
    let use_it = (!same).then(|| {
        Button::new(tr("Use"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::LogsUseList { launch: None }))
            .build(k)
            .key("logs-since-use")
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
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong)
                        .truncate(),
                )
                .child(
                    text(crate::launches::moment(since.time))
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint),
                ),
        )
        .children(use_it);
    let counts = if same {
        row().child(muted(tr("Same load order").into()))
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
                .child(icon(chevron, 12.0).color(k.c.icon_muted));
        }
        counts
            .child(muted(tr!("Added {}", since.added.len())))
            .child(muted(tr!("Removed {}", since.removed.len())))
            .child(muted(if since.reordered {
                tr("Order changed").into()
            } else {
                tr("Same order").into()
            }))
    };
    let names = (open && listable).then(|| {
        let group = |title: &str, names: &[String]| {
            (!names.is_empty()).then(|| {
                names.iter().fold(
                    col().w_full().gap(2.0).child(
                        text(title.to_string())
                            .font(k.ty.text_xsmall_medium)
                            .color(k.c.text_faint),
                    ),
                    |c, name| {
                        c.child(
                            text(name.clone())
                                .font(k.ty.text_xsmall)
                                .color(k.c.text_base)
                                .truncate(),
                        )
                    },
                )
            })
        };
        col()
            .key("logs-since-list")
            .w_full()
            .max_h(120.0)
            .gap(6.0)
            .scroll(ScrollSpec::default())
            .children(group(tr("Added"), &since.added))
            .children(group(tr("Removed"), &since.removed))
    });
    Some(
        col().w_full().px(8.0).pb(8.0).child(
            col()
                .key("logs-since")
                .role("region")
                .label(tr("Since the last clean launch"))
                .w_full()
                .padding(10.0)
                .gap(6.0)
                .radius(8.0)
                .fill(k.c.layer_01)
                .child(head)
                .child(counts)
                .children(names),
        ),
    )
}

/// Narrows the error groups by their first line or the mods they point at.
fn group_filter(s: &App, k: &Kit, narrow: bool) -> El {
    let mut builder = TextInput::new(&s.logs.group_filter)
        .placeholder(tr("Filter by text or mod"))
        .label(tr("Filter by text or mod"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(Some(if narrow { GROUPS_NARROW } else { GROUPS } - 18.0))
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
        .px(8.0)
        .pb(6.0)
        .child(builder.build(k).key("logs-group-filter"))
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
    if n == 0 {
        return col().w_full().grow(1.0).center().padding(16.0).child(
            text(tr("No error matches"))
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
    let selected = s.logs.culprit == Some(at);
    let mut r = row()
        .key(format!("logs-culprit-{at}"))
        .a11y_selected(selected)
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
        .on_press(move |s: &mut App| act(s, Action::LogsOnlyMod { name: pick.clone() }));
    if selected {
        r = r.fill(k.c.bg_accent.alpha(0.28));
    }
    r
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
            .gap(2.0)
            .px(4.0)
            .radius(4.0)
            .center_y()
            .hover(k.c.hover)
            .child(icon(chevron, 11.0).color(k.c.icon_muted))
            .child(text(said).font(k.ty.text_xsmall).color(k.c.text_muted))
            .on_press(move |s: &mut App| act(s, Action::LogsToggleRun { at }))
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
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(
                            text(where_)
                                .font(k.ty.text_xsmall)
                                .color(tone)
                                .shrink()
                                .truncate(),
                        )
                        .children(more),
                ),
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

fn filter_bar(s: &App, loaded: &Loaded, k: &Kit, narrow: bool) -> El {
    let mut builder = TextInput::new(&s.logs.filter)
        .placeholder(tr("Filter the log"))
        .label(tr("Filter the log"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(Some(if narrow { 124.0 } else { 240.0 }))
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
    row()
        .key("logs-filter-bar")
        .w_full()
        .h(44.0)
        .px(10.0)
        .gap(12.0)
        .center_y()
        .child(input)
        // Narrow, the header already says how many lines there are: only a filter's count stays.
        .children(
            (!narrow || s.logs.is_filtering() || !s.logs.filter.text.is_empty()).then(|| {
                text(said)
                    .key("logs-shown")
                    .font(k.ty.small)
                    .color(k.c.text_faint)
                    .shrink()
                    .truncate()
            }),
        )
        .child(el().grow(1.0))
        .child({
            let wrap = s.logs.wrap_lines;
            Switch::new(wrap)
                .label(tr("Wrap long lines"))
                .on_toggle(move |s: &mut App| act(s, Action::LogsWrapLines { on: !wrap }))
                .build(k)
                .key("logs-wrap-lines")
                .help(tr("Wrap long lines in the log"))
        })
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
        // Wrapped, this is only the estimate: a block built is measured.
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
        .focusable(true)
        .on_key(line_keys)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(k.c.bg_deep)
        .scroll(ScrollSpec::default())
        .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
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

fn tone(level: Option<Level>, k: &Kit) -> Color {
    match level {
        Some(Level::Error) => k.c.danger.fg,
        Some(Level::Warning) => k.c.warning.fg,
        None => k.c.text_base,
    }
}

/// RimStack's E and W beside a line, so its level isn't told by colour alone.
fn marker(level: Option<Level>, k: &Kit) -> El {
    let slot = row().w(14.0).h(14.0).radius(3.0).center();
    let (mark, said, colour) = match level {
        Some(Level::Error) => (tr("E"), tr("Error"), k.c.danger.fg),
        Some(Level::Warning) => (tr("W"), tr("Warning"), k.c.warning.fg),
        None => return slot,
    };
    let slot = match level {
        Some(Level::Error) => slot.fill(k.c.danger.bg),
        _ => slot,
    };
    slot.label(said)
        .child(text(mark).font(k.ty.text_xsmall_medium).color(colour))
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
        return el().h(LINE);
    };
    let level = loaded.level(line);
    let colour = tone(level, k);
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
        .min_h(LINE)
        .pr(10.0)
        .gap(8.0)
        .hover(k.c.hover)
        .child(
            row().w(60.0).justify_end().child(
                text((line + 1).to_string())
                    .font(k.ty.mono)
                    .color(k.c.text_faint),
            ),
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
        r.h(LINE).center_y()
    };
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
    let colour = tone(level, k);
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
                .gap(6.0)
                .center_y()
                .flex_wrap()
                .child(
                    text(about)
                        .key("logs-detail-about")
                        .font(k.ty.small_medium)
                        .color(k.c.text_muted)
                        .grow(1.0)
                        .truncate(),
                )
                .children((count > 1).then(|| {
                    Button::new(tr!("Copy {} lines", count))
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Neutral)
                        .on_press_tx(|s: &mut App, tx: &mut Tx| {
                            super::lists::act_copying(s, Action::LogsCopySelection, tx)
                        })
                        .build(k)
                        .key("logs-copy-selection")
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

fn section(words: &str, key: &str, k: &Kit) -> El {
    text(words)
        .key(key.to_string())
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
}

/// The selected problem, as RimStack shows it beside its errors: its title, how often and
/// first where, the way to it in the log and a report to paste, the mods it points at, the line
/// logged and its stack trace.
fn problem(s: &App, loaded: &Loaded, k: &Kit, under: bool) -> El {
    let pane = col()
        .key("logs-problem")
        .role("region")
        .label(tr("Selected problem"))
        .border(1.0, k.c.border_weak)
        .scroll(ScrollSpec::default());
    let pane = if under {
        pane.w_full().h(200.0)
    } else {
        pane.w(PROBLEM).h_full().min_h(0.0)
    };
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
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::LogsSelectLine {
                            line,
                            how: Default::default(),
                        },
                    )
                })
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
        )
        .children(s.logs.group.map(|at| {
            Button::new(tr("Ask the assistant"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::AssistantAskAbout {
                            about: crate::assistant::chat::About::LogGroup,
                            name: at.to_string(),
                        },
                    )
                })
                .build(k)
                .key("logs-ask-assistant")
                .help(tr(
                    "Open the assistant with this error attached to your next question.",
                ))
        }));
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
                .color(k.c.text_muted)
                .selectable(true);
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
                    .wrap()
                    .selectable(true),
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
