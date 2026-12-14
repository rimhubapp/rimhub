//! The answers page: active mods with search, a filter and an order, marks shown pending or sent,
//! and the review (`crate::reports`' flow, `crate::ui::survey`'s keys). Marked answers are kept
//! locally until the player reviews and presses Send. Also the top bar's indicator and its send
//! queue: what is still to send, and what became of this run's sends.

use std::borrow::Cow;
use std::sync::Arc;

use rune::{Color, Cursor, El, GrowthSpec, Icon, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Placement, Popover, ScrollBar, SegmentedControl,
    TextInput,
};

use super::atlas::{self, Kind};
use super::{act, lucide};
use crate::answers::{Filter, Row, Sort};
use crate::app::{Action, App};
use crate::language::tr;
use crate::reports::{Delivery, MarkState, Receipt, Reviewed};
use crate::session::Answer;
use crate::{tr, tr_n};

const ROW: f32 = 58.0;
const PLAIN: f32 = 22.0;
const LINE: f32 = 16.0;

/// What the indicator says, with its glyph and tone, or nothing when there is nothing to send
/// and no send to report. A send on its way comes first, then one the server refused, then
/// answers not sent yet, then reports waiting, then the last send that went.
fn indicator_state(s: &App) -> Option<(String, &'static Icon, Color)> {
    let t = atlas::t();
    let last = s.reports.sends.last();
    if s.reports.sends.iter().any(|r| r.state == Delivery::Sending) {
        return Some((tr("Sending…").to_owned(), &lucide::UPLOAD, t.accent_ink));
    }
    if let Some(Receipt {
        state: Delivery::Refused(_),
        ..
    }) = last
    {
        return Some((tr("Not taken").to_owned(), &lucide::CIRCLE_ALERT, t.error));
    }
    let pending = crate::reports::pending_count(s);
    if pending > 0 {
        return Some((
            tr_n!(pending, "{} answer to send", "{} answers to send"),
            &lucide::CHECK,
            t.accent_ink,
        ));
    }
    let waiting = crate::reports::waiting_count(s);
    if waiting > 0 {
        return Some((tr!("{} waiting", waiting), &lucide::CLOCK, t.warn));
    }
    match last {
        Some(r) if r.state == Delivery::Sent => Some((
            tr_n!(r.lines.len(), "Sent {} answer", "Sent {} answers"),
            &lucide::CHECK,
            t.ready,
        )),
        _ => None,
    }
}

