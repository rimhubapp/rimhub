//! The Assistant panel (A5): setup cards, the consent card, the key, then the chat. Every
//! control is an `Action` (`AssistantUse`, `AssistantConsent`, `AssistantAsk`, ...), so scripts
//! and tests drive the same paths as a click.
//!
//! The assistant's words are drawn as its words: a title the model gave a proposal is quoted
//! and attributed, never set as RimHub's own heading. Nothing is sent until the backend is
//! allowed on its consent card.
//!
//! Drawn in Atlas wherever it is shown (the docked panel, the floating chat, and over Mods too):
//! the chats of this session sit in a drawer, answers read as Markdown with copyable code
//! blocks, and the question box stays pinned under the transcript.

use crate::language::tr;
use crate::tr;
use rune::{El, Key, KeyEvent, ScrollSpec, Span, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar as _,
    ScrollBarStyle, TextArea, TextInput,
};

use super::{act, atlas, lucide};
use crate::app::{Action, App};
use crate::assistant::chat::{self, Entry, FREE_DAILY, PAID_DAILY, ToolState};
use crate::assistant::openai::{self, Backend, Failure, Secret};
use crate::assistant::proposals::{PatchCard, Proposal, Status};

/// Entries laid out: the last ones. Older ones stay in memory (bounded) but are not drawn, so a
/// long chat costs no more to show than a short one.
const SHOWN: usize = 60;

/// How wide the chat reads: past this the lines get too long.
const WIDE: f32 = 860.0;

/// The history drawer's width when it sits beside the chat.
const DRAWER_WIDTH: f32 = 220.0;

/// The model picker lists OpenRouter's paid models: off until the player asks, for this run
/// only, so a paid model is never one click away by accident. A view toggle like
/// `chat.picking_model`; it lives here so the setup work stays out of `chat.rs`.
// Wiring note for chat.rs's owner: this may move to a `show_paid: bool` on the chat state.
static SHOW_PAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The history drawer is open. A view toggle, like `SHOW_PAID`: not kept between runs.
static DRAWER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn show_paid() -> bool {
    SHOW_PAID.load(std::sync::atomic::Ordering::Relaxed)
}

