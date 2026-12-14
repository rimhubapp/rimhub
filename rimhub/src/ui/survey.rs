//! The survey panel: "Did these mods work in your last game?" One row per mod of the game that
//! just ended, each with three choices (Worked, Didn't work, Didn't touch it / don't know, which
//! is what every row starts as), the first 15 until "Show all", then a search.
//!
//! The rows and their order are `crate::session`'s; this draws them and builds actions. "Review
//! what will be sent" swaps the list for the review (`review`): the exact JSON, the privacy note
//! and Send, which `crate::reports` handles.

use std::borrow::Cow;
use std::sync::Arc;

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar, TextInput};

use super::{act, empty, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::reports::{Delivery, Receipt, Reviewed};
use crate::session::{Answer, Note, Row};
use crate::{tr, tr_n};

/// One mod's row: its name and why it's here, and the three choices.
pub const ROW: f32 = 50.0;

/// The panel header's count.
pub fn count(s: &App) -> Option<String> {
    s.sessions.survey.as_ref()?;
    let n = s.sessions.draft.answered();
    Some(tr!("{} answered", n))
}

/// "RimWorld 1.6, 2 hours ago": which game, and when it ended.
fn when(s: &App) -> String {
    let Some(session) = &s.sessions.survey else {
        return String::new();
    };
    let ago = if session.ended == 0 {
        String::new()
    } else {
        crate::launches::relative(session.ended, crate::launches::now())
    };
    match (session.game.is_empty(), ago.is_empty()) {
        (false, false) => tr!("RimWorld {}, {}", session.game, ago),
        (false, true) => tr!("RimWorld {}", session.game),
        (true, false) => ago,
        (true, true) => String::new(),
    }
}

pub fn body(s: &App, k: &Kit) -> El {
    let Some(session) = &s.sessions.survey else {
        return empty::state(
            "survey-none",
            &lucide::INFO,
            tr("No game to answer about"),
            Some(tr(
                "The question comes after a game you started from RimHub, or while it runs from Answer about mods.",
            )),
            k,
        );
    };
    if let Some(receipt) = &s.reports.receipt {
        return receipt_view(receipt, k);
    }
    if let Some(reviewed) = &s.reports.reviewing {
        return review(s, reviewed, k);
    }
    let (rows, total) = crate::session::shown(s);
    let searching = !s.sessions.draft.search.text.trim().is_empty();
    let all = s.sessions.draft.all;
    let said = match (session.ended == 0, when(s).as_str()) {
        // Opened from "Answer about mods": the game hasn't ended.
        (true, "") => tr("Did these mods work in the game that is still running?").to_owned(),
        (true, w) => tr!(
            "Did these mods work in the game that is still running ({})?",
            w
        ),
        (false, "") => tr("Did these mods work in your last game?").to_owned(),
        (false, w) => tr!("Did these mods work in your last game ({})?", w),
    };
    let sent = s.sessions.sent_count();
    let title = col()
        .key("survey-title")
        .w_full()
        .px(14.0)
        .pt(12.0)
        .pb(8.0)
        .gap(2.0)
        .child(
            text(said)
                .font(k.ty.ui_medium)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(
            text(tr(
                "Only mods set to Worked or Didn't work would be sent. Everything else is left out.",
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap(),
        )
        .children((sent > 0).then(|| {
            text(tr_n!(
                sent,
                "{} answer for this game was sent already. It is at the end of the list; change it there to send the change.",
                "{} answers for this game were sent already. They are at the end of the list; change one there to send the change."
            ))
            .key("survey-sent-note")
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap()
        }));

    let search = all.then(|| {
        let mut input = TextInput::new(&s.sessions.draft.search)
            .placeholder(tr("Search these mods"))
            .label(tr("Search the survey's mods"))
            .leading_icon(&rune_kit::glyphs::SEARCH)
            .on_edit(|s: &mut App| &mut s.sessions.draft.search)
            .on_change(|s: &mut App, _: &mut Tx| {
                let text = s.sessions.draft.search.text.clone();
                act(s, Action::SurveySearch { text });
            });
        if searching {
            input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
                act(
                    s,
                    Action::SurveySearch {
                        text: String::new(),
                    },
                )
            });
        }
        row()
            .w_full()
            .px(14.0)
            .pb(8.0)
            .child(input.build(k).key("survey-search"))
    });

    let on_show = rows.len();
    let list = if total == 0 {
        empty::state(
            "survey-empty",
            &lucide::INFO,
            tr("None of that game's mods are installed any more"),
            None,
            k,
        )
    } else if rows.is_empty() {
        empty::state(
            "survey-no-match",
            &lucide::SEARCH,
            tr("No mod matches that search"),
            None,
            k,
        )
    } else {
        let rows = Arc::new(rows);
        let (names, drawn) = (rows.clone(), rows.clone());
        let kit = k.clone();
        let game = session.game.clone();
        let list = col()
            .key("survey-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows_version((
                s.sessions.draft.revision,
                s.sessions.survey.as_ref().map(|x| x.time),
                s.settings.prefs.language.clone(),
            ))
            .virtual_rows(
                rows.len(),
                ROW,
                move |_: &App, i| {
                    Cow::Owned(
                        names
                            .get(i)
                            .map_or_else(String::new, |r| format!("survey-row-{}", r.uid)),
                    )
                },
                move |s: &App, i| match drawn.get(i) {
                    Some(r) => mod_row(s, r, &game, &kit),
                    None => el().h(ROW),
                },
            );
        col()
            .key("survey-list")
            .role("list")
            .label(tr("Mods to answer about"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(list)
            .scroll_bar(k)
    };

    // "Showing 15 of 212" with the way to the rest.
    let more = (!all && total > on_show).then(|| {
        row()
            .key("survey-more")
            .w_full()
            .px(14.0)
            .py(6.0)
            .gap(10.0)
            .center_y()
            .justify_end()
            .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
            .child(
                text(tr!("Showing {} of {}", on_show, total))
                    .font(k.ty.small)
                    .color(k.c.text_muted),
            )
            .child(
                Button::new(tr("Show all"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .on_press(|s: &mut App| act(s, Action::SurveyShowAll))
                    .build(k)
                    .key("survey-show-all"),
            )
    });

    let answered = s.sessions.to_send();
    let footer = row()
        .key("survey-footer")
        .w_full()
        .px(14.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
        .child(
            Button::new(tr("Review what will be sent"))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Large)
                .disabled(answered == 0)
                .on_press(|s: &mut App| act(s, Action::SurveyPreview))
                .build(k)
                .key("survey-review")
                .help(tr(
                    "You'll see exactly what would be sent, and nothing goes until you press Send",
                )),
        )
        .child(
            text(match (answered, sent) {
                (0, 0) => tr("Nothing to send: every mod is set to don't know").to_owned(),
                (0, n) => tr_n!(
                    n,
                    "Nothing new to send: {} answer was sent already",
                    "Nothing new to send: {} answers were sent already"
                ),
                (n, _) => tr_n!(n, "{} answer to send", "{} answers to send"),
            })
            .font(k.ty.small)
            .color(k.c.text_muted)
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
        )
        .child(
            Button::new(tr("Cancel"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::SurveyCancel))
                .build(k)
                .key("survey-cancel"),
        );

    col()
        .key("survey")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(title)
        .children(search)
        .child(list)
        .children(more)
        .child(footer)
}

/// The review's rows are fixed-height virtual rows: the JSON's lines, and the answers in words.
const LINE: f32 = 16.0;
const PLAIN: f32 = 22.0;

/// "This is exactly what will be sent": the answers in words, the report's exact text, the
/// privacy note and Send.
fn review(s: &App, r: &Reviewed, k: &Kit) -> El {
    let url = s.settings.prefs.reports_url.trim();
    let title = col()
        .key("review-title")
        .w_full()
        .px(14.0)
        .pt(12.0)
        .pb(6.0)
        .gap(2.0)
        .child(
            text(tr("This is exactly what will be sent"))
                .font(k.ty.ui_medium)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(
            text(tr(
                "Only the mods you answered, with your answer, your RimWorld version and a random ID made by this copy of RimHub. No mod list, names or paths.",
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap(),
        );
    let to = match url.is_empty() {
        true => row()
            .key("review-no-server")
            .w_full()
            .px(14.0)
            .pb(6.0)
            .gap(6.0)
            .child(icon(&lucide::CIRCLE_ALERT, 13.0).color(k.c.warning.fg))
            .child(
                text(tr(
                    "No reports server is set, so nothing can be sent. Add its address in Settings, Community data.",
                ))
                .font(k.ty.small)
                .color(k.c.warning.fg)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
            ),
        false => row().key("review-server").w_full().px(14.0).pb(6.0).child(
            text(tr!("Goes to {}", url))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .truncate(),
        ),
    };

    // The answers in words, then the JSON: each a scrolling list of fixed-height rows.
    let lines = Arc::new(r.lines.clone());
    let plain = {
        let drawn = lines.clone();
        let kit = k.clone();
        col()
            .key("review-list")
            .role("list")
            .label(tr("The answers that will be sent"))
            .w_full()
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
                                .px(14.0)
                                .gap(8.0)
                                .center_y()
                                .child(
                                    text(name.clone())
                                        .font(kit.ty.ui)
                                        .color(kit.c.text_base)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .truncate(),
                                )
                                .child(
                                    text(match worked {
                                        true => tr("worked"),
                                        false => tr("didn't work"),
                                    })
                                    .font(kit.ty.small_medium)
                                    .color(match worked {
                                        true => kit.c.success.fg,
                                        false => kit.c.danger.fg,
                                    }),
                                ),
                            None => el().h(PLAIN),
                        },
                    ),
            )
            .scroll_bar(k)
    };
    let json: Arc<Vec<String>> = Arc::new(r.body.lines().map(str::to_owned).collect());
    // Keep even long package IDs and escaped version strings accessible in the viewport.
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
        col()
            .key("review-json")
            .role("list")
            .label(tr("The exact text that will be sent"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .radius(6.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak)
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
                                    .color(kit.c.text_base),
                            )
                        },
                    ),
            )
            .scroll_bar(k)
    };
    let code = col().w_full().grow(1.0).min_h(0.0).px(14.0).child(code);

    // The privacy note, a few lines tall with its own scroll.
    let mut paragraphs = col().w_full().gap(4.0);
    for line in crate::reports::privacy_note() {
        paragraphs = paragraphs.child(text(line).font(k.ty.small).color(k.c.text_muted).wrap());
    }
    let note = col()
        .key("review-privacy")
        .w_full()
        .max_h(160.0)
        .px(14.0)
        .pt(8.0)
        .scroll(ScrollSpec::default())
        .child(paragraphs)
        .scroll_bar(k);

    let n = r.lines.len();
    let sending = s.reports.busy();
    let footer = row()
        .key("review-footer")
        .w_full()
        .px(14.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
        .child(
            Button::new(tr("Send"))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Large)
                .disabled(sending)
                .on_press(|s: &mut App| act(s, Action::SurveySend))
                .build(k)
                .key("review-send"),
        )
        .child(
            text(tr_n!(n, "{} answer to send", "{} answers to send"))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            Button::new(tr("Back"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::SurveyBack))
                .build(k)
                .key("review-back"),
        );
    col()
        .key("review")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(title)
        .child(to)
        .child(plain)
        .child(code)
        .child(note)
        .child(footer)
}

/// What became of the report just sent, where Send was pressed: sent, going, waiting or refused,
/// the answers it carried, and the ways back.
fn receipt_view(r: &Receipt, k: &Kit) -> El {
    let n = r.lines.len();
    let (glyph, tone, head, why) = match &r.state {
        Delivery::Sending => (
            &lucide::UPLOAD,
            k.c.text_muted,
            tr_n!(n, "Sending {} answer…", "Sending {} answers…"),
            None,
        ),
        Delivery::Sent => (
            &lucide::CHECK,
            k.c.success.fg,
            tr_n!(n, "Sent {} answer", "Sent {} answers"),
            Some(
                tr("The server has them. You can still change an answer and send the change.")
                    .to_owned(),
            ),
        ),
        Delivery::Waiting(why) => (
            &lucide::CLOCK,
            k.c.warning.fg,
            tr_n!(
                n,
                "{} answer is waiting to be sent",
                "{} answers are waiting to be sent"
            ),
            Some(why.clone()),
        ),
        Delivery::Refused(why) => (
            &lucide::CIRCLE_ALERT,
            k.c.danger.fg,
            tr("The server didn't take your answers").to_owned(),
            Some(why.clone()),
        ),
    };
    let title = col()
        .key("receipt-title")
        .w_full()
        .px(14.0)
        .pt(12.0)
        .pb(8.0)
        .gap(4.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(icon(glyph, 16.0).color(tone))
                .child(
                    text(head)
                        .key("receipt-state")
                        .role("status")
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong)
                        .wrap(),
                ),
        )
        .children(why.map(|why| text(why).font(k.ty.small).color(k.c.text_muted).wrap()));
    let lines = Arc::new(r.lines.clone());
    let list = {
        let drawn = lines.clone();
        let kit = k.clone();
        col()
            .key("receipt-list")
            .role("list")
            .label(tr("The answers in this report"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(
                col()
                    .key("receipt-answers")
                    .w_full()
                    .growth(GrowthSpec::default())
                    .virtual_rows_version(lines.len())
                    .virtual_rows(
                        lines.len(),
                        PLAIN,
                        move |_: &App, i| Cow::Owned(format!("receipt-answer-{i}")),
                        move |_: &App, i| match drawn.get(i) {
                            Some((name, worked)) => row()
                                .key(format!("receipt-answer-{i}"))
                                .w_full()
                                .h(PLAIN)
                                .px(14.0)
                                .gap(8.0)
                                .center_y()
                                .child(
                                    text(name.clone())
                                        .font(kit.ty.ui)
                                        .color(kit.c.text_base)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .truncate(),
                                )
                                .child(
                                    text(match worked {
                                        true => tr("worked"),
                                        false => tr("didn't work"),
                                    })
                                    .font(kit.ty.small_medium)
                                    .color(match worked {
                                        true => kit.c.success.fg,
                                        false => kit.c.danger.fg,
                                    }),
                                ),
                            None => el().h(PLAIN),
                        },
                    ),
            )
            .scroll_bar(k)
    };
    let footer = row()
        .key("receipt-footer")
        .w_full()
        .px(14.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
        .child(
            Button::new(tr("Back to the survey"))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::SurveyBack))
                .build(k)
                .key("receipt-back"),
        )
        .child(
            Button::new(tr("Close survey"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::SurveyCancel))
                .build(k)
                .key("receipt-close"),
        );
    col()
        .key("receipt")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(title)
        .child(list)
        .child(footer)
}

/// What a row says under the name: why it's here, and what was said before.
fn note(s: &App, r: &Row, game: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if r.note == Note::Sent {
        if let Some(sent) = s.sessions.sent_answer(&r.key) {
            parts.push(match sent.answer {
                Answer::Didnt => tr("Sent: didn't work").into(),
                _ => tr("Sent: worked").into(),
            });
            if s.sessions.draft.answers.get(&r.key) != Some(sent) {
                parts.push(tr("changed, not sent yet").into());
            }
        }
        return parts.join(" · ");
    }
    match r.note {
        Note::New => parts.push(tr("new since the last game").into()),
        Note::Updated(Some(at)) => parts.push(tr!(
            "updated {}",
            crate::launches::relative(at, crate::launches::now())
        )),
        Note::Updated(None) => parts.push(tr("new version since the last game").into()),
        Note::Unlisted if game.is_empty() => parts.push(tr("doesn't list this game").into()),
        Note::Unlisted => parts.push(tr!("doesn't list RimWorld {}", game)),
        Note::Plain | Note::Sent => {}
    }
    match r.hint {
        Some(true) => parts.push(tr("You said: worked").into()),
        Some(false) => parts.push(tr("You said: didn't work").into()),
        None => {}
    }
    parts.join(" · ")
}

fn mod_row(s: &App, r: &Row, game: &str, k: &Kit) -> El {
    let chosen = s.sessions.draft.answer(&r.key);
    let target = format!("#{}", r.uid);
    let choices = Answer::ALL
        .into_iter()
        .fold(row().gap(4.0).center_y(), |c, a| {
            let on = chosen == a;
            let tone = match a {
                Answer::Worked => k.c.success.fg,
                Answer::Didnt => k.c.danger.fg,
                Answer::Unknown => k.c.text_muted,
            };
            let word = match a {
                Answer::Worked => tr("Worked"),
                Answer::Didnt => tr("Didn't work"),
                Answer::Unknown => tr("Don't know"),
            };
            let target = target.clone();
            let mut pill = row()
                .key(format!("survey-row-{}-{}", r.uid, a.key()))
                .role("radio")
                .label(tr!("{}: {}", r.name, tr(a.label())))
                .checked(on)
                .focusable(true)
                .h(26.0)
                .px(9.0)
                .center()
                .radius(6.0)
                .border(1.0, if on { tone } else { k.c.border_muted })
                .child(
                    text(word.to_owned())
                        .font(if on { k.ty.small_medium } else { k.ty.small })
                        .color(if on { k.c.text_strong } else { k.c.text_muted }),
                )
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::SurveyAnswer {
                            target: target.clone(),
                            answer: a,
                        },
                    )
                });
            pill = if on {
                pill.fill(tone.alpha(0.16))
            } else {
                pill.hover(k.c.hover)
            };
            if a == Answer::Unknown {
                pill = pill.help(tr(
                    "Didn't touch it, or don't know. This one is never sent.",
                ));
            }
            c.child(pill)
        });
    let said = note(s, r, game);
    // An answer already sent reads in its answer's colour, so it stands apart from the questions.
    let tone = match s.sessions.sent_answer(&r.key).map(|g| g.answer) {
        Some(Answer::Worked) if r.note == Note::Sent => k.c.success.fg,
        Some(Answer::Didnt) if r.note == Note::Sent => k.c.danger.fg,
        _ => k.c.text_faint,
    };
    row()
        .key(format!("survey-row-{}", r.uid))
        .w_full()
        .h(ROW)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(r.name.clone())
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .truncate(),
                )
                .children(
                    (!said.is_empty()).then(|| text(said).font(k.ty.small).color(tone).truncate()),
                ),
        )
        .child(choices)
}