/// The top bar's indicator: "3 answers to send", "Sending…", "Sent 3 answers"… while there is
/// something to send or a send to report. Pressed, it opens the send queue under it.
pub fn indicator(s: &App, k: &Kit) -> Option<El> {
    let (said, glyph, tone) = indicator_state(s)?;
    let t = atlas::t();
    let open = s.reports.queue_open;
    let button = row()
        .key("answers-indicator")
        .role("button")
        .label(said.clone())
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(32.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(999.0)
        .fill(if open { t.ctl_hi } else { t.accent_soft })
        .border(1.0, tone.alpha(0.55))
        .hover_fill(t.ctl_hi)
        .press_fill(t.pressed)
        .focus_ring(2.0, 0.0, t.focus)
        .child(icon(glyph, 13.0).color(tone))
        .child(
            text(said)
                .key("answers-indicator-state")
                .role("status")
                .font(k.ty.text_small_medium)
                .color(t.ink)
                .truncate(),
        )
        .on_press(move |s: &mut App| act(s, Action::AnswersQueue { open: !open }))
        .help(tr("Answers to send and this session's sends"));
    Some(
        Popover::new("answers-queue")
            .trigger(button)
            .build_trigger(k),
    )
}

/// One line of the queue's sends: key, glyph, tone, headline, reason, and the mods it carried.
type QueueLine = (String, &'static Icon, Color, String, Option<String>, String);

/// How one send went, for its line in the queue: glyph, tone, headline and the reason if any.
fn send_line(r: &Receipt) -> (&'static Icon, Color, String, Option<String>) {
    let t = atlas::t();
    let n = r.lines.len();
    match &r.state {
        Delivery::Sending => (
            &lucide::UPLOAD,
            t.sub,
            tr_n!(n, "Sending {} answer…", "Sending {} answers…"),
            None,
        ),
        Delivery::Sent => (
            &lucide::CHECK,
            t.ready,
            tr_n!(n, "Sent {} answer", "Sent {} answers"),
            None,
        ),
        Delivery::Waiting(why) => (
            &lucide::CLOCK,
            t.warn,
            tr_n!(
                n,
                "{} answer is waiting to be sent",
                "{} answers are waiting to be sent"
            ),
            Some(why.clone()),
        ),
        Delivery::Refused(why) => (
            &lucide::CIRCLE_ALERT,
            t.error,
            tr("The server didn't take your answers").to_owned(),
            Some(why.clone()),
        ),
    }
}

/// The send queue, open under the indicator: answers not sent yet (each removable), Review and
/// send, this run's sends with what became of them, and the way to the answers page. Esc or a
/// press outside closes it.
pub fn queue_overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if !s.reports.queue_open || indicator_state(s).is_none() {
        return;
    }
    let t = atlas::t();
    let pending = crate::reports::pending_mods(s);
    let worded = |worked: bool| match worked {
        true => tr("worked"),
        false => tr("didn't work"),
    };

    let mut to_send = col()
        .key("answers-queue-pending")
        .role("list")
        .label(tr("Not sent yet"))
        .w_full()
        .gap(2.0);
    if pending.is_empty() {
        to_send = to_send.child(
            text(tr("Nothing to send yet"))
                .key("answers-queue-none")
                .font(k.ty.text_small)
                .color(t.sub),
        );
    }
    for &(uid, worked) in &pending {
        let name = s.mods.get(uid).map_or_else(String::new, |m| m.name.clone());
        to_send = to_send.child(
            row()
                .key(format!("answers-queue-row-{uid}"))
                .w_full()
                .h(30.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(name.clone())
                        .font(k.ty.ui)
                        .color(t.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(worded(worked))
                        .font(k.ty.text_small_medium)
                        .color(if worked { t.ready } else { t.error }),
                )
                .child(
                    atlas::icon_button(
                        &format!("answers-queue-remove-{uid}"),
                        &lucide::X,
                        tr!("Remove the answer for {}", name),
                    )
                    .size(28.0, 28.0)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::ModAnswer {
                                mods: vec![format!("#{uid}")],
                                answer: crate::session::Answer::Unknown,
                            },
                        )
                    }),
                ),
        );
    }
    // Long lists scroll inside the popover rather than growing past the window.
    let to_send = col()
        .w_full()
        .max_h(6.0 * 32.0)
        .scroll(ScrollSpec::default())
        .child(to_send)
        .scroll_bar(k);

    let review = atlas::when(
        atlas::button(
            "answers-queue-review",
            tr("Review and send"),
            Kind::Primary,
            None,
        ),
        !pending.is_empty(),
        |s: &mut App| {
            act(s, Action::AnswersQueue { open: false });
            act(s, Action::AnswersOpen);
            act(s, Action::SurveyPreview);
        },
    )
    .help(tr(
        "You'll see exactly what would be sent, and nothing goes until you press Send",
    ));

    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(atlas::label(tr("Not sent yet")))
        .child(to_send)
        .child(row().w_full().child(review));

    // Reports from an earlier run still in the outbox: this run has no line for them.
    let mine: usize = s
        .reports
        .sends
        .iter()
        .filter(|r| matches!(r.state, Delivery::Sending | Delivery::Waiting(_)))
        .map(|r| r.lines.len())
        .sum();
    let earlier = crate::reports::waiting_count(s).saturating_sub(mine);
    if !s.reports.sends.is_empty() || earlier > 0 {
        let finished = s
            .reports
            .sends
            .iter()
            .any(|r| matches!(r.state, Delivery::Sent | Delivery::Refused(_)));
        let mut sends = col()
            .key("answers-queue-sends")
            .role("list")
            .label(tr("Sent this session"))
            .w_full()
            .gap(8.0);
        let mut lines: Vec<QueueLine> = s
            .reports
            .sends
            .iter()
            .rev()
            .map(|r| {
                let (glyph, tone, head, why) = send_line(r);
                let names = r
                    .lines
                    .iter()
                    .map(|(name, _)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    format!("answers-queue-send-{}", r.id),
                    glyph,
                    tone,
                    head,
                    why,
                    names,
                )
            })
            .collect();
        if earlier > 0 {
            lines.push((
                "answers-queue-earlier".into(),
                &lucide::CLOCK,
                t.warn,
                tr_n!(
                    earlier,
                    "{} answer is waiting to be sent",
                    "{} answers are waiting to be sent"
                ),
                s.reports.problem.clone(),
                String::new(),
            ));
        }
        for (key, glyph, tone, head, why, names) in lines {
            sends = sends.child(
                row()
                    .key(key)
                    .w_full()
                    .gap(8.0)
                    .child(icon(glyph, 14.0).color(tone).mt(2.0))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(head).font(k.ty.text_small_medium).color(t.ink).wrap())
                            .children(
                                (!names.is_empty()).then(|| {
                                    text(names).font(k.ty.text_small).color(t.sub).truncate()
                                }),
                            )
                            .children(
                                why.map(|why| text(why).font(k.ty.text_small).color(tone).wrap()),
                            ),
                    ),
            );
        }
        let clear = finished.then(|| {
            atlas::button("answers-queue-clear", tr("Clear"), Kind::Quiet, None)
                .h(28.0)
                .on_press(|s: &mut App| act(s, Action::AnswersQueueClear))
                .help(tr("Remove the sent and refused lines"))
        });
        body = body.child(atlas::divider()).child(
            row()
                .w_full()
                .center_y()
                .child(atlas::label(tr("Sent this session")).grow(1.0).min_w(0.0))
                .children(clear),
        );
        body = body.child(sends);
    }

    body = body.child(atlas::divider()).child(
        atlas::button(
            "answers-queue-page",
            tr("All mod answers"),
            Kind::Secondary,
            None,
        )
        .on_press(|s: &mut App| act(s, Action::AnswersOpen)),
    );

    Popover::new("answers-queue")
        .title(tr("Mod answers"))
        .open(true)
        .placement(Placement::BottomEnd)
        .width(340.0)
        .child(body)
        .on_close(|s: &mut App| act(s, Action::AnswersQueue { open: false }))
        .build_overlay(k, layer);
}

