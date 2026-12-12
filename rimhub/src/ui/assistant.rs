//! The Assistant panel (A5): setup cards, the consent card, the key, then the chat. Every
//! control is an `Action` (`AssistantUse`, `AssistantConsent`, `AssistantAsk`, ...), so scripts
//! and tests drive the same paths as a click.
//!
//! The assistant's words are drawn as its words: a title the model gave a proposal is quoted
//! and attributed, never set as RimHub's own heading. Nothing is sent until the backend is
//! allowed on its consent card.

use crate::language::tr;
use crate::tr;
use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar as _,
    ScrollBarStyle, TextArea, TextInput,
};

use super::{act, lucide, surfaces};
use crate::app::{Action, App};
use crate::assistant::chat::{self, Entry, FREE_DAILY, PAID_DAILY, ToolState};
use crate::assistant::openai::{Backend, Failure, Secret};
use crate::assistant::proposals::{PatchCard, Proposal, Status};

/// Entries laid out: the last ones. Older ones stay in memory (bounded) but are not drawn, so a
/// long chat costs no more to show than a short one.
const SHOWN: usize = 60;

/// How wide the chat reads: past this the lines get too long.
const WIDE: f32 = 860.0;

enum View {
    Setup,
    Consent(Backend),
    Address,
    Key(Backend),
    Chat(Backend),
}

fn view(s: &App) -> View {
    let cfg = &s.settings.prefs.assistant;
    let Some(b) = cfg.backend else {
        return View::Setup;
    };
    if !cfg.allowed(b) {
        return View::Consent(b);
    }
    if b == Backend::Custom && cfg.custom_url.is_empty() {
        return View::Address;
    }
    // A key kept in the store is read in the background: the chat shows meanwhile.
    if b.needs_key() && !s.chat.has_key(b) && !cfg.keys_kept.contains(&b) {
        return View::Key(b);
    }
    View::Chat(b)
}

fn usage_chip(s: &App, b: Backend) -> String {
    let cfg = &s.settings.prefs.assistant;
    let model = cfg.models.get(b.id()).map(String::as_str).unwrap_or("");
    match b {
        Backend::OpenRouter if model.ends_with(":free") => {
            let cap = match s.chat.usage.as_ref().is_some_and(|u| !u.free_tier) {
                true => PAID_DAILY,
                false => FREE_DAILY,
            };
            tr!("{}/{} today", chat::requests_today(cfg), cap)
        }
        Backend::OpenRouter => match &s.chat.usage {
            Some(u) => tr!("{} used", format!("${:.2}", u.used)),
            None => String::new(),
        },
        b if b.is_local() => tr("On this PC").into(),
        _ => String::new(),
    }
}

pub fn body(s: &App, k: &Kit) -> El {
    let inner = match view(s) {
        View::Setup => setup(s, k),
        View::Consent(b) => consent(s, b, k),
        View::Address => address(s, k),
        View::Key(b) => key_card(s, b, k),
        View::Chat(b) => chat_view(s, b, k),
    };
    col()
        .key("assistant")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .fill(surfaces().win)
        .child(inner)
}

fn page() -> El {
    col()
        .w_full()
        .max_w(WIDE)
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .pt(10.0)
        .pb(12.0)
        .gap(10.0)
}

fn small(said: impl Into<String>, k: &Kit) -> El {
    text(said.into())
        .font(k.ty.small)
        .color(k.c.text_muted)
        .wrap()
}

fn button(key: &str, label: &str, variant: ButtonVariant, action: Action, k: &Kit) -> El {
    Button::new(label.to_owned())
        .variant(variant)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.to_owned())
}

