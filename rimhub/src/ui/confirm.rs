//! A question before something RimHub can't take back itself, as a modal dialog: a title, a few
//! sentences, the things it acts on, Cancel and the action, and, for a question the player may
//! turn off, "Don't show this again" (a `prefs::Asked`, which Settings turns back on). The
//! Recycle Bin's question for the selection uses it; any other such question can.

use crate::language::tr;
use crate::tr;
use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Dialog, Kit};

use super::act;
use crate::app::{Action, App};

/// The most items listed by name; the rest are counted.
const LISTED: usize = 8;

pub struct Question {
    /// Names the dialog's keys: `confirm-<key>`, `-ok`, `-cancel`, `-dont-ask`, `-items`.
    pub key: &'static str,
    pub title: String,
    pub lines: Vec<String>,
    /// What it acts on, by name.
    pub items: Vec<String>,
    pub confirm: String,
    /// The action can't be taken back in RimHub (it's shown in the danger colour).
    pub danger: bool,
    /// Whether "Don't show this again" is ticked; `None` when the question can't be turned off.
    pub dont_ask: Option<bool>,
    /// Ticks or clears "Don't show this again" (view state until the question is answered).
    pub on_tick: fn(&mut App),
    /// The answer, told whether "Don't show this again" is ticked.
    pub on_confirm: fn(bool) -> Action,
    pub on_cancel: Action,
}

pub fn dialog(q: Question, k: &Kit, layer: &mut Vec<El>) {
    let key = q.key;
    let ticked = q.dont_ask.unwrap_or(false);
    let mut body = col()
        .key(format!("confirm-{key}"))
        .w_full()
        .gap(10.0)
        .px(18.0)
        .pt(14.0)
        .pb(6.0);
    for line in &q.lines {
        body = body.child(text(line.clone()).font(k.ty.ui).color(k.c.text_base).wrap());
    }
    if !q.items.is_empty() {
        let mut items = col().gap(2.0);
        for name in q.items.iter().take(LISTED) {
            items = items.child(
                text(format!("•  {name}"))
                    .font(k.ty.ui)
                    .color(k.c.text_strong)
                    .truncate(),
            );
        }
        if q.items.len() > LISTED {
            items = items.child(
                text(tr!("…and {} more", q.items.len() - LISTED))
                    .font(k.ty.small)
                    .color(k.c.text_muted),
            );
        }
        body = body.child(
            col()
                .key(format!("confirm-{key}-items"))
                .w_full()
                .max_h(200.0)
                .px(10.0)
                .py(8.0)
                .radius(6.0)
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_weak)
                .scroll(ScrollSpec::default())
                .child(items),
        );
    }
    let on_tick = q.on_tick;
    let tick = q.dont_ask.map(|_| {
        Checkbox::new(ticked)
            .label(tr("Don't show this again"))
            .on_toggle(move |s: &mut App| on_tick(s))
            .build(k)
            .key(format!("confirm-{key}-dont-ask"))
    });
    let on_confirm = q.on_confirm;
    let cancel = q.on_cancel.clone();
    let close = q.on_cancel.clone();
    let footer = row()
        .w_full()
        .gap(8.0)
        .px(18.0)
        .py(12.0)
        .center_y()
        .children(tick)
        .child(rune::el().grow(1.0))
        .child(
            Button::new(tr("Cancel"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::ExtraLarge)
                .on_press(move |s: &mut App| act(s, cancel.clone()))
                .build(k)
                .key(format!("confirm-{key}-cancel")),
        )
        .child(
            Button::new(q.confirm.clone())
                .variant(if q.danger {
                    ButtonVariant::Danger
                } else {
                    ButtonVariant::Neutral
                })
                .control_size(ControlSize::ExtraLarge)
                .on_press(move |s: &mut App| act(s, on_confirm(ticked)))
                .build(k)
                .key(format!("confirm-{key}-ok")),
        );
    Dialog::new(format!("confirm-{key}-dialog"), q.title)
        .width(460.0)
        .fit()
        .open(true)
        .on_close(move |s: &mut App| act(s, close.clone()))
        .child(body)
        .footer(footer)
        .build(k, layer);
}

pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some(ask) = &s.confirm else { return };
    dialog(
        Question {
            key: match ask.go {
                Action::CopyToLocalConfirm { .. } => "copy-local",
                Action::ModSettingsSetAside { .. } => "mod-settings-aside",
                _ => "unsubscribe",
            },
            title: ask.title.clone(),
            lines: ask.lines.clone(),
            items: Vec::new(),
            confirm: tr(ask.go_label).into(),
            danger: ask.danger,
            dont_ask: ask.setting.map(|_| ask.dont_ask),
            on_tick: |s| {
                if let Some(ask) = &s.confirm {
                    act(s, Action::ConfirmDontAsk { on: !ask.dont_ask });
                }
            },
            on_confirm: |_| Action::ConfirmYes,
            on_cancel: Action::ConfirmNo,
        },
        k,
        layer,
    );
}