fn set_show_paid(on: bool) {
    SHOW_PAID.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn drawer_open() -> bool {
    DRAWER.load(std::sync::atomic::Ordering::Relaxed)
}

fn set_drawer(on: bool) {
    DRAWER.store(on, std::sync::atomic::Ordering::Relaxed);
}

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
    // The address comes first: a server with none can't be allowed (consent is given to an
    // address), so asking for consent first made Allow do nothing.
    if b == Backend::Custom && cfg.custom_url.trim().is_empty() {
        return View::Address;
    }
    if !cfg.allowed(b) {
        return View::Consent(b);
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
        Backend::OpenRouter if openai::is_free_model(model) => {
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

pub fn body(s: &App, _kit: &Kit) -> El {
    // The same look wherever the assistant is drawn, Mods' classic kit included.
    let ak = crate::theme::atlas_kit();
    let k = &ak;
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
        .fill(atlas::t().canvas)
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

/// A view's title: the heading size, in the strong ink.
fn title(said: impl Into<String>, k: &Kit) -> El {
    text(said.into())
        .font(atlas::heading_style())
        .color(k.c.text_strong)
        .wrap()
}

fn button(key: &str, label: &str, variant: ButtonVariant, action: Action, k: &Kit) -> El {
    Button::new(label.to_owned())
        .variant(variant)
        .control_size(ControlSize::Large)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.to_owned())
}

/// A choice on the setup view: its title, what it says, and its buttons, over a hairline.
fn card(key: &str, title: &str, says: &str, action: El, k: &Kit) -> El {
    col()
        .key(key.to_owned())
        .role("group")
        .label(title.to_owned())
        .w_full()
        .py(14.0)
        .gap(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], atlas::t().line)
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
        .child(title(tr("Set up the assistant"), k))
        .child(small(
            tr("It reads your load order, logs and mod files, explains what went wrong and proposes fixes. It never changes anything itself: you approve each proposal, and you save."),
            k,
        ));
    let cfg = &s.settings.prefs.assistant;
    let choices = [
        (
            Backend::OpenRouter,
            tr("Use a free model (OpenRouter key)"),
            tr(
                "A free OpenRouter account gives a key. RimHub uses OpenRouter's free models unless you choose a paid one. Questions go to OpenRouter and the model's provider.",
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
            Backend::Custom,
            tr("Use another server"),
            tr(
                "Unsloth, llama.cpp, vLLM or any server that speaks the OpenAI chat protocol, at an address you give.",
            ),
            tr("Use my own server"),
        ),
    ];
    // A backend no longer offered stays here while it is chosen or allowed, so it can still be
    // used or taken back.
    let legacy = Backend::LEGACY
        .into_iter()
        .filter(|&b| cfg.backend == Some(b) || cfg.allowed(b))
        .map(|b| {
            (
                b,
                tr(b.label()),
                tr("No longer offered for new setups: use another server at its address instead."),
                tr("Keep using it"),
            )
        });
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
    for (b, title, says, label) in choices.into_iter().chain(legacy).chain(found) {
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
        .child(title(tr!("Allow {}?", tr(b.label())), k))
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

/// Usual addresses of servers people run on this PC, shown as examples on the address card.
const EXAMPLES: [(&str, &str); 3] = [
    ("Unsloth / llama-server", "http://127.0.0.1:8001/v1"),
    ("llama.cpp", "http://localhost:8080/v1"),
    ("vLLM", "http://localhost:8000/v1"),
];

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
        .child(title(tr("Your own server"), k))
        .child(small(
            tr("Give the address up to /v1, as the server's documentation shows it. Start the server first."),
            k,
        ))
        .child(small(
            EXAMPLES
                .iter()
                .map(|(name, url)| format!("{name}: {url}"))
                .collect::<Vec<_>>()
                .join(" · "),
            k,
        ))
        .child(small(
            tr("Unsloth and other servers: copy the address the server shows when it starts. An address on another computer must use https."),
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
                        .control_size(ControlSize::Large)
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

/// OpenRouter's key, step by step: where to get it, and what it costs.
const OPENROUTER_STEPS: [&str; 4] = [
    "1. Make a free account at openrouter.ai.",
    "2. Open Keys (openrouter.ai/settings/keys) and choose Create API Key. A credit limit isn't needed for free models.",
    "3. Copy the key and paste it below. RimHub keeps it in your system's credential store, never in its own files.",
    "4. RimHub then uses openrouter/free, which picks a free model for each question. Paid models stay hidden until you turn them on in the model list.",
];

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
        .child(title(tr!("Add your {} key", tr(b.label())), k))
        .children(
            OPENROUTER_STEPS
                .iter()
                .enumerate()
                .map(|(i, step)| small(tr(step), k).key(format!("assistant-key-step-{}", i + 1))),
        )
        .child(input)
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    Button::new(tr("Keep the key"))
                        .icon(&lucide::KEY)
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Large)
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
            .control_size(ControlSize::Large)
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
        // Every saved chat and the one on screen, in a drawer opened and closed here.
        .child({
            let open = drawer_open();
            let n = s.chat.history.len();
            let label: String = match n {
                0 => tr("History").into(),
                _ => tr!("History · {}", n),
            };
            Button::new(label)
                .icon(if open {
                    &lucide::CHEVRON_UP
                } else {
                    &lucide::CHEVRON_DOWN
                })
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Large)
                .on_press(|_: &mut App| set_drawer(!drawer_open()))
                .build(k)
                .key("assistant-history")
                .a11y_selected(open)
                .help(tr("Earlier chats saved on this PC"))
        })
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
                .control_size(ControlSize::Large)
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
        // A docked panel has no title-bar close button: its own bar closes it.
        .children(chat::docked_visible(s).then(|| {
            IconButton::new(&lucide::X)
                .variant(IconButtonVariant::Ghost)
                .label(tr("Close the assistant"))
                .on_press(|s: &mut App| {
                    act(
                        s,
                        Action::Close {
                            panel: crate::layout::Panel::Assistant,
                        },
                    )
                })
                .build(k)
                .key("assistant-hide")
                .help(tr("Close the assistant; the conversation stays in History"))
        }))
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
    let shown = openai::shown_models(b, &s.chat.models, show_paid(), &current);
    let hidden = s.chat.models.len() - shown.len();
    for (i, m) in shown.into_iter().take(80).enumerate() {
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
    if b != Backend::OpenRouter {
        return list;
    }
    // Paid models are opt in: hidden until asked for, and said plainly when shown.
    let paid = if show_paid() {
        col()
            .w_full()
            .gap(6.0)
            .child(
                text(tr(
                    "Paid models charge your OpenRouter credit for every question and every step it takes.",
                ))
                .key("assistant-paid-warning")
                .font(k.ty.small)
                .color(k.c.warning.fg)
                .wrap(),
            )
            .child(
                Button::new(tr("Hide paid models"))
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Large)
                    .on_press(|_: &mut App| set_show_paid(false))
                    .build(k)
                    .key("assistant-paid-toggle"),
            )
    } else {
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(small(
                tr!(
                    "Only free models are listed. {} paid models are hidden.",
                    hidden
                ),
                k,
            ))
            .child(
                Button::new(tr("Show paid models"))
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Large)
                    .on_press(|_: &mut App| set_show_paid(true))
                    .build(k)
                    .key("assistant-paid-toggle"),
            )
    };
    list.child(paid)
}

/// "What's sent" for the next question: the text as it would leave this PC, and a way to close it.
fn preview(text_: &str, k: &Kit) -> El {
    col()
        .key("assistant-preview")
        .role("region")
        .label(tr("What's sent"))
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .radius(8.0)
        .border(1.0, atlas::t().line)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(tr("What's sent"))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong)
                        .grow(1.0)
                        .min_w(0.0),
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
        // The text's own height, up to a limit: a growing child laid out at zero height inside
        // the consent card's scrolling page, so "What's sent" showed empty there.
        .child(
            col()
                .key("assistant-preview-text")
                .w_full()
                .max_h(220.0)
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
    let body = match c.reading.and_then(|i| c.history.get(i)) {
        Some(chat) => reading(chat, k),
        None => conversation(s, b, k),
    };
    if !drawer_open() {
        return page.child(body);
    }
    // The drawer sits beside the chat when the page is wide enough, above it when not.
    if atlas::narrow(s) {
        page.child(drawer(s, k, false)).child(body)
    } else {
        page.child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(16.0)
                .child(drawer(s, k, true))
                .child(body.grow(1.0).min_w(0.0).h_full()),
        )
    }
}

/// The saved chats, each opened from here. Closing the drawer changes nothing.
fn drawer(s: &App, k: &Kit, wide: bool) -> El {
    let c = &s.chat;
    let list = col()
        .key("assistant-drawer")
        .role("region")
        .label(tr("Saved chats"))
        .gap(4.0)
        .scroll(ScrollSpec::default());
    let mut list = match wide {
        true => list.w(DRAWER_WIDTH).h_full().min_h(0.0),
        false => list.w_full().max_h(260.0),
    };
    list = list.child(atlas::label(tr!("{} saved", c.history.len())));
    if c.history.is_empty() {
        list = list.child(atlas::meta(tr(
            "No saved chats yet. A chat is saved when you start a new one or close RimHub.",
        )));
    }
    for (i, chat) in c.history.iter().enumerate() {
        list = list.child(
            atlas::item(
                &format!("chat-history-{i}"),
                chat_title(chat),
                c.reading == Some(i),
            )
            .on_press(move |s: &mut App| act(s, Action::AssistantHistory { index: Some(i) }))
            .child(atlas::item_text(chat_title(chat), "")),
        );
    }
    list.child(atlas::divider())
        .child(atlas::meta(tr!(
            "Up to {} chats are kept redacted in RimHub's folder. Clear history deletes them.",
            crate::assistant::store::KEPT
        )))
        .child(button(
            "chat-forget",
            tr("Clear history"),
            ButtonVariant::Neutral,
            Action::AssistantForgetHistory,
            k,
        ))
}

/// A saved chat's first words, skipping the speaker labels: its row in the drawer.
fn chat_title(chat: &str) -> String {
    chat.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && *line != "**You**" && *line != "**Assistant**")
        .unwrap_or("")
        .chars()
        .take(60)
        .collect()
}

/// One earlier chat, read in full. Its own Back button returns to the current chat.
fn reading(chat: &str, k: &Kit) -> El {
    col()
        .key("chat-reading")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(markdown("chat-reading", chat, k)),
        )
        .child(button(
            "chat-back",
            tr("Back to current chat"),
            ButtonVariant::Neutral,
            Action::AssistantHistory { index: None },
            k,
        ))
}