/// Puts the list back at the top once it shows something else.
pub fn reset_scroll(s: &mut App, tx: &mut Tx) -> bool {
    if s.screen == crate::layout::Screen::Answers && std::mem::take(&mut s.answers.scroll_reset) {
        tx.scroll_to_instant("answers-list", 0.0, 0.0);
    }
    false
}

pub fn body(s: &App, k: &Kit) -> El {
    if let Some(reviewed) = &s.reports.reviewing {
        return review_view(s, reviewed, k);
    }
    list_view(s, k)
}

fn list_view(s: &App, k: &Kit) -> El {
    let t = atlas::t();
    let game = s.mods.current_game();
    let view = crate::answers::shown(s);
    let pending = crate::reports::pending_count(s);
    let header = atlas::header(
        s,
        "answers",
        tr("Mod answers"),
        Some(tr!(
            "RimWorld {}. Mark worked or didn't work, then review and press Send. Nothing is sent before that.",
            game
        )),
        Vec::new(),
    );

    let mut input = TextInput::new(&s.reports.search)
        .placeholder(tr("Search active mods"))
        .label(tr("Search active mods"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .on_edit(|s: &mut App| &mut s.reports.search)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.reports.search.text.clone();
            act(s, Action::AnswersSearch { text });
        });
    if !s.reports.search.text.is_empty() {
        input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::AnswersSearch {
                    text: String::new(),
                },
            )
        });
    }
    let filter = SegmentedControl::new(
        &[
            tr!("To answer ({})", view.to_answer),
            tr!("Answered ({})", view.answered),
            tr("All").to_owned(),
        ],
        Filter::ALL.iter().position(|&f| f == s.answers.filter),
    )
    .label(tr("Which mods to list"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::AnswersFilter {
                show: Filter::ALL[i],
            },
        )
    })
    .build(k)
    .key("answers-filter");
    let sort = SegmentedControl::new(
        &[
            tr("Load order").to_owned(),
            tr("Name").to_owned(),
            tr("My answer").to_owned(),
        ],
        Sort::ALL.iter().position(|&by| by == s.answers.sort),
    )
    .label(tr("Order the list by"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::AnswersSort { by: Sort::ALL[i] }))
    .build(k)
    .key("answers-sort");
    let controls = row()
        .key("answers-controls")
        .w_full()
        .px(atlas::gutter(s))
        .pb(8.0)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(
            row()
                .grow(1.0)
                .min_w(180.0)
                .child(input.build(k).key("answers-search")),
        )
        .child(filter)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(text(tr("Sort by")).font(k.ty.text_small).color(t.sub))
                .child(sort),
        );

    let searching = !s.reports.search.text.trim().is_empty();
    let list = if view.total == 0 {
        atlas::empty(
            "answers-empty",
            &lucide::PACKAGE,
            tr("No active mods"),
            tr("Activate mods to mark them worked or didn't work."),
            None,
        )
        .grow(1.0)
    } else if view.rows.is_empty() {
        let (title, hint) = if searching {
            (tr("No mod matches that search"), "")
        } else if s.answers.filter == Filter::Answered {
            (tr("No mod is answered yet"), "")
        } else {
            (
                tr("Every active mod is answered and sent"),
                tr("Choose Answered to change one."),
            )
        };
        atlas::empty("answers-no-match", &lucide::SEARCH, title, hint, None).grow(1.0)
    } else {
        let rows = Arc::new(view.rows);
        let (names, drawn) = (rows.clone(), rows.clone());
        let kit = k.clone();
        let game = game.clone();
        let gutter = atlas::gutter(s);
        let virtual_list = col()
            .key("answers-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows_version((
                s.answers.revision,
                s.settings.prefs.language.clone(),
                s.mods.revision(),
            ))
            .virtual_rows(
                rows.len(),
                ROW,
                move |_: &App, i| {
                    Cow::Owned(
                        names
                            .get(i)
                            .map_or_else(String::new, |r| format!("answers-row-{}", r.uid)),
                    )
                },
                move |_: &App, i| match drawn.get(i) {
                    Some(r) => answer_row(r, &game, gutter, &kit),
                    None => el().h(ROW),
                },
            );
        col()
            .key("answers-list")
            .role("list")
            .label(tr("Active mods to answer about"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(virtual_list)
            .scroll_bar(k)
    };

    let review = atlas::when(
        atlas::button(
            "answers-review",
            tr("Review what will be sent"),
            Kind::Primary,
            None,
        ),
        pending > 0,
        |s: &mut App| act(s, Action::SurveyPreview),
    )
    .help(tr(
        "You'll see exactly what would be sent, and nothing goes until you press Send",
    ));
    let footer = row()
        .key("answers-footer")
        .w_full()
        .px(atlas::gutter(s))
        .py(8.0)
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(review)
        .child(
            text(match pending {
                0 => tr("Nothing to send yet").to_owned(),
                n => tr_n!(n, "{} answer to send", "{} answers to send"),
            })
            .font(k.ty.text_small)
            .color(t.sub)
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
        );

    col()
        .key("answers")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(t.canvas)
        .child(header)
        .child(controls)
        .child(list)
        .child(footer)
}

