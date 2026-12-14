//! The Logs screen's launch history: the game's last log, the one before it, and the launches
//! RimHub recorded, each with its different errors or "Unknown"; and what was recorded of a
//! launch whose log wasn't kept.

use crate::language::tr;
use crate::{tr, tr_n};

use rune::{El, KeyEvent, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Kit, ScrollBar};

use super::act;
use super::atlas::{self, Kind, Tone};
use super::lucide;
use crate::app::{Action, App};
use crate::launches::{History, Pick, Recorded, moment};

/// The launch column beside the report, where the window has room for both.
pub const WIDTH: f32 = 264.0;

/// What a launch's pill says: its different errors, "Clean", or "Unknown" when they aren't known.
pub fn outcome(errors: Option<usize>) -> String {
    match errors {
        None => tr("Unknown").into(),
        Some(0) => tr("Clean").into(),
        Some(n) => tr_n!(n, "{} error", "{} errors"),
    }
}

/// Ready when clean, error when it has errors, neutral when unknown. The word says which.
fn tone(errors: Option<usize>) -> Tone {
    match errors {
        Some(0) => Tone::Ready,
        Some(_) => Tone::Error,
        None => Tone::Neutral,
    }
}

fn outcome_pill(key: &str, errors: Option<usize>) -> El {
    atlas::pill(key, tone(errors), outcome(errors))
}

/// The name a launch is listed by.
pub fn title(history: &History, pick: Pick) -> String {
    match pick {
        Pick::Last if history.outside => tr!("Started outside {}", crate::brand::NAME),
        Pick::Last => tr("Last launch").into(),
        Pick::Previous => tr("Previous launch").into(),
        Pick::Recorded(at) => history
            .recorded
            .get(at)
            .map(|r| moment(r.time))
            .unwrap_or_default(),
    }
}

fn key(pick: Pick) -> String {
    match pick {
        Pick::Last => "logs-launch-last".into(),
        Pick::Previous => "logs-launch-previous".into(),
        Pick::Recorded(at) => format!("logs-launch-{at}"),
    }
}

fn entry(s: &App, pick: Pick, k: &Kit) -> El {
    let history = &s.logs.history;
    let errors = history.errors(pick);
    let name = title(history, pick);
    // Under the name: when a game log was written; how many mods a recorded launch had.
    let under = match pick {
        Pick::Last | Pick::Previous => history.time(pick).map(moment),
        Pick::Recorded(at) => history.recorded.get(at).map(|r| {
            let mods = tr_n!(r.mods, "{} mod", "{} mods");
            match r.opens {
                crate::launches::Opens::Nothing => tr!("{}, no log kept", mods),
                _ => mods,
            }
        }),
    };
    let id = key(pick);
    let picked = s.logs.picked == Some(pick);
    atlas::item(&id, tr!("{}: {}", name, outcome(errors)), picked)
        .role("option")
        .on_press(move |s: &mut App| act(s, Action::LogsPick { log: pick }))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(name)
                        .font(k.ty.text_small_medium)
                        .color(atlas::t().ink)
                        .truncate(),
                )
                // The pill under the name, so neither is cut in a narrow column.
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(
                            text(under.unwrap_or_default())
                                .font(k.ty.text_small)
                                .color(atlas::t().sub)
                                .shrink()
                                .truncate(),
                        )
                        .child(el().grow(1.0))
                        .child(outcome_pill(&format!("{id}-outcome"), errors)),
                ),
        )
}

/// Arrows, Home and End read the launch above or below, as the game's own column does.
fn keys(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let picks = s.logs.history.picks();
    let shown = s.logs.reading_pick.or(s.logs.picked);
    let at = picks.iter().position(|&p| Some(p) == shown);
    let Some(to) = super::logs::step(ev, at, picks.len()) else {
        return false;
    };
    // A log still being read keeps the keys quiet rather than refusing each one.
    if Some(to) != at && !s.logs.is_reading() {
        act(s, Action::LogsPick { log: picks[to] });
        tx.scroll_into_view_in("logs-recorded", key(picks[to]));
    }
    true
}