/// A framed card: a title, what it says, and its one button.
fn card(key: &str, title: &str, says: &str, action: El, k: &Kit) -> El {
    col()
        .key(key.to_owned())
        .role("group")
        .label(title.to_owned())
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .radius(8.0)
        .border(1.0, k.c.border_weak)
        .child(
            text(title.to_owned())
                .font(k.ty.ui_medium)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(small(says, k))
        .child(row().w_full().flex_wrap().gap(8.0).child(action))
}

fn setup(s: &App, k: &Kit) -> El {
    let mut cards = page()
        .key("assistant-setup")
        .scroll(ScrollSpec::default())
        .child(
            text(tr("Set up the assistant"))
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(small(
            tr("It reads your load order, logs and mod files, explains what went wrong and proposes fixes. It never changes anything itself: you approve each proposal, and you save."),
            k,
        ));
    let choices = [
        (
            Backend::OpenRouter,
            tr("Use a free model (OpenRouter key)"),
            tr(
                "A free OpenRouter account gives a key. Questions go to OpenRouter and the model's provider.",
            ),
            tr("Use OpenRouter"),
        ),
        (
            Backend::Ollama,
            tr("Use a model on this PC (Ollama)"),
            tr("Nothing leaves this PC. Ollama must be running with a model that can use tools."),
            tr("Use Ollama"),
        ),
        (
            Backend::LmStudio,
            tr("Use a model on this PC (LM Studio)"),
            tr("Nothing leaves this PC. Start LM Studio's local server first."),
            tr("Use LM Studio"),
        ),
        (
            Backend::Custom,
            tr("Use another server"),
            tr("Any server that speaks the OpenAI chat protocol, at an address you give."),
            tr("Use my own server"),
        ),
    ];
    let clis = [
        (
            Backend::ClaudeCode,
            tr("Use my Claude Code"),
            tr(
                "Runs Claude Code on this PC with your own login. RimHub keeps it in its ask-first mode and refuses its file edits and commands.",
            ),
            tr("Use Claude Code"),
        ),
        (
            Backend::Codex,
            tr("Use my Codex"),
            tr(
                "Runs Codex on this PC with your own login. RimHub keeps it read-only and refuses its file edits and commands.",
            ),
            tr("Use Codex"),
        ),
        (
            Backend::Gemini,
            tr("Use my Gemini CLI"),
            tr(
                "Runs Gemini CLI on this PC with your own login, in its ask-first mode, and refuses its file edits and commands. RimHub's tools don't work with it yet, so it answers from what RimHub sends.",
            ),
            tr("Use Gemini CLI"),
        ),
    ];
    let found = clis.into_iter().filter(|(b, ..)| s.chat.found.offers(*b));
    for (b, title, says, label) in choices.into_iter().chain(found) {
        let mut buttons = row().w_full().flex_wrap().gap(8.0).center_y().child(button(
            &format!("assistant-use-{}", b.id()),
            label,
            ButtonVariant::Neutral,
            Action::AssistantUse { backend: b },
            k,
        ));
        // What was allowed can be taken back here at any time.
        if s.settings.prefs.assistant.allowed(b) {
            buttons = buttons
                .child(chip(
                    &format!("assistant-allowed-{}", b.id()),
                    tr("Allowed"),
                    None,
                    k,
                ))
                .child(button(
                    &format!("assistant-revoke-{}", b.id()),
                    tr("Stop allowing"),
                    ButtonVariant::GhostMuted,
                    Action::AssistantConsent {
                        backend: b,
                        allow: false,
                    },
                    k,
                ));
        }
        cards = cards.child(card(
            &format!("assistant-card-{}", b.id()),
            title,
            says,
            buttons,
            k,
        ));
    }
    cards.child(steps(s, k))
}

/// How many model steps one question may take, 4 to 20.
fn steps(s: &App, k: &Kit) -> El {
    row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(steps_row("assistant", s, k))
        .child(small(tr("At the limit it answers with what it has."), k))
}

/// The steps control, keyed `<prefix>-steps-*`: the setup cards' and Settings' share it.
pub(super) fn steps_row(prefix: &str, s: &App, k: &Kit) -> El {
    let n = s.settings.prefs.assistant.steps;
    let step = |key: &str, glyph, label: &str, to: usize| {
        IconButton::new(glyph)
            .variant(IconButtonVariant::Ghost)
            .label(label.to_owned())
            .disabled(!crate::assistant::openai::STEPS.contains(&to))
            .on_press(move |s: &mut App| act(s, Action::AssistantSteps { steps: to }))
            .build(k)
            .key(key.to_owned())
            .help(label.to_owned())
    };
    row()
        .key(format!("{prefix}-steps"))
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(step(
            &format!("{prefix}-steps-fewer"),
            &lucide::MINUS,
            tr("Fewer steps"),
            n.saturating_sub(1),
        ))
        .child(
            text(tr!("{} steps per question", n))
                .key(format!("{prefix}-steps-count"))
                .font(k.ty.small)
                .color(k.c.text_base),
        )
        .child(step(
            &format!("{prefix}-steps-more"),
            &lucide::PLUS,
            tr("More steps"),
            n + 1,
        ))
}

fn consent(s: &App, b: Backend, k: &Kit) -> El {
    let host = match b {
        b if b.is_acp() => tr(b.label()).to_owned(),
        Backend::Custom => {
            let url = &s.settings.prefs.assistant.custom_url;
            if url.is_empty() {
                tr("the server you give").to_owned()
            } else {
                url.clone()
            }
        }
        b => b.default_url().to_owned(),
    };
    let goes = if b.is_acp() {
        tr!(
            "Questions go to {} on this PC, which sends them on with your own login.",
            host
        )
    } else if b.is_local() {
        tr!("Questions go to {} on this PC and nowhere else.", host)
    } else {
        tr!("Questions go over the internet to {}.", host)
    };
    let mut c = page()
        .key("assistant-consent")
        .scroll(ScrollSpec::default())
        .child(
            text(tr!("Allow {}?", tr(b.label())))
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(small(goes, k))
        .child(small(
            tr("Each question sends the game version, your load order as package IDs, the current problems, whatever you attach, and what the assistant asks to read. Your name, folders, Steam id and save names are replaced first."),
            k,
        ));
    if b == Backend::OpenRouter {
        c = c.child(
            text(tr(
                "Free models: their providers may keep and train on what you send.",
            ))
            .font(k.ty.small)
            .color(k.c.warning.fg)
            .wrap(),
        );
    }
    if b.is_acp() {
        c = c.child(small(
            tr("RimHub starts it in an empty folder, in its ask-first mode, and refuses every edit and command it asks for. It can use RimHub's own tools."),
            k,
        ));
    }
    // Codex reads files outside its folder without asking (seen in A0): said once, here.
    if b == Backend::Codex {
        c = c.child(
            text(tr(
                "Codex can read any file on this PC without asking. RimHub can't stop that: keep secrets out of reach, or choose another backend.",
            ))
            .key("assistant-consent-codex")
            .font(k.ty.small)
            .color(k.c.warning.fg)
            .wrap(),
        );
    }
    c = c.child(small(
        tr("You can see exactly what is sent before any question, and take this back in the panel at any time."),
        k,
    ));
    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .child(button(
                "assistant-allow",
                tr("Allow"),
                ButtonVariant::Submit,
                Action::AssistantConsent {
                    backend: b,
                    allow: true,
                },
                k,
            ))
            .child(button(
                "assistant-sent",
                tr("What's sent"),
                ButtonVariant::Neutral,
                Action::AssistantPreview { show: true },
                k,
            ))
            .child(button(
                "assistant-switch",
                tr("Back"),
                ButtonVariant::GhostMuted,
                Action::AssistantSwitch,
                k,
            )),
    );
    if let Some(p) = &s.chat.preview {
        c = c.child(preview(p, k));
    }
    c
}

fn address(s: &App, k: &Kit) -> El {
    let input = TextInput::new(&s.chat.url_input)
        .placeholder("http://localhost:8080/v1")
        .label(tr("The server's address"))
        .width(None)
        .on_edit(|s: &mut App| &mut s.chat.url_input)
        .on_submit(|s: &mut App, _: &mut Tx| {
            let url = s.chat.url_input.text.clone();
            act(s, Action::AssistantUrl { url })
        })
        .build(k)
        .key("assistant-url");
    page()
        .key("assistant-address")
        .child(
            text(tr("Your own server"))
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(small(
            tr("Give the address up to /v1, as the server's documentation shows it."),
            k,
        ))
        .child(input)
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    Button::new(tr("Save the address"))
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| {
                            let url = s.chat.url_input.text.clone();
                            act(s, Action::AssistantUrl { url })
                        })
                        .build(k)
                        .key("assistant-url-save"),
                )
                .child(button(
                    "assistant-switch",
                    tr("Back"),
                    ButtonVariant::GhostMuted,
                    Action::AssistantSwitch,
                    k,
                )),
        )
}