/// The conversation: the transcript, what is waiting or wrong, and the question box pinned
/// under them.
fn conversation(s: &App, b: Backend, k: &Kit) -> El {
    let c = &s.chat;
    let mut main = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(transcript(s, k));
    if c.is_running() && c.waiting.is_none() {
        main = main.child(busy(s, k));
    }
    if let Some(w) = c.waiting {
        main = main.child(small(tr!("Waiting {} seconds, as the server asked…", w), k));
    }
    if let Some(f) = &c.error {
        main = main.child(failure(s, f, k));
    }
    if cfg_key_loading(s, b) {
        main = main.child(small(tr("Reading your key from the credential store…"), k));
    }
    if c.session_only.contains(&b) {
        main = main.child(small(
            tr("No credential store is available: the key is kept for this session only."),
            k,
        ));
    }
    if !c.attached.is_empty() {
        main = main.child(attached(s, k));
    }
    main.child(input(s, k)).child(
        text(tr(
            "Answers can be wrong. The assistant only proposes changes; nothing reaches the game until you approve and Save.",
        ))
        .font(k.ty.text_xsmall)
        .color(k.c.text_faint)
        .wrap(),
    )
}

/// The status while an answer is on its way: a spinner and the words for it.
fn busy(s: &App, k: &Kit) -> El {
    let says = match s.chat.entries.last() {
        Some(Entry::Said { .. }) => tr("Writing a reply…"),
        _ => tr("Waiting for a response…"),
    };
    row()
        .key("assistant-busy")
        .role("status")
        .label(says)
        .gap(8.0)
        .center_y()
        .child(rune_kit::Spinner::new().size(14.0).build(k))
        .child(text(says).font(k.ty.small_medium).color(k.c.text_accent))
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
        .padding(10.0)
        .radius(10.0)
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
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::AssistantRetry))
                .build(k)
                .key("assistant-retry"),
        )
}

