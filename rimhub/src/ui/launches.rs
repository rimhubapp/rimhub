//! The Logs screen's launches column (the game's last log, the one before it, and the launches
//! RimHub recorded, each with its different errors or "Not read"), and what was recorded of a
//! launch whose log wasn't kept.

use crate::language::tr;
use crate::{tr, tr_n};

use rune::{Color, El, KeyEvent, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};

use super::act;
use crate::app::{Action, App};
use crate::launches::{History, Pick, Recorded, moment};

pub const WIDTH: f32 = 236.0;
const ENTRY: f32 = 54.0;

/// What a launch's pill says: its different errors, "Clean", or "Not read".
pub fn outcome(errors: Option<usize>) -> String {
    match errors {
        None => tr("Not read").into(),
        Some(0) => tr("Clean").into(),
        Some(n) => tr_n!(n, "{} error", "{} errors"),
    }
}

/// The pill's fill and ink: red with errors, green when clean, quiet when not read.
fn tones(errors: Option<usize>, k: &Kit) -> (Color, Color) {
    match errors {
        Some(0) => (k.c.success.bg, k.c.success.fg),
        Some(_) => (k.c.danger.bg, k.c.danger.fg),
        None => (k.c.layer_02, k.c.text_muted),
    }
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

fn pill(errors: Option<usize>, k: &Kit) -> El {
    let (fill, ink) = tones(errors, k);
    row()
        .h(20.0)
        .px(7.0)
        .center()
        .radius(10.0)
        .fill(fill)
        .child(
            text(outcome(errors))
                .font(k.ty.text_xsmall_medium)
                .color(ink),
        )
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
    let picked = s.logs.picked == Some(pick);
    let dot = match errors {
        Some(0) => k.c.success.fg,
        Some(_) => k.c.danger.fg,
        None => k.c.icon_faint,
    };
    let mut r = row()
        .key(key(pick))
        .role("option")
        .label(tr!("{}: {}", name, outcome(errors)))
        .a11y_selected(picked)
        .w_full()
        .h(ENTRY)
        .pl(14.0)
        .pr(10.0)
        .gap(9.0)
        .center_y()
        .hover(k.c.hover)
        .child(el().w(8.0).h(8.0).radius(4.0).fill(dot))
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(name)
                        .font(k.ty.small_medium)
                        .color(k.c.text_base)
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
                                .font(k.ty.text_xsmall)
                                .color(k.c.text_faint)
                                .shrink()
                                .truncate(),
                        )
                        .child(el().grow(1.0))
                        .child(pill(errors, k)),
                ),
        )
        .on_press(move |s: &mut App| act(s, Action::LogsPick { log: pick }));
    if picked {
        r = r.fill(k.c.bg_accent.alpha(0.28));
    }
    r
}

/// The launches column; `None` when there's nothing to list (a log opened by its path).
/// Arrows, Home and End read the launch above or below, as RimStack's column does.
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

pub fn column(s: &App, k: &Kit) -> Option<El> {
    let history = &s.logs.history;
    if history.len() == 0 {
        return None;
    }
    let picks = history.picks();
    let (games, recorded): (Vec<Pick>, Vec<Pick>) = picks
        .into_iter()
        .partition(|p| !matches!(p, Pick::Recorded(_)));
    let heading = |words: String, k: &Kit| {
        text(words)
            .font(k.ty.text_xsmall_medium)
            .color(k.c.text_muted)
    };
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
                    .pl(14.0)
                    .pt(14.0)
                    .pb(4.0)
                    .child(heading(tr("Recorded").into(), k))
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
    Some(
        col()
            .key("logs-launches")
            .role("listbox")
            .label(tr("Launches"))
            .focusable(true)
            .on_key(keys)
            .w(WIDTH)
            .h_full()
            .min_h(0.0)
            .border(1.0, k.c.border_weak)
            .child(
                row().w_full().h(40.0).px(14.0).center_y().child(
                    text(tr("Launches"))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong),
                ),
            )
            .children(games.into_iter().map(|p| entry(s, p, k)))
            .children(recorded_list),
    )
}

/// What RimHub recorded of a launch whose log wasn't kept: when, how it went, its load order.
pub fn record(s: &App, launch: &Recorded, k: &Kit) -> El {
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
    let back = s.logs.history.last.map(|_| {
        Button::new(tr("Back to the log"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .disabled(s.logs.is_reading())
            .on_press(|s: &mut App| act(s, Action::LogsPick { log: Pick::Last }))
            .build(k)
            .key("logs-record-back")
    });
    let use_list = match s.logs.picked {
        Some(Pick::Recorded(at)) => Some(
            Button::new(tr("Use its list"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(differs.is_empty())
                .on_press(move |s: &mut App| act(s, Action::LogsUseList { launch: Some(at) }))
                .build(k)
                .key("logs-record-use")
                .help(tr(
                    "Uses this launch's load order as the list on the Mods screen. Save writes it.",
                )),
        ),
        _ => None,
    };
    col()
        .key("logs-record")
        .role("region")
        .label(tr("Recorded launch"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .px(24.0)
        .py(20.0)
        .gap(8.0)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(
                    text(moment(launch.time))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong),
                )
                .child(pill(launch.errors, k)),
        )
        .child(
            text(tr!(
                "The game keeps the logs of its last two launches only. For this one, {} kept the load order.",
                crate::brand::NAME
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap(),
        )
        .child(
            text(tr("Its load order"))
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_muted)
                .key("logs-record-order-title"),
        )
        .child(
            text(order)
                .key("logs-record-order")
                .font(k.ty.small)
                .color(k.c.text_base)
                .wrap(),
        )
        .child(
            row()
                .pt(8.0)
                .gap(8.0)
                .flex_wrap()
                .children(use_list)
                .children(back),
        )
}