fn key_card(s: &App, b: Backend, k: &Kit) -> El {
    let save = |s: &mut App| {
        let key = Secret::new(s.chat.key_input.text.clone());
        act(s, Action::AssistantSetKey { key })
    };
    let input = TextInput::new(&s.chat.key_input)
        .placeholder(tr("Paste your key"))
        .label(tr!("{} key", tr(b.label())))
        .secure()
        .width(None)
        .on_edit(|s: &mut App| &mut s.chat.key_input)
        .on_submit(move |s: &mut App, _: &mut Tx| save(s))
        .build(k)
        .key("assistant-key");
    page()
        .key("assistant-key-card")
        .child(
            text(tr!("Add your {} key", tr(b.label())))
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(small(
            tr("Make a free account at openrouter.ai and create a key under Keys. RimHub keeps it in your system's credential store, never in its own files."),
            k,
        ))
        .child(input)
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    Button::new(tr("Keep the key"))
                        .icon(&lucide::KEY)
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut App| save(s))
                        .build(k)
                        .key("assistant-key-save"),
                )
                .child(button(
                    "assistant-switch",
                    tr("Back"),
                    ButtonVariant::GhostMuted,
                    Action::AssistantSwitch,
                    k,
                )),
        )
}

fn chip(key: &str, label: &str, help: Option<&str>, k: &Kit) -> El {
    let c = row()
        .key(key.to_owned())
        .role("status")
        .label(label.to_owned())
        .h(22.0)
        .px(7.0)
        .center_y()
        .radius(5.0)
        .border(1.0, k.c.border_weak)
        .child(
            text(label.to_owned())
                .font(k.ty.small)
                .color(k.c.text_muted),
        );
    match help {
        Some(h) => c.help(h.to_owned()),
        None => c,
    }
}