/// The launch history. Beside the report when the window has room (`full` is false); with
/// `full`, it takes the page, and its toggle brings the report back. `None` when there's nothing
/// to list (a log opened by its path).
pub fn column(s: &App, k: &Kit, full: bool) -> Option<El> {
    let history = &s.logs.history;
    if history.len() == 0 {
        return None;
    }
    let picks = history.picks();
    let (games, recorded): (Vec<Pick>, Vec<Pick>) = picks
        .into_iter()
        .partition(|p| !matches!(p, Pick::Recorded(_)));
    let recorded_list = (!recorded.is_empty()).then(|| {
        let list = recorded
            .iter()
            .fold(col().w_full(), |c, &p| c.child(entry(s, p, k)));
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(
                row()
                    .key("logs-recorded-title")
                    .w_full()
                    .px(16.0)
                    .pt(16.0)
                    .pb(4.0)
                    .child(atlas::label(tr("Recorded")))
                    .help(tr!(
                        "The game keeps the logs of its last two launches. {} records how each launch it starts went.",
                        crate::brand::NAME
                    )),
            )
            .child(
                col()
                    .key("logs-recorded")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .child(list)
                    .scroll_bar(k),
            )
    });
    let frame = col()
        .key("logs-launches")
        .role("listbox")
        .label(tr("Launches"))
        .focusable(true)
        .on_key(keys)
        .h_full()
        .min_h(0.0)
        .border_sides(
            if full {
                [0.0, 0.0, 1.0, 0.0]
            } else {
                [0.0, 1.0, 0.0, 0.0]
            },
            atlas::t().line,
        )
        .child(
            row()
                .w_full()
                .h(atlas::control_height() + 8.0)
                .px(16.0)
                .center_y()
                .child(atlas::label(tr("Launches"))),
        );
    let frame = if full { frame.w_full() } else { frame.w(WIDTH) };
    Some(
        frame
            .children(games.into_iter().map(|p| entry(s, p, k)))
            .children(recorded_list),
    )
}

/// What RimHub recorded of a launch whose log wasn't kept: when, how it went, its load order.
/// Missing counts read as unknown.
pub fn record(s: &App, launch: &Recorded, _: &Kit) -> El {
    let differs: Vec<String> = [
        (launch.removed > 0).then(|| {
            tr_n!(
                launch.removed,
                "{} mod no longer in the list",
                "{} mods no longer in the list"
            )
        }),
        (launch.added > 0)
            .then(|| tr_n!(launch.added, "{} mod added since", "{} mods added since")),
        launch.reordered.then(|| tr("order changed").to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let order = tr!(
        "{}. {}",
        tr_n!(launch.mods, "{} mod", "{} mods"),
        if differs.is_empty() {
            tr("The same as the list now").to_string()
        } else {
            differs.join(", ")
        }
    );
    let reading = s.logs.is_reading();
    let back = s.logs.history.last.map(|_| {
        let button = atlas::button(
            "logs-record-back",
            tr("Back to the log"),
            Kind::Secondary,
            Some(&lucide::ARROW_LEFT),
        );
        atlas::when(button, !reading, |s: &mut App| {
            act(s, Action::LogsPick { log: Pick::Last })
        })
    });
    let use_list = match s.logs.picked {
        Some(Pick::Recorded(at)) => {
            let button = atlas::button(
                "logs-record-use",
                tr("Use its list"),
                Kind::Secondary,
                Some(&lucide::LIST),
            );
            let button = if differs.is_empty() {
                button.disabled(true).opacity(0.45)
            } else {
                button.on_press(move |s: &mut App| act(s, Action::LogsUseList { launch: Some(at) }))
            };
            Some(button.help(tr(
                "Uses this launch's load order as the list on the Mods screen. Save writes it.",
            )))
        }
        _ => None,
    };
    col()
        .key("logs-record")
        .role("region")
        .label(tr("Recorded launch"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .scroll(ScrollSpec::default())
        .px(atlas::gutter(s))
        .py(24.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .child(atlas::heading(
                    "logs-record-time",
                    moment(launch.time),
                ))
                .child(outcome_pill("logs-record-outcome", launch.errors)),
        )
        .child(atlas::meta(tr!(
            "The game keeps the logs of its last two launches only. For this one, {} kept the load order.",
            crate::brand::NAME
        )))
        .child(
            atlas::label(tr("Its load order")).key("logs-record-order-title"),
        )
        .child(atlas::body(order).key("logs-record-order"))
        .child(
            row()
                .pt(8.0)
                .gap(8.0)
                .flex_wrap()
                .children(use_list)
                .children(back),
        )
}