/// What the next question is about, each as a chip whose × takes it away.
fn attached(s: &App, k: &Kit) -> El {
    s.chat.attached.iter().enumerate().fold(
        row()
            .key("assistant-attached")
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .center_y(),
        |r, (i, a)| {
            r.child(
                row()
                    .key(format!("assistant-attached-chip-{i}"))
                    .gap(4.0)
                    .pl(10.0)
                    .pr(4.0)
                    .center_y()
                    .radius(999.0)
                    .fill(atlas::t().ctl)
                    .border(1.0, atlas::t().line)
                    .child(
                        text(a.chars().take(32).collect::<String>())
                            .font(k.ty.small_medium)
                            .color(k.c.text_base)
                            .truncate(),
                    )
                    .child(
                        IconButton::new(&lucide::X)
                            .variant(IconButtonVariant::Ghost)
                            .control_size(ControlSize::Large)
                            .label(tr("Remove attachment"))
                            .on_press(move |s: &mut App| {
                                act(s, Action::AssistantDetach { index: i })
                            })
                            .build(k)
                            .key(format!("assistant-attached-{i}"))
                            .help(tr!("Remove attachment · {}", a)),
                    ),
            )
        },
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
            .control_size(ControlSize::Large)
            .on_press(|s: &mut App| act(s, Action::AssistantStop))
            .build(k)
            .key("assistant-stop")
            .help(tr("Stop the answer (Esc)"))
    } else {
        Button::new(tr("Ask"))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| send(s))
            .build(k)
            .key("assistant-send")
            .help(tr("Send the question (Enter)"))
    };
    // The question box and Ask stay together under the transcript.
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
        // The guides start a question; they are shown only while the box is empty.
        let guides = (c.input.text.is_empty() && c.attached.is_empty()).then(|| {
            [
                (
                    "assistant-guide-patch",
                    tr("Make a patch"),
                    tr(
                        "Use the XML patching guide. Walk me through a small compatibility patch, starting with the target Def and how to verify it.",
                    ),
                ),
                (
                    "assistant-guide-order",
                    tr("Check load order"),
                    tr(
                        "Use the load order guide to explain any dependency or ordering issues. Ask before proposing changes.",
                    ),
                ),
            ]
            .into_iter()
            .fold(
                row().w_full().gap(8.0).flex_wrap(),
                |r, (key, label, prompt)| {
                    r.child(
                        Button::new(label)
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Large)
                            .on_press(move |s: &mut App| {
                                s.chat.input = rune::TextEdit::new(prompt);
                                s.chat.preview = None;
                            })
                            .build(k)
                            .key(key),
                    )
                },
            )
        });
        list = list.child(atlas::empty(
            "assistant-empty",
            &rune_kit::glyphs::SPARKLE,
            tr("Ask about your mods"),
            tr("Right-click a mod or select a log error to attach it. Built-in guides cover load order, errors and XML patches."),
            guides,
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
        if let Entry::Note(_) = e
            && !c.is_running()
        {
            list = list.child(
                row().child(
                    button(
                        &format!("assistant-remove-{i}"),
                        tr("Remove"),
                        ButtonVariant::Neutral,
                        Action::AssistantRemove { index: i },
                        k,
                    )
                    .help(tr(
                        "Remove this message and reset model context. Other messages stay visible.",
                    )),
                ),
            );
        }
    }
    list.scroll_bar_styled(ScrollBarStyle::from_kit(k))
}

/// The quiet actions on a message's heading line: copy an answer, and remove a message (which
/// resets the model's context, and says so). Only while no answer is on its way.
fn message_actions(s: &App, i: usize, e: &Entry, k: &Kit) -> Option<El> {
    if s.chat.is_running() {
        return None;
    }
    let mut actions = row().gap(2.0).center_y();
    match e {
        Entry::Said { shown, .. } => {
            let copied = shown.clone();
            actions = actions.child(
                IconButton::new(&lucide::COPY)
                    .variant(IconButtonVariant::Ghost)
                    .control_size(ControlSize::Large)
                    .label(tr("Copy the answer"))
                    .on_press(move |s: &mut App| s.clipboard = Some(copied.clone()))
                    .build(k)
                    .key(format!("assistant-copy-{i}"))
                    .help(tr("Copy the answer")),
            );
        }
        Entry::You { .. } => {}
        _ => return None,
    }
    Some(
        actions.child(
            button(
                &format!("assistant-remove-{i}"),
                tr("Remove"),
                ButtonVariant::GhostMuted,
                Action::AssistantRemove { index: i },
                k,
            )
            .help(tr(
                "Remove this message and reset model context. Other messages stay visible.",
            )),
        ),
    )
}