fn bar(s: &App, b: Backend, k: &Kit) -> El {
    let cfg = &s.settings.prefs.assistant;
    let model = cfg.models.get(b.id()).cloned().unwrap_or_default();
    let shown = if model.is_empty() {
        tr("Pick a model").to_owned()
    } else {
        model.clone()
    };
    let picker = (!b.is_acp()).then(|| {
        Button::new(shown)
            .icon(&lucide::CHEVRON_DOWN)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| s.chat.picking_model = !s.chat.picking_model)
            .build(k)
            .key("assistant-model")
            .help(tr("Choose the model that answers"))
    });
    let used = usage_chip(s, b);
    let usage = (!used.is_empty()).then(|| {
        chip(
            "assistant-usage",
            &used,
            Some(tr(
                "Free models allow 50 requests a day, or 1,000 once you have bought $10 of credit.",
            )),
            k,
        )
    });
    row()
        .key("assistant-bar")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .child(
            text(tr(b.label()))
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        )
        .children(picker)
        .children(usage)
        .child(el().grow(1.0))
        .child(
            IconButton::new(&lucide::PLUS)
                .variant(IconButtonVariant::Ghost)
                .label(tr("New chat"))
                .on_press(|s: &mut App| act(s, Action::AssistantNew))
                .build(k)
                .key("assistant-new")
                .help(tr("New chat (Ctrl+N)")),
        )
        .child(
            Button::new(tr("What's sent"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| {
                    let show = s.chat.preview.is_none();
                    act(s, Action::AssistantPreview { show })
                })
                .build(k)
                .key("assistant-sent")
                .help(tr("See exactly what the next question sends (Ctrl+.)")),
        )
        .children(b.needs_key().then(|| {
            IconButton::new(&lucide::KEY)
                .variant(IconButtonVariant::Ghost)
                .label(tr("Forget the key"))
                .on_press(|s: &mut App| act(s, Action::AssistantForgetKey))
                .build(k)
                .key("assistant-forget-key")
                .help(tr("Forget the key kept in the credential store"))
        }))
        .child(
            IconButton::new(&lucide::SETTINGS)
                .variant(IconButtonVariant::Ghost)
                .label(tr("Change how the assistant answers"))
                .on_press(|s: &mut App| act(s, Action::AssistantSwitch))
                .build(k)
                .key("assistant-switch")
                .help(tr("Change how the assistant answers")),
        )
}