fn answer_row(r: &Row, game: &str, gutter: f32, k: &Kit) -> El {
    let t = atlas::t();
    let chosen = r.state.map(MarkState::worked);
    let target = format!("#{}", r.uid);
    let choices = Answer::ALL
        .into_iter()
        .fold(row().gap(4.0).center_y(), |c, a| {
            let on = match a {
                Answer::Worked => chosen == Some(true),
                Answer::Didnt => chosen == Some(false),
                Answer::Unknown => chosen.is_none(),
            };
            let tone = match a {
                Answer::Worked => t.ready,
                Answer::Didnt => t.error,
                Answer::Unknown => t.sub,
            };
            let word = match a {
                Answer::Worked => tr("Worked"),
                Answer::Didnt => tr("Didn't work"),
                Answer::Unknown => tr("Not marked"),
            };
            let target = target.clone();
            let mut pill = row()
                .key(format!("answers-row-{}-{}", r.uid, a.key()))
                .role("radio")
                .label(tr!("{}: {}", r.name, word))
                .checked(on)
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(26.0)
                .px(8.0)
                .center()
                .radius(6.0)
                .border(1.0, if on { tone } else { t.line })
                .child(
                    text(word.to_owned())
                        .font(if on {
                            k.ty.text_small_medium
                        } else {
                            k.ty.text_small
                        })
                        .color(if on { t.ink } else { t.sub }),
                )
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::ModAnswer {
                            mods: vec![target.clone()],
                            answer: a,
                        },
                    )
                });
            pill = if on {
                pill.fill(tone.alpha(0.14))
            } else {
                pill.hover_fill(t.hover)
            };
            if a == Answer::Unknown {
                pill = pill.help(tr(
                    "Removes the local mark. Sent answers stay on the server.",
                ));
            }
            c.child(pill)
        });
    let (state, tone) = match r.state {
        None => (tr("Not answered yet").to_owned(), t.sub),
        Some(MarkState::Pending { worked: true }) => {
            (tr("Pending: worked").to_owned(), t.accent_ink)
        }
        Some(MarkState::Pending { worked: false }) => {
            (tr("Pending: didn't work").to_owned(), t.accent_ink)
        }
        Some(MarkState::Waiting { worked: true }) => {
            (tr("Waiting to send: worked").to_owned(), t.warn)
        }
        Some(MarkState::Waiting { worked: false }) => {
            (tr("Waiting to send: didn't work").to_owned(), t.warn)
        }
        Some(MarkState::Sent { worked: true }) => (tr("Sent: worked").to_owned(), t.ready),
        Some(MarkState::Sent { worked: false }) => (tr("Sent: didn't work").to_owned(), t.ready),
    };
    let version = if r.version.is_empty() {
        String::new()
    } else {
        tr!("Version {}", r.version)
    };
    let note = match version.is_empty() {
        true => format!("{game} · {state}"),
        false => format!("{game} · {version} · {state}"),
    };
    row()
        .key(format!("answers-row-{}", r.uid))
        .w_full()
        .h(ROW)
        .px(gutter)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(r.name.clone()).font(k.ty.ui).color(t.ink).truncate())
                .child(text(note).font(k.ty.text_small).color(tone).truncate()),
        )
        .child(choices)
}

