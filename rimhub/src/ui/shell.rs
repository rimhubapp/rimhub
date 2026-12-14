//! The status bar's tasks chip, last-start note and message history.

use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, ScrollBar};

use super::{act, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::{tr, tr_n};

fn quiet(key: String, label: &str, action: Action, k: &Kit) -> El {
    Button::new(label)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key)
}

fn clock(seconds: u64, format: &str) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map_or_else(String::new, |time| {
            time.with_timezone(&chrono::Local)
                .format(format)
                .to_string()
        })
}

/// "2 tasks running", while there are any; pressing it says which.
pub fn tasks_chip(s: &App, k: &Kit) -> Option<El> {
    let running = crate::shell::tasks(s);
    (!running.is_empty()).then(|| {
        let n = running.len();
        quiet(
            "status-tasks".into(),
            &tr_n!(n, "{} task running", "{} tasks running"),
            Action::NoticesOpen,
            k,
        )
        .help(running.join(" · "))
    })
}

/// "Last game start: … · 3 errors", opening that log.
pub fn last_start(s: &App, k: &Kit) -> Option<El> {
    let last = s.shell.last_start?;
    let errors = match last.errors {
        0 => tr("no errors").to_owned(),
        n => tr_n!(n, "{} different error", "{} different errors"),
    };
    let label = tr!("Last game start: {}", clock(last.time, "%Y-%m-%d %H:%M"));
    Some(
        quiet(
            "status-last-start".into(),
            &format!("{label} · {errors}"),
            Action::LastStartOpen,
            k,
        )
        .help(tr("Opens Logs on this launch")),
    )
}

/// The status bar's way into the history.
pub fn history_button(s: &App, k: &Kit) -> El {
    let open = if s.shell.open {
        Action::NoticesClose
    } else {
        Action::NoticesOpen
    };
    quiet("status-history".into(), tr("Messages"), open, k)
        .help(tr("Earlier messages, running tasks and problem reports"))
}

fn heading(says: &str, k: &Kit) -> El {
    text(says.to_owned())
        .font(k.ty.small_medium)
        .color(k.c.text_muted)
}

pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if !s.shell.open {
        return;
    }
    let running = crate::shell::tasks(s);
    let running = (!running.is_empty()).then(|| {
        col()
            .key("notices-tasks")
            .w_full()
            .gap(4.0)
            .child(heading(tr("Running"), k))
            .children(
                running
                    .into_iter()
                    .map(|what| text(what).font(k.ty.small).color(k.c.text_base)),
            )
    });
    let told = s.shell.history.iter().enumerate().map(|(at, told)| {
        let colour = if told.failed {
            k.c.danger.fg
        } else {
            k.c.text_base
        };
        row()
            .key(format!("notice-{at}"))
            .role("listitem")
            .label(tr(&told.text).to_owned())
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                text(clock(told.at, "%H:%M"))
                    .font(k.ty.small)
                    .color(k.c.text_faint),
            )
            .child(
                text(tr(&told.text).to_owned())
                    .font(k.ty.small)
                    .color(colour)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .children(
                told.offer
                    .clone()
                    .map(|action| quiet(format!("notice-{at}-offer"), tr("Undo"), action, k)),
            )
    });
    let empty = s.shell.history.is_empty().then(|| {
        text(tr("Nothing yet"))
            .key("notices-empty")
            .font(k.ty.small)
            .color(k.c.text_muted)
    });
    let body = col()
        .key("notices")
        .w_full()
        .padding(16.0)
        .gap(14.0)
        .children(running)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(heading(tr("Earlier messages"), k))
                .children(told)
                .children(empty),
        );
    Dialog::new("notices-dialog", tr("Messages"))
        .width(520.0)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::NoticesClose))
        .child(
            col()
                .w_full()
                .max_h(440.0)
                .scroll(ScrollSpec::default())
                .child(body)
                .scroll_bar(k),
        )
        .footer(
            row()
                .w_full()
                .padding(10.0)
                .gap(8.0)
                .center_y()
                .child(
                    Button::new(tr("Report a problem"))
                        .icon(&lucide::INFO)
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| act(s, Action::ReportProblem))
                        .build(k)
                        .key("notices-report")
                        .help(crate::shell::ISSUES),
                )
                .child(row().grow(1.0))
                .child(quiet(
                    "notices-clear".into(),
                    tr("Clear"),
                    Action::NoticesClear,
                    k,
                )),
        )
        .build(k, layer);
}