fn picker(s: &App, b: Backend, k: &Kit) -> El {
    let cfg = &s.settings.prefs.assistant;
    let current = cfg.models.get(b.id()).cloned().unwrap_or_default();
    let mut list = col()
        .key("assistant-models")
        .role("list")
        .label(tr("Models"))
        .w_full()
        .max_h(220.0)
        .gap(2.0)
        .padding(6.0)
        .radius(8.0)
        .border(1.0, k.c.border_weak)
        .scroll(ScrollSpec::default());
    if s.chat.loading_models {
        list = list.child(small(tr("Looking for models…"), k));
    }
    for (i, m) in s.chat.models.iter().take(80).enumerate() {
        let id = m.id.clone();
        let tag = match (&m.price, m.free) {
            (_, true) => tr("free").to_owned(),
            (Some(p), _) => p.clone(),
            _ => String::new(),
        };
        let on = m.id == current;
        list = list.child(
            row()
                .key(format!("assistant-model-{i}"))
                .role("button")
                .label(m.id.clone())
                .focusable(true)
                .w_full()
                .px(6.0)
                .py(4.0)
                .gap(8.0)
                .radius(5.0)
                .center_y()
                .hover(k.c.hover)
                .child(
                    text(m.id.clone())
                        .font(k.ty.small)
                        .color(if on { k.c.text_accent } else { k.c.text_base })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(text(tag).font(k.ty.small).color(k.c.text_faint))
                .on_press(move |s: &mut App| act(s, Action::AssistantModel { id: id.clone() })),
        );
    }
    if s.chat.models.is_empty() && !s.chat.loading_models {
        list = list.child(small(
            tr("The server listed no models that can use tools."),
            k,
        ));
    }
    list
}

fn preview(text_: &str, k: &Kit) -> El {
    col()
        .key("assistant-preview")
        .role("region")
        .label(tr("What's sent"))
        .w_full()
        .max_h(260.0)
        .padding(10.0)
        .gap(6.0)
        .radius(8.0)
        .border(1.0, k.c.border_base)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(tr("What's sent"))
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong)
                        .grow(1.0),
                )
                .child(
                    IconButton::new(&lucide::X)
                        .variant(IconButtonVariant::Ghost)
                        .label(tr("Close"))
                        .on_press(|s: &mut App| act(s, Action::AssistantPreview { show: false }))
                        .build(k)
                        .key("assistant-preview-close"),
                ),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(
                    text(text_.to_owned())
                        .font(k.ty.mono)
                        .color(k.c.text_base)
                        .wrap()
                        .selectable(true),
                ),
        )
}

fn chat_view(s: &App, b: Backend, k: &Kit) -> El {
    let c = &s.chat;
    let mut page = page().key("assistant-chat").child(bar(s, b, k));
    if c.picking_model && !b.is_acp() {
        page = page.child(picker(s, b, k));
    }
    if let Some(p) = &c.preview {
        page = page.child(preview(p, k));
    }
    page = page.child(transcript(s, k));
    if let Some(w) = c.waiting {
        page = page.child(small(tr!("Waiting {} seconds, as the server asked…", w), k));
    }
    if let Some(f) = &c.error {
        page = page.child(failure(s, f, k));
    }
    if cfg_key_loading(s, b) {
        page = page.child(small(tr("Reading your key from the credential store…"), k));
    }
    if c.session_only.contains(&b) {
        page = page.child(small(
            tr("No credential store is available: the key is kept for this session only."),
            k,
        ));
    }
    if !c.attached.is_empty() {
        page = page.child(attached(s, k));
    }
    page.child(input(s, k)).child(
        text(tr(
            "Answers can be wrong. The assistant only proposes changes; nothing reaches the game until you approve and Save.",
        ))
        .font(k.ty.text_xsmall)
        .color(k.c.text_faint)
        .wrap(),
    )
}

fn cfg_key_loading(s: &App, b: Backend) -> bool {
    b.needs_key() && !s.chat.has_key(b)
}

fn failure(s: &App, f: &Failure, k: &Kit) -> El {
    let ep = crate::assistant::chat::endpoint_of(s);
    let said = ep.map_or_else(String::new, |ep| f.say(&ep));
    row()
        .key("assistant-error")
        .role("alert")
        .label(said.clone())
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .padding(8.0)
        .radius(8.0)
        .border(1.0, k.c.warning.border)
        .child(icon(&lucide::ALERT, 14.0).color(k.c.warning.icon))
        .child(
            text(said)
                .font(k.ty.small)
                .color(k.c.text_base)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            Button::new(tr("Retry"))
                .icon(&lucide::REFRESH)
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::AssistantRetry))
                .build(k)
                .key("assistant-retry"),
        )
}