/// A message's name, with its quiet actions at the end of the same line.
fn heading_line(name: El, actions: Option<El>) -> El {
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(name)
        .child(el().grow(1.0))
        .children(actions)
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

#[derive(Clone, Debug, PartialEq)]
enum Block {
    Heading {
        level: u8,
        text: String,
    },
    Para(String),
    ListItem {
        marker: String,
        indent: usize,
        text: String,
    },
    Quote(String),
    Rule,
    Code {
        lang: String,
        text: String,
    },
}

const MOST_BLOCKS: usize = 160;

/// Splits an answer into block-level Markdown: headings, paragraphs, lists, quotes, rules and
/// fenced code blocks. Inline marks stay in the text for [`inline_markdown`] to style.
fn blocks(source: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let mut quote: Vec<String> = Vec::new();
    let mut code: Option<(String, Vec<String>)> = None;

    let flush_para = |out: &mut Vec<Block>, para: &mut Vec<String>| {
        if !para.is_empty() {
            out.push(Block::Para(para.join("\n")));
            para.clear();
        }
    };
    let flush_quote = |out: &mut Vec<Block>, quote: &mut Vec<String>| {
        if !quote.is_empty() {
            out.push(Block::Quote(quote.join("\n")));
            quote.clear();
        }
    };

    for raw in source.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if let Some((lang, lines)) = code.as_mut() {
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                let lang = lang.clone();
                let text = lines.join("\n");
                out.push(Block::Code { lang, text });
                code = None;
            } else {
                lines.push(line.to_owned());
            }
            continue;
        }
        if let Some(lang) = trimmed
            .strip_prefix("```")
            .or_else(|| trimmed.strip_prefix("~~~"))
        {
            flush_para(&mut out, &mut para);
            flush_quote(&mut out, &mut quote);
            let lang = lang.split_whitespace().next().unwrap_or("").to_owned();
            code = Some((lang, Vec::new()));
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut out, &mut para);
            flush_quote(&mut out, &mut quote);
            continue;
        }
        if let Some(level) = heading_level(trimmed) {
            flush_para(&mut out, &mut para);
            flush_quote(&mut out, &mut quote);
            let text = trimmed[level as usize..].trim().to_owned();
            out.push(Block::Heading { level, text });
            continue;
        }
        if is_rule(trimmed) {
            flush_para(&mut out, &mut para);
            flush_quote(&mut out, &mut quote);
            out.push(Block::Rule);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            flush_para(&mut out, &mut para);
            quote.push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
            continue;
        }
        flush_quote(&mut out, &mut quote);
        if let Some((marker, indent, text)) = list_item(line) {
            flush_para(&mut out, &mut para);
            out.push(Block::ListItem {
                marker,
                indent,
                text,
            });
            continue;
        }
        para.push(trimmed.to_owned());
    }
    if let Some((lang, lines)) = code {
        out.push(Block::Code {
            lang,
            text: lines.join("\n"),
        });
    }
    flush_para(&mut out, &mut para);
    flush_quote(&mut out, &mut quote);
    if out.len() > MOST_BLOCKS {
        out.truncate(MOST_BLOCKS);
        out.push(Block::Para("…".to_owned()));
    }
    out
}

fn heading_level(line: &str) -> Option<u8> {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && (line.len() == hashes || line.as_bytes()[hashes] == b' ') {
        Some(hashes as u8)
    } else {
        None
    }
}

fn is_rule(line: &str) -> bool {
    let mut mark = None;
    let mut n = 0;
    for c in line.chars() {
        if c.is_whitespace() {
            continue;
        }
        if !matches!(c, '-' | '*' | '_') {
            return false;
        }
        match mark {
            Some(m) if m != c => return false,
            _ => mark = Some(c),
        }
        n += 1;
    }
    n >= 3
}

/// A list line: its marker ("•", or "1."), nesting level from the leading spaces, and the
/// text after the marker.
fn list_item(line: &str) -> Option<(String, usize, String)> {
    let trimmed = line.trim_start();
    let leading = line.len() - trimmed.len();
    let indent = (leading / 2).min(4);
    for marker in ["-", "*", "+", "•"] {
        if let Some(rest) = trimmed
            .strip_prefix(marker)
            .and_then(|r| r.strip_prefix([' ', '\t']))
        {
            return Some(("•".to_owned(), indent, rest.trim_start().to_owned()));
        }
    }
    let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=4).contains(&digits) {
        let rest = &trimmed[digits..];
        if let Some(after) = rest
            .strip_prefix('.')
            .or_else(|| rest.strip_prefix(')'))
            .and_then(|r| r.strip_prefix([' ', '\t']))
        {
            let marker = format!("{}.", &trimmed[..digits]);
            return Some((marker, indent, after.trim_start().to_owned()));
        }
    }
    None
}