fn review_view(s: &App, r: &Reviewed, k: &Kit) -> El {
    let t = atlas::t();
    let gutter = atlas::gutter(s);
    let url = s.settings.prefs.reports_url.trim();
    let title = col()
        .key("review-title")
        .w_full()
        .px(gutter)
        .pt(if atlas::narrow(s) { 16.0 } else { 24.0 })
        .pb(8.0)
        .gap(2.0)
        .child(
            text(tr("This is exactly what will be sent"))
                .font(atlas::heading_style())
                .color(t.ink)
                .wrap(),
        )
        .child(
            text(tr(
                "Only the mods you answered, with your answer, your RimWorld version and a random ID made by this copy of RimHub. No mod list, names or paths.",
            ))
            .font(k.ty.text_small)
            .color(t.sub)
            .wrap(),
        );
    let to = match url.is_empty() {
        true => row()
            .key("review-no-server")
            .w_full()
            .px(gutter)
            .pb(6.0)
            .gap(6.0)
            .center_y()
            .child(icon(&lucide::CIRCLE_ALERT, 13.0).color(t.warn))
            .child(
                text(tr(
                    "No reports server is set, so nothing can be sent. Add its address in Settings, Community data.",
                ))
                .font(k.ty.text_small)
                .color(t.warn)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
            ),
        false => row().key("review-server").w_full().px(gutter).pb(6.0).child(
            text(tr!("Goes to {}", url))
                .font(k.ty.text_small)
                .color(t.sub)
                .truncate(),
        ),
    };

    let lines = Arc::new(r.lines.clone());
    let plain =
        {
            let drawn = lines.clone();
            let kit = k.clone();
            col()
                .key("review-list")
                .role("list")
                .label(tr("The answers that will be sent"))
                .w_full()
                .px(gutter)
                .grow(1.0)
                .min_h(0.0)
                .max_h(lines.len().min(5) as f32 * PLAIN)
                .scroll(ScrollSpec::default())
                .child(
                    col()
                        .key("review-answers")
                        .w_full()
                        .growth(GrowthSpec::default())
                        .virtual_rows_version(lines.len())
                        .virtual_rows(
                            lines.len(),
                            PLAIN,
                            move |_: &App, i| Cow::Owned(format!("review-answer-{i}")),
                            move |_: &App, i| match drawn.get(i) {
                                Some((name, worked)) => row()
                                    .key(format!("review-answer-{i}"))
                                    .w_full()
                                    .h(PLAIN)
                                    .gap(8.0)
                                    .center_y()
                                    .child(
                                        text(name.clone())
                                            .font(kit.ty.ui)
                                            .color(t.ink)
                                            .grow(1.0)
                                            .min_w(0.0)
                                            .truncate(),
                                    )
                                    .child(
                                        text(match worked {
                                            true => tr("worked"),
                                            false => tr("didn't work"),
                                        })
                                        .font(kit.ty.text_small_medium)
                                        .color(if *worked { t.ready } else { t.error }),
                                    ),
                                None => el().h(PLAIN),
                            },
                        ),
                )
                .scroll_bar(k)
        };
    let json: Arc<Vec<String>> = Arc::new(r.body.lines().map(str::to_owned).collect());
    let json_width = json
        .iter()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0) as f32
        * 8.0
        + 16.0;
    let code = {
        let drawn = json.clone();
        let kit = k.clone();
        let boxed = col()
            .key("review-json")
            .role("list")
            .label(tr("The exact text that will be sent"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .radius(6.0)
            .fill(t.well)
            .border(1.0, t.line)
            .scroll_xy()
            .child(
                col()
                    .key("review-lines")
                    .w_full()
                    .min_w(json_width)
                    .growth(GrowthSpec::default())
                    .virtual_rows_version(json.len())
                    .virtual_rows(
                        json.len(),
                        LINE,
                        move |_: &App, i| Cow::Owned(format!("review-line-{i}")),
                        move |_: &App, i| {
                            row().h(LINE).px(8.0).center_y().child(
                                text(drawn.get(i).cloned().unwrap_or_default())
                                    .font(kit.ty.mono)
                                    .color(t.ink),
                            )
                        },
                    ),
            )
            .scroll_bar(k);
        col().w_full().grow(1.0).min_h(0.0).px(gutter).child(boxed)
    };

    let mut paragraphs = col().w_full().gap(4.0);
    for line in crate::reports::privacy_note() {
        paragraphs = paragraphs.child(text(line).font(k.ty.text_small).color(t.sub).wrap());
    }
    let note = col()
        .key("review-privacy")
        .w_full()
        .max_h(160.0)
        .px(gutter)
        .pt(8.0)
        .scroll(ScrollSpec::default())
        .child(paragraphs)
        .scroll_bar(k);

    let n = r.lines.len();
    let sending = s.reports.busy();
    let send = Button::new(tr("Send"))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Large)
        .disabled(sending)
        .on_press(|s: &mut App| act(s, Action::SurveySend))
        .build(k)
        .key("review-send");
    let back = Button::new(tr("Back"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .on_press(|s: &mut App| act(s, Action::SurveyBack))
        .build(k)
        .key("review-back");
    let footer = row()
        .key("review-footer")
        .w_full()
        .px(gutter)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(send)
        .child(
            text(tr_n!(n, "{} answer to send", "{} answers to send"))
                .font(k.ty.text_small)
                .color(t.sub)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(back);
    col()
        .key("review")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(t.canvas)
        .child(title)
        .child(to)
        .child(plain)
        .child(code)
        .child(note)
        .child(footer)
}