fn attached(s: &App, k: &Kit) -> El {
    s.chat.attached.iter().enumerate().fold(
        row()
            .key("assistant-attached")
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .center_y(),
        |r, (i, a)| r.child(chip(&format!("assistant-attached-{i}"), a, None, k)),
    )
}

fn input(s: &App, k: &Kit) -> El {
    let running = s.chat.is_running();
    let send = |s: &mut App| {
        let text = s.chat.input.text.clone();
        act(s, Action::AssistantAsk { text })
    };
    let area = TextArea::new(&s.chat.input)
        .placeholder(tr("Ask about your mods, a crash, a log line…"))
        .label(tr("Your question"))
        .auto_grow(1, 5)
        .width(None)
        .on_edit(|s: &mut App| &mut s.chat.input)
        .on_submit(move |s: &mut App, _: &mut Tx| send(s))
        .on_key(|s: &mut App, ev: &KeyEvent, _: &mut Tx| on_key(s, ev))
        .build(k)
        .key("assistant-input");
    let action = if running {
        Button::new(tr("Stop"))
            .icon(&lucide::X)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::AssistantStop))
            .build(k)
            .key("assistant-stop")
            .help(tr("Stop the answer (Esc)"))
    } else {
        Button::new(tr("Ask"))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| send(s))
            .build(k)
            .key("assistant-send")
            .help(tr("Send the question (Enter)"))
    };
    row()
        .key("assistant-compose")
        .w_full()
        .gap(8.0)
        .items_end()
        .child(area.grow(1.0).min_w(0.0))
        .child(action)
}

/// Keys the question box answers: Esc stops the answer, Ctrl+N starts over, Ctrl+. shows what
/// would be sent. Enter sends and Shift+Enter breaks the line (the box's own).
pub fn on_key(s: &mut App, ev: &KeyEvent) -> bool {
    if ev.key == Key::Escape && s.chat.is_running() {
        act(s, Action::AssistantStop);
        return true;
    }
    if ev.is_command('n') {
        act(s, Action::AssistantNew);
        return true;
    }
    if ev.is_command('.') {
        let show = s.chat.preview.is_none();
        act(s, Action::AssistantPreview { show });
        return true;
    }
    false
}