#[derive(Clone, Copy, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
}

#[derive(Default)]
struct Inline {
    text: String,
    spans: Vec<Span>,
    links: Vec<(std::ops::Range<usize>, String)>,
}

fn push_styled(out: &mut Inline, piece: &str, style: InlineStyle, k: &Kit) {
    if piece.is_empty() {
        return;
    }
    let start = out.text.len();
    out.text.push_str(piece);
    let end = out.text.len();
    if style.bold || style.italic {
        let mut span = Span::new(start, end);
        if style.bold {
            span = span.bold();
        }
        if style.italic {
            span = span.italic();
        }
        out.spans.push(span);
    }
    let _ = k;
}

fn push_code(out: &mut Inline, piece: &str, style: InlineStyle, k: &Kit) {
    if piece.is_empty() {
        return;
    }
    let start = out.text.len();
    out.text.push_str(piece);
    let end = out.text.len();
    let mut span = Span::new(start, end)
        .mono()
        .bg(k.c.layer_02, 2.0)
        .color(k.c.text_base);
    if style.bold {
        span = span.bold();
    }
    if style.italic {
        span = span.italic();
    }
    out.spans.push(span);
}

/// Parses inline Markdown: `**bold**`, `*italic*` / `_italic_`, `` `code` ``, links
/// `[label](url)` and `<https://…>`, and backslash escapes. Markers are removed from the
/// selectable text; styles and links keep their byte ranges.
fn inline_markdown(source: &str, k: &Kit) -> Inline {
    let mut out = Inline::default();
    parse_inline(source, InlineStyle::default(), k, &mut out, 0);
    out
}

fn parse_inline(source: &str, style: InlineStyle, k: &Kit, out: &mut Inline, depth: usize) {
    let mut i = 0;
    while i < source.len() {
        let rest = &source[i..];
        let c = rest.chars().next().expect("char boundary");
        if c == '\\' {
            let after = &rest[1..];
            if let Some(next) = after.chars().next() {
                push_styled(out, &next.to_string(), style, k);
                i += 1 + next.len_utf8();
                continue;
            }
        }
        if c == '`' {
            let run = rest.chars().take_while(|x| *x == '`').count();
            let fence = &rest[..run];
            let after = &rest[run..];
            if let Some(close) = after.find(fence) {
                let mut content = &after[..close];
                if content.len() >= 2
                    && content.starts_with(' ')
                    && content.ends_with(' ')
                    && !content.trim().is_empty()
                {
                    content = &content[1..content.len() - 1];
                }
                push_code(out, content, style, k);
                i += run + close + run;
                continue;
            }
        }
        if matches!(c, '*' | '_') && depth < 8 {
            let run = rest.bytes().take_while(|b| *b == c as u8).take(3).count();
            let delim = &rest[..run];
            let left_ok = c != '_'
                || i == 0
                || !source[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|p| p.is_alphanumeric());
            if left_ok {
                let after = &rest[run..];
                if let Some(close) = find_closing(after, delim) {
                    let inner = &after[..close];
                    if !inner.is_empty() {
                        let mut next = style;
                        if run >= 2 {
                            next.bold = true;
                        }
                        if run != 2 {
                            next.italic = true;
                        }
                        parse_inline(inner, next, k, out, depth + 1);
                        i += run + close + run;
                        continue;
                    }
                }
            }
        }
        if c == '['
            && let Some(close) = rest[1..].find("](")
        {
            let close_at = 1 + close;
            if let Some(end) = rest[close_at + 2..].find(')') {
                let label = &rest[1..close_at];
                let url = rest[close_at + 2..close_at + 2 + end].trim();
                let start = out.text.len();
                if depth < 8 {
                    parse_inline(label, style, k, out, depth + 1);
                } else {
                    push_styled(out, label, style, k);
                }
                let stop = out.text.len();
                if stop > start && !url.is_empty() {
                    out.links.push((start..stop, url.to_owned()));
                }
                i += close_at + 2 + end + 1;
                continue;
            }
        }
        if c == '<'
            && let Some(close) = rest[1..].find('>')
        {
            let inner = &rest[1..1 + close];
            if ["http://", "https://", "steam://"]
                .iter()
                .any(|scheme| inner.starts_with(scheme))
            {
                let start = out.text.len();
                push_styled(out, inner, style, k);
                let stop = out.text.len();
                out.links.push((start..stop, inner.to_owned()));
                i += 1 + close + 1;
                continue;
            }
        }
        if c == '~'
            && rest.starts_with("~~")
            && depth < 8
            && let Some(close) = find_closing(&rest[2..], "~~")
        {
            let inner = &rest[2..2 + close];
            if !inner.is_empty() {
                parse_inline(inner, style, k, out, depth + 1);
                i += 2 + close + 2;
                continue;
            }
        }
        push_styled(out, &c.to_string(), style, k);
        i += c.len_utf8();
    }
}

