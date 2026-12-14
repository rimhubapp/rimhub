//! Settings → Assistant: the backend, its model and key, what was allowed, steps per question and
//! "What's sent", then automatic error review and the bubble. Every control runs the Action the
//! Assistant panel's cards run (`AssistantUse`, `AssistantConsent`, `AssistantForgetKey`, ...), so
//! both places stay in step. Typing a key stays in the chat, where the key card is.

use crate::language::tr;
use crate::tr;
use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};
use rune_kit::{SegmentedControl, Switch};

use super::settings::{hint, setting_row, stacked};
use super::{act, lucide};
use crate::app::{Action, App};
use crate::assistant::chat::review::{self, Mode};
use crate::assistant::openai::{self, Backend};

/// A row and the English words the settings search finds it by.
pub type Rows = Vec<(&'static [&'static str], El)>;

fn button(key: &str, label: &str, enabled: bool, action: Action, k: &Kit) -> El {
    Button::new(tr(label))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(!enabled)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.to_owned())
}

/// The backends Settings lists: the offered ones, then a legacy one (LM Studio) while it is
/// chosen or allowed, so old prefs still show what they use and it can be taken back.
pub fn listed(s: &App) -> Vec<Backend> {
    let cfg = &s.settings.prefs.assistant;
    let mut out = s.chat.offered();
    for b in Backend::LEGACY {
        if (cfg.backend == Some(b) || cfg.allowed(b)) && !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// The backend, model, key, what was allowed, steps and "What's sent".
pub fn setup(s: &App, k: &Kit) -> Rows {
    let cfg = &s.settings.prefs.assistant;
    let chosen = cfg.backend;
    // The built-in backends, each coding CLI that was found on this PC, and a legacy one in use.
    let offered = listed(s);
    let picker = SegmentedControl::new(
        &offered
            .iter()
            .map(|b| tr(b.label()).to_owned())
            .collect::<Vec<_>>(),
        chosen.and_then(|b| offered.iter().position(|&x| x == b)),
    )
    .label(tr("Backend"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        if let Some(&backend) = listed(s).get(i) {
            act(s, Action::AssistantUse { backend })
        }
    })
    .build(k)
    .key("settings-assistant-backend");
    let backend = stacked(tr("Backend"), picker, k).child(hint(
        tr("Where questions are answered. Ollama runs on this PC; nothing leaves it. For LM Studio, Unsloth or llama.cpp, choose Custom server and give its address. A coding CLI shows here when it is installed.")
            .into(),
        k,
    ));

    let model = setting_row(
        tr("Model").into(),
        &match chosen.and_then(|b| cfg.models.get(b.id())) {
            Some(m) => m.clone(),
            None if chosen.is_some_and(Backend::is_acp) => {
                tr("Set in the coding CLI itself").to_owned()
            }
            None => tr("None chosen yet").to_owned(),
        },
        button(
            "settings-assistant-open",
            "Open the assistant",
            true,
            Action::AssistantFloat { open: true },
            k,
        ),
        k,
    );

    let key = chosen.map(|b| {
        let kept = s.chat.has_key(b) || cfg.keys_kept.contains(&b);
        let says = if !b.needs_key() {
            tr("No key is needed for this backend")
        } else if s.chat.session_only.contains(&b) {
            tr("A key is held for this session only")
        } else if kept {
            tr("A key is kept in your system's credential store")
        } else {
            tr("No key yet: add it in the assistant")
        };
        setting_row(
            tr("Key").into(),
            says,
            button(
                "settings-assistant-forget-key",
                "Forget key",
                kept,
                Action::AssistantForgetKey,
                k,
            ),
            k,
        )
    });

    // Each backend's host, and whether questions may go there.
    let mut hosts = col()
        .key("settings-assistant-consent")
        .w_full()
        .gap(6.0)
        .child(
            text(tr("Allowed to send questions to"))
                .font(k.ty.ui)
                .color(k.c.text_base),
        );
    for b in listed(s) {
        let host = match openai::origin_of(&cfg.base_of(b)) {
            _ if b.is_acp() => tr("on this PC").to_owned(),
            h if h.trim_start_matches("://").is_empty() => tr("(address not set)").to_owned(),
            h => h,
        };
        let allowed = cfg.allowed(b);
        hosts = hosts.child(setting_row(
            format!("{} · {host}", tr(b.label())),
            match allowed {
                true => tr("Allowed"),
                false => tr("Not allowed: it asks the first time you use it"),
            },
            button(
                &format!("settings-assistant-revoke-{}", b.id()),
                "Stop allowing",
                allowed,
                Action::AssistantConsent {
                    backend: b,
                    allow: false,
                },
                k,
            ),
            k,
        ));
    }

    let steps = setting_row(
        tr("Steps per question").into(),
        tr("How many times the model may look things up before it answers"),
        super::assistant::steps_row("settings-assistant", s, k),
        k,
    );

    // The row only: the text it opens comes after the review (see `preview`), so the controls
    // above it keep their places while it is open.
    let sent = {
        let link = button(
            "settings-assistant-sent",
            "What's sent",
            true,
            Action::AssistantPreview {
                show: s.chat.preview.is_none(),
            },
            k,
        );
        setting_row(
            tr("What's sent").into(),
            tr(
                "Shows your next question as it would leave this PC, with your name, folders and Steam id replaced",
            ),
            link,
            k,
        )
    };

    let mut rows: Rows = vec![
        (
            &[
                "Backend",
                "OpenRouter",
                "Ollama",
                "LM Studio",
                "Unsloth",
                "Custom server",
            ],
            backend,
        ),
        (&["Model"], model),
    ];
    if let Some(key) = key {
        rows.push((&["Key", "Forget key", "credential"], key));
    }
    rows.push((&["Allowed", "Stop allowing", "consent", "host"], hosts));
    rows.push((&["Steps per question"], steps));
    rows.push((&["What's sent", "privacy", "redacted"], sent));
    rows
}

/// "What's sent" for the next question, when it is open: the text as it would leave this PC,
/// with what the player can't see redacted, and a way to close it.
pub fn preview(s: &App, k: &Kit) -> Option<El> {
    let shown = s.chat.preview.as_ref()?;
    Some(
        col()
            .key("settings-assistant-preview")
            .role("region")
            .label(tr("What's sent"))
            .w_full()
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(super::atlas::heading(
                        "settings-assistant-preview-title",
                        tr("What's sent"),
                    ))
                    .child(el().grow(1.0))
                    .child(button(
                        "settings-assistant-preview-close",
                        "Close",
                        true,
                        Action::AssistantPreview { show: false },
                        k,
                    )),
            )
            .child(hint(
                tr("This is what the next message sends. Nothing is sent until you press Send.")
                    .to_owned(),
                k,
            ))
            .child(
                col()
                    .key("settings-assistant-preview-text")
                    .w_full()
                    .max_h(220.0)
                    .padding(10.0)
                    .radius(8.0)
                    .fill(super::atlas::t().raised)
                    .scroll(ScrollSpec::default())
                    .child(
                        text(shown.clone())
                            .font(k.ty.mono)
                            .color(k.c.text_base)
                            .wrap()
                            .selectable(true),
                    ),
            ),
    )
}

/// The bubble, and passive review: its mode, the daily cap and "Review now".
pub fn review(s: &App, k: &Kit) -> Rows {
    let cfg = &s.settings.prefs.assistant;
    let bubble = super::settings::switch_row(
        tr("Show the assistant bubble").into(),
        tr(
            "A round button at the window's corner opens the assistant on every screen. Off: use Ctrl+J or Ctrl+K.",
        ),
        Switch::new(cfg.bubble)
            .label(tr("Show the assistant bubble"))
            .hide_label()
            .on_toggle(|s: &mut App| {
                act(
                    s,
                    Action::AssistantBubble {
                        show: !s.settings.prefs.assistant.bubble,
                    },
                )
            })
            .build(k)
            .key("settings-assistant-bubble"),
        k,
    );

    let allowed = cfg.backend.is_some_and(|b| cfg.allowed(b));
    // Three choices that may not fit side by side in a long language: they wrap.
    let mut mode = row()
        .key("settings-assistant-review-mode")
        .role("radiogroup")
        .label(tr("Automatic review"))
        .w_full()
        .flex_wrap()
        .gap(6.0);
    for m in Mode::ALL {
        let on = m == cfg.review;
        mode = mode.child(
            Button::new(tr(m.label()))
                .variant(if on {
                    ButtonVariant::Submit
                } else {
                    ButtonVariant::Neutral
                })
                .control_size(ControlSize::Large)
                .on_press(move |s: &mut App| act(s, Action::AssistantReviewMode { mode: m }))
                .build(k)
                .key(format!("settings-assistant-review-mode-{}", m.key()))
                .role("radio")
                .a11y_selected(on),
        );
    }
    let host = cfg
        .backend
        .map(|b| openai::origin_of(&cfg.base_of(b)))
        .filter(|h| !h.trim_start_matches("://").is_empty())
        .unwrap_or_else(|| tr("your backend").to_owned());
    let mut review = stacked(tr("Automatic review"), mode, k)
        .child(hint(
            tr!(
                "Off unless you turn it on. It sends redacted error lines from the game's log to {} in the background, and leaves a short summary in the assistant. It never changes anything: proposals wait for you.",
                host
            ),
            k,
        ))
        .child(hint(
            tr("After each game session: once when a game RimHub started exits. During play: when new errors appear, at most about once a minute.").into(),
            k,
        ));
    if !allowed {
        review = review.child(
            text(tr("Allow a backend above first: review sends to it"))
                .key("settings-assistant-review-needs")
                .role("status")
                .font(k.ty.small)
                .color(k.c.warning.fg)
                .wrap(),
        );
    }

    let per_day = {
        let n = cfg.reviews_per_day;
        let step = |key: &str, glyph, label: &str, to: u32| {
            IconButton::new(glyph)
                .variant(IconButtonVariant::Ghost)
                .label(label.to_owned())
                .disabled(!review::PER_DAY.contains(&to))
                .on_press(move |s: &mut App| act(s, Action::AssistantReviewsPerDay { count: to }))
                .build(k)
                .key(key.to_owned())
                .help(label.to_owned())
        };
        let today = review::made_today(s);
        setting_row(
            tr("Reviews a day").into(),
            &tr!(
                "{} of {} used today. Only error groups not reviewed before are sent.",
                today,
                n
            ),
            row()
                .key("settings-assistant-reviews-per-day")
                .gap(6.0)
                .center_y()
                .child(step(
                    "settings-assistant-reviews-fewer",
                    &lucide::MINUS,
                    tr("Fewer reviews"),
                    n.saturating_sub(1),
                ))
                .child(
                    text(n.to_string())
                        .key("settings-assistant-reviews-count")
                        .font(k.ty.ui)
                        .color(k.c.text_base),
                )
                .child(step(
                    "settings-assistant-reviews-more",
                    &lucide::PLUS,
                    tr("More reviews"),
                    n + 1,
                )),
            k,
        )
    };

    let now = {
        let says = match s.chat.review.last.as_str() {
            "" => tr("Reads the game's log and sends the errors not reviewed before").to_owned(),
            last => last.to_owned(),
        };
        setting_row(
            tr("Review now").into(),
            &says,
            button(
                "settings-assistant-review-now",
                "Review now",
                allowed,
                Action::AssistantReviewNow,
                k,
            ),
            k,
        )
    };

    vec![
        (&["Show the assistant bubble", "Ctrl+J"], bubble),
        (
            &[
                "Automatic review",
                "After each game session",
                "During play",
                "log errors",
                "passive",
            ],
            review,
        ),
        (&["Reviews a day", "cost"], per_day),
        (&["Review now"], now),
    ]
}