fn transcript(s: &App, k: &Kit) -> El {
    let c = &s.chat;
    let mut list = col()
        .key("assistant-transcript")
        .role("log")
        .label(tr("The conversation"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .scroll(ScrollSpec { stick_bottom: true });
    if c.entries.is_empty() {
        list = list.child(small(
            tr("Ask about a crash, a log line, or why a mod misbehaves. Right-click a mod or open a log error and choose to ask about it."),
            k,
        ));
    }
    let hidden = c.entries.len().saturating_sub(SHOWN);
    if hidden > 0 {
        list = list.child(
            text(tr!(
                "{} earlier messages are not shown; New chat clears them",
                hidden
            ))
            .key("assistant-hidden")
            .font(k.ty.small)
            .color(k.c.text_faint)
            .px(10.0)
            .wrap(),
        );
    }
    for (i, e) in c.entries.iter().enumerate().skip(hidden) {
        list = list.child(entry(s, i, e, k));
    }
    list.scroll_bar_styled(ScrollBarStyle::from_kit(k))
}

fn who(name: &str, accent: bool, k: &Kit) -> El {
    text(name.to_owned())
        .font(k.ty.small_medium)
        .color(if accent {
            k.c.text_accent
        } else {
            k.c.text_muted
        })
}

fn entry(s: &App, i: usize, e: &Entry, k: &Kit) -> El {
    match e {
        Entry::You {
            text: said,
            attached,
        } => col()
            .key(format!("assistant-you-{i}"))
            .w_full()
            .padding(10.0)
            .gap(4.0)
            .radius(8.0)
            .fill(k.c.layer_02)
            .child(who(tr("You"), false, k))
            .child(
                text(said.clone())
                    .font(k.ty.small)
                    .color(k.c.text_strong)
                    .wrap()
                    .selectable(true),
            )
            .children(
                (!attached.is_empty()).then(|| small(tr!("Attached: {}", attached.join("; ")), k)),
            ),
        Entry::Said { shown, .. } => col()
            .key(format!("assistant-said-{i}"))
            .w_full()
            .px(10.0)
            .gap(4.0)
            .child(who(tr("Assistant"), true, k))
            .child(
                text(shown.clone())
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .wrap()
                    .selectable(true),
            ),
        Entry::Tool {
            name, args, state, ..
        } => tool_row(i, name, args, state, k),
        Entry::Proposal(id) => match s.assistant.get(*id) {
            Some(p) => proposal(p, k),
            None => el().key(format!("assistant-gone-{i}")),
        },
        Entry::Review(what) => row()
            .key(format!("assistant-review-{i}"))
            .w_full()
            .px(10.0)
            .pt(4.0)
            .gap(6.0)
            .center_y()
            .child(icon(&rune_kit::glyphs::SPARKLE, 12.0).color(k.c.icon_accent))
            .child(
                text(tr!("{}: {}", tr("Automatic review"), what))
                    .font(k.ty.small_medium)
                    .color(k.c.text_accent)
                    .wrap(),
            ),
        Entry::Note(said) => text(said.clone())
            .key(format!("assistant-note-{i}"))
            .font(k.ty.small)
            .color(k.c.text_faint)
            .px(10.0)
            .wrap(),
    }
}

/// One line per tool call, folded: what was asked and how it went.
fn tool_row(i: usize, name: &str, args: &str, state: &ToolState, k: &Kit) -> El {
    let (mark, color, note) = match state {
        ToolState::Running => ("…", k.c.text_faint, String::new()),
        ToolState::Done(n) => ("✓", k.c.success.fg, n.clone()),
        ToolState::Failed(n) => ("✗", k.c.warning.fg, n.clone()),
    };
    let short: String = args.chars().take(80).collect();
    let line = format!("{name} {short}  {mark} {note}");
    row()
        .key(format!("assistant-tool-{i}"))
        .role("listitem")
        .label(line.clone())
        .w_full()
        .px(10.0)
        .gap(6.0)
        .center_y()
        .child(text("▸".to_owned()).font(k.ty.small).color(k.c.text_faint))
        .child(
            text(format!("{name} {short}"))
                .font(k.ty.mono)
                .color(k.c.text_muted)
                .truncate()
                .shrink_by(1.0),
        )
        .child(
            text(format!("{mark} {note}"))
                .font(k.ty.small)
                .color(color)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// A proposal as a card. A/D/V act on it while it has focus. A title the model gave is quoted
/// and attributed to it; the heading is RimHub's own.
fn proposal(p: &Proposal, k: &Kit) -> El {
    let id = p.id;
    let pending = p.status == Status::Pending;
    let mut card = col()
        .key(format!("assistant-proposal-{id}"))
        .role("group")
        .label(tr!("Proposal: {}", tr(&p.title)))
        .focusable(true)
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .radius(8.0)
        .border(
            1.0,
            if pending {
                k.c.text_accent.alpha(0.5)
            } else {
                k.c.border_weak
            },
        )
        .on_key(move |s: &mut App, ev: &KeyEvent, _: &mut Tx| proposal_key(s, id, ev))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(tr!("Proposal: {}", tr(&p.title)))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong)
                        .grow(1.0)
                        .truncate(),
                )
                .children(match p.status {
                    Status::Pending => None,
                    Status::Approved => Some(chip("assistant-status", tr("Approved"), None, k)),
                    Status::Dismissed => Some(chip("assistant-status", tr("Dismissed"), None, k)),
                }),
        );
    if let Some(said) = &p.said_title {
        card = card.child(
            text(tr!("The assistant called it: “{}”", said))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap(),
        );
    }
    if let Some(patch) = &p.patch {
        card = patch_body(card, id, patch, k);
    }
    for (n, line) in p.lines.iter().enumerate().filter(|_| p.patch.is_none()) {
        card = card.child(
            text(line.clone())
                .key(format!("assistant-proposal-{id}-line-{n}"))
                .font(k.ty.small)
                .color(k.c.text_base)
                .wrap(),
        );
    }
    let button = |key: &str, label: String, variant, action: Action, help: &str| {
        Button::new(label)
            .variant(variant)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, action.clone()))
            .build(k)
            .key(format!("assistant-{key}-{id}"))
            .help(help.to_owned())
    };
    let mut actions = row().w_full().gap(8.0).flex_wrap().center_y();
    if pending && p.patch.is_some() {
        actions = actions
            .child(button(
                "approve",
                tr("Approve and turn on (A)").into(),
                ButtonVariant::Submit,
                Action::AssistantApprove { id },
                tr("Write this patch into RimHub Patches and turn that mod on. Save writes the load order; History takes the patch back."),
            ))
            .child(button(
                "approve-only",
                tr("Write only").into(),
                ButtonVariant::Neutral,
                Action::AssistantApproveOnly { id },
                tr("Write this patch into RimHub Patches and leave that mod as it is."),
            ))
            .child(button(
                "dismiss",
                tr("Dismiss (D)").into(),
                ButtonVariant::GhostMuted,
                Action::AssistantDismiss { id },
                tr("Drop this proposal; nothing changes."),
            ));
    } else if pending {
        actions = actions
            .child(button(
                "approve",
                tr("Approve (A)").into(),
                ButtonVariant::Submit,
                Action::AssistantApprove { id },
                tr("Do these changes in your load order. Undo takes them back; nothing reaches the game until you Save."),
            ))
            .child(button(
                "dismiss",
                tr("Dismiss (D)").into(),
                ButtonVariant::GhostMuted,
                Action::AssistantDismiss { id },
                tr("Drop this proposal; nothing changes."),
            ));
    }
    if p.patch.is_none() {
        actions = actions.child(button(
            "view",
            tr("View on Mods (V)").into(),
            ButtonVariant::Neutral,
            Action::AssistantView { id },
            tr("Show what this is about on the Mods screen."),
        ));
    }
    card.child(actions).child(
        text(tr(if p.patch.is_some() {
            "Nothing is written until you approve. History can take the patch back."
        } else {
            "Nothing reaches the game until you Save; Undo keeps the old order."
        }))
        .font(k.ty.text_xsmall)
        .color(k.c.text_faint)
        .wrap(),
    )
}