fn find_closing(after: &str, delim: &str) -> Option<usize> {
    let mark = delim.chars().next()?;
    let mut at = 0;
    while let Some(found) = after[at..].find(delim) {
        let pos = at + found;
        let before = after[..pos].chars().next_back();
        let escaped = before == Some('\\');
        // A single `*` is not the middle of a `**` pair.
        let part_of_run = delim.len() == 1
            && (before == Some(mark) || after[pos + delim.len()..].starts_with(mark));
        if !escaped && !part_of_run {
            return Some(pos);
        }
        at = pos + delim.len();
    }
    None
}

fn styled_text(content: Inline, style: TextStyle, color: rune::Color, k: &Kit) -> El {
    super::links::linked(content.text, content.spans, content.links, k)
        .font(style)
        .color(color)
        .wrap()
}

/// An answer as Markdown: headings, paragraphs, lists and quotes styled as written, inline
/// marks kept, and each code block whole with its own copy button. Everything inside shares a
/// selection group, so one drag selects across paragraphs and lines. `key` names the answer,
/// so its keys stay unique.
fn markdown(key: &str, source: &str, k: &Kit) -> El {
    let mut out = col()
        .key(format!("{key}-md"))
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .selection_group(true);
    let mut made_code = 0usize;
    for (n, block) in blocks(source).into_iter().enumerate() {
        let el = match block {
            Block::Heading { level, text } => {
                let (style, color) = match level {
                    1 => (atlas::heading_style(), k.c.text_strong),
                    2 => (
                        TextStyle::new(k.text_size(18.0), 650.0).lh(k.text_size(24.0)),
                        k.c.text_strong,
                    ),
                    _ => (k.ty.body_medium, k.c.text_strong),
                };
                styled_text(inline_markdown(&text, k), style, color, k)
                    .key(format!("{key}-h-{n}"))
                    .role("heading")
            }
            Block::Para(text) => {
                styled_text(inline_markdown(&text, k), k.ty.body, k.c.text_base, k)
                    .key(format!("{key}-p-{n}"))
            }
            Block::ListItem {
                marker,
                indent,
                text,
            } => {
                let mut content = Inline::default();
                push_styled(
                    &mut content,
                    &format!("{marker} "),
                    InlineStyle::default(),
                    k,
                );
                parse_inline(&text, InlineStyle::default(), k, &mut content, 0);
                col()
                    .key(format!("{key}-li-{n}"))
                    .w_full()
                    .min_w(0.0)
                    .pl(indent as f32 * 14.0)
                    .child(styled_text(content, k.ty.body, k.c.text_base, k))
            }
            Block::Quote(text) => col()
                .key(format!("{key}-quote-{n}"))
                .w_full()
                .min_w(0.0)
                .pl(10.0)
                .border_sides([0.0, 0.0, 0.0, 2.0], atlas::t().line)
                .child(styled_text(
                    inline_markdown(&text, k),
                    k.ty.body,
                    k.c.text_muted,
                    k,
                )),
            Block::Rule => col()
                .key(format!("{key}-rule-{n}"))
                .w_full()
                .py(2.0)
                .child(atlas::divider()),
            Block::Code { lang, text } => {
                let el = code_block(&format!("{key}-code-{made_code}"), &lang, &text, k);
                made_code += 1;
                el
            }
        };
        out = out.child(el);
    }
    out
}

/// A code block: its lines as written (indentation kept, selectable and scrolling sideways
/// rather than wrapping), with its language when given and a button that copies all of it.
fn code_block(key: &str, lang: &str, code: &str, k: &Kit) -> El {
    let copied = code.to_owned();
    let lines = code.lines().fold(col().gap(0.0), |c, line| {
        c.child(
            text(if line.is_empty() {
                " ".to_owned()
            } else {
                line.to_owned()
            })
            .font(k.ty.mono)
            .color(k.c.text_base)
            .selectable(true),
        )
    });
    let label = match lang.trim() {
        "" => tr("Code").to_owned(),
        name => name.to_owned(),
    };
    col()
        .key(key.to_owned())
        .role("group")
        .label(tr("Code"))
        .w_full()
        .radius(8.0)
        .fill(atlas::t().raised)
        .border(1.0, atlas::t().line)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .px(12.0)
                .pt(6.0)
                .center_y()
                .child(atlas::label(label))
                .child(el().grow(1.0))
                .child(
                    IconButton::new(&lucide::COPY)
                        .variant(IconButtonVariant::Ghost)
                        .control_size(ControlSize::Large)
                        .label(tr("Copy the code"))
                        .on_press(move |s: &mut App| s.clipboard = Some(copied.clone()))
                        .build(k)
                        .key(format!("{key}-copy"))
                        .help(tr("Copy this code block")),
                ),
        )
        .child(col().w_full().px(12.0).pb(10.0).scroll_x().child(lines))
}