/// The XML a patch proposal would write, as a bounded, selectable preview.
const PREVIEW_HEIGHT: f32 = 220.0;

/// A patch proposal's body: what it patches, the steps, where the file goes, and the XML.
fn patch_body(card: El, id: u64, patch: &PatchCard, k: &Kit) -> El {
    let small =
        |key: String, line: String, color| text(line).key(key).font(k.ty.small).color(color).wrap();
    card.child(small(
        format!("assistant-proposal-{id}-target"),
        if patch.package.is_empty() {
            patch.target.clone()
        } else {
            tr!("Patches {} ({})", patch.target, patch.package)
        },
        k.c.text_base,
    ))
    .child(small(
        format!("assistant-proposal-{id}-step-0"),
        tr!(
            "1. Write Patches/{} into RimHub Patches, a local mod RimHub keeps (made the first time, never in the patched mod's folder)",
            patch.file
        ),
        k.c.text_base,
    ))
    .child(small(
        format!("assistant-proposal-{id}-step-1"),
        tr("2. Optional: turn on RimHub Patches, if it is off (Write only skips this)").into(),
        k.c.text_base,
    ))
    .children(patch.replaces.then(|| {
        small(
            format!("assistant-proposal-{id}-replaces"),
            tr!("Replaces Patches/{}", patch.file),
            k.c.text_accent,
        )
    }))
    .child(
        text(patch.dest.clone())
            .key(format!("assistant-proposal-{id}-dest"))
            .font(k.ty.mono)
            .color(k.c.text_muted)
            .wrap()
            .selectable(true),
    )
    .child(
        col()
            .key(format!("assistant-proposal-{id}-xml"))
            .role("group")
            .label(tr("The patch's XML"))
            .w_full()
            .max_h(PREVIEW_HEIGHT)
            .padding(8.0)
            .radius(6.0)
            .border(1.0, k.c.border_weak)
            .scroll(ScrollSpec::default())
            .child(
                text(patch.xml.clone())
                    .font(k.ty.mono)
                    .color(k.c.text_base)
                    .wrap()
                    .selectable(true),
            ),
    )
}

/// A, D and V on a focused proposal card.
pub fn proposal_key(s: &mut App, id: u64, ev: &KeyEvent) -> bool {
    if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd {
        return false;
    }
    let Key::Text(t) = &ev.key else { return false };
    let action = match t.to_lowercase().as_str() {
        "a" => Action::AssistantApprove { id },
        "d" => Action::AssistantDismiss { id },
        "v" => Action::AssistantView { id },
        _ => return false,
    };
    act(s, action);
    true
}