#[test]
fn answer_blocks_parse_markdown_blocks_and_keep_code_verbatim() {
    assert_eq!(
        blocks("## Fix\n- **Check** `Defs`\n\n> note\n---\n```xml\n  <x>**</x>\n```"),
        vec![
            Block::Heading {
                level: 2,
                text: "Fix".into()
            },
            Block::ListItem {
                marker: "•".into(),
                indent: 0,
                text: "**Check** `Defs`".into()
            },
            Block::Quote("note".into()),
            Block::Rule,
            Block::Code {
                lang: "xml".into(),
                text: "  <x>**</x>".into()
            },
        ]
    );
}

#[test]
fn inline_markdown_strips_markers_and_keeps_styles_and_links() {
    let k = crate::theme::atlas_kit();
    let parsed = inline_markdown(
        "Use **bold**, *italic*, _also_, `code` and [docs](https://a.example) or <https://b.example>.",
        &k,
    );
    assert_eq!(
        parsed.text,
        "Use bold, italic, also, code and docs or https://b.example."
    );
    let links: Vec<(&str, &str)> = parsed
        .links
        .iter()
        .map(|(r, url)| (&parsed.text[r.clone()], url.as_str()))
        .collect();
    assert_eq!(
        links,
        [
            ("docs", "https://a.example"),
            ("https://b.example", "https://b.example")
        ]
    );
    assert!(parsed.spans.iter().any(|span| span.weight == Some(600.0)));
    assert!(parsed.spans.iter().any(|span| span.italic));
    assert!(parsed.spans.iter().any(|span| span.mono));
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
            .radius(12.0)
            .fill(atlas::t().raised)
            .child(heading_line(
                who(tr("You"), false, k),
                message_actions(s, i, e, k),
            ))
            .child(
                text(said.clone())
                    .font(k.ty.body)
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
            .child(heading_line(
                who(tr("Assistant"), true, k),
                message_actions(s, i, e, k),
            ))
            .child(markdown(&format!("assistant-said-{i}"), shown, k)),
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

/// A proposal as a review card: what it is called, what it would change, where it goes, and
/// the decision. A/D/V act on it while it has focus. A title the model gave is quoted and
/// attributed to it; the heading is RimHub's own.
fn proposal(p: &Proposal, k: &Kit) -> El {
    let id = p.id;
    let pending = p.status == Status::Pending;
    let t = atlas::t();
    let mut card = col()
        .key(format!("assistant-proposal-{id}"))
        .role("group")
        .label(tr!("Proposal: {}", tr(&p.title)))
        .focusable(true)
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .radius(12.0)
        .fill(t.raised)
        .border(
            1.0,
            if pending {
                t.accent.alpha(0.55)
            } else {
                t.line
            },
        )
        .focus_ring(2.0, 2.0, t.focus)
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
                        .min_w(0.0)
                        .truncate(),
                )
                .children(match p.status {
                    Status::Pending => None,
                    Status::Approved => Some(atlas::pill(
                        "assistant-status",
                        atlas::Tone::Ready,
                        tr("Approved"),
                    )),
                    Status::Dismissed => Some(atlas::pill(
                        "assistant-status",
                        atlas::Tone::Neutral,
                        tr("Dismissed"),
                    )),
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
                .font(k.ty.body)
                .color(k.c.text_base)
                .wrap(),
        );
    }
    let button = |key: &str, label: String, variant, action: Action, help: &str| {
        Button::new(label)
            .variant(variant)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, action.clone()))
            .build(k)
            .key(format!("assistant-{key}-{id}"))
            .help(help.to_owned())
    };
    // The composer's Ask is the view's one amber button, so the decisions here are quiet.
    let mut actions = row().w_full().gap(8.0).flex_wrap().center_y();
    if pending && p.patch.is_some() {
        actions = actions
            .child(button(
                "approve",
                tr("Approve and turn on (A)").into(),
                ButtonVariant::Neutral,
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
                tr("Discard proposal"),
            ));
    } else if pending {
        actions = actions
            .child(button(
                "approve",
                tr("Approve (A)").into(),
                ButtonVariant::Neutral,
                Action::AssistantApprove { id },
                tr("Do these changes in your load order. Undo takes them back; nothing reaches the game until you Save."),
            ))
            .child(button(
                "dismiss",
                tr("Dismiss (D)").into(),
                ButtonVariant::GhostMuted,
                Action::AssistantDismiss { id },
                tr("Discard proposal"),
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
            .radius(8.0)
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
