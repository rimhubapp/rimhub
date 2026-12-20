//! A5's tests: the panel driven as a person drives it. Consent gates everything, what was
//! allowed can be taken back, Enter asks, and A, D and V act on the focused proposal card.

use rune::{Env, Key, KeyEvent, Runtime};

use super::chat::{self, Entry};
use super::openai::Backend;
use super::openai_tests::{Fake, Say, finish, text};
use super::proposals::Status;
use super::proposals_tests::app;
use crate::app::{Action, App};
use crate::layout::Panel;
use crate::model::Side;
use crate::ui;

const SIZE: (f32, f32) = (1200.0, 800.0);

fn open(mut a: App) -> Runtime<App> {
    a.apply(&Action::Open {
        panel: Panel::Assistant,
    })
    .unwrap();
    a.apply(&Action::Maximize {
        panel: Panel::Assistant,
    })
    .unwrap();
    let mut rt = Runtime::new(a, ui::view, SIZE, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt
}

fn step(rt: &mut Runtime<App>, n: u32) {
    for t in 0..n {
        rt.frame((2.0 + t as f64) / 60.0);
    }
}

fn press(rt: &mut Runtime<App>, key: Key, shift: bool) {
    let mods = rune::Mods {
        shift,
        ..Default::default()
    };
    rt.key(KeyEvent { key, mods });
    step(rt, 2);
}

#[test]
fn the_docked_assistant_closes_from_its_bar() {
    let (mut a, _dir) = app("panel-close");
    chat::made_up(&mut a, false);
    let mut rt = open(a);
    assert!(rt.find("assistant-hide").is_some());
    rt.click("assistant-hide");
    step(&mut rt, 3);
    assert!(!rt.state.layout.contains(&Panel::Assistant));
    assert!(
        rt.state.chat.entries.len() > 1,
        "closing the panel keeps the conversation"
    );
}

#[test]
fn history_lists_saved_chats_and_opens_one() {
    let (mut a, _dir) = app("panel-history");
    chat::made_up(&mut a, false);
    a.chat.history.push(
        "**You**\n\nEarlier question\n\n**Assistant**\n\nEarlier **answer** with `code`".into(),
    );
    let mut rt = open(a);
    assert!(rt.find("assistant-history").is_some());
    rt.click("assistant-history");
    step(&mut rt, 3);
    assert!(rt.find("assistant-drawer").is_some());
    assert!(rt.find("chat-history-0").is_some());
    rt.click("chat-history-0");
    step(&mut rt, 3);
    assert!(rt.find("chat-reading").is_some());
    assert!(rt.find("chat-back").is_some());
    let texts: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .collect();
    assert!(
        texts.iter().any(|t| t.contains("Earlier answer with code")),
        "{texts:?}"
    );
    rt.click("chat-back");
    step(&mut rt, 3);
    assert!(rt.find("assistant-input").is_some());
    rt.click("assistant-history");
    step(&mut rt, 3);
    assert!(rt.find("assistant-drawer").is_none());
}

#[test]
fn the_toolbar_assistant_button_closes_the_docked_panel() {
    let (mut a, _dir) = app("panel-close-toolbar");
    chat::made_up(&mut a, false);
    let mut rt = open(a);
    assert!(crate::assistant::chat::docked_visible(&rt.state));
    rt.click("bar-assistant");
    step(&mut rt, 3);
    assert!(!rt.state.layout.contains(&Panel::Assistant));
    assert!(!rt.state.chat.float_open, "no floating copy sneaks in");
    assert!(!rt.state.chat.entries.is_empty(), "the chat is kept");
}

#[test]
fn markdown_answers_render_and_one_selection_spans_blocks() {
    let (mut a, _dir) = app("panel-markdown");
    chat::made_up(&mut a, false);
    a.chat.entries.clear();
    let source = "## Title\n\nFirst **bold** line.\n\n- one\n- two\n\n```xml\n<A/>\n<B/>\n```";
    a.chat.entries.push(Entry::Said {
        raw: source.into(),
        shown: source.into(),
        done: source.len(),
    });
    let mut rt = open(a);
    let texts: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .collect();
    for want in [
        "Title",
        "First bold line.",
        "• one",
        "• two",
        "<A/>",
        "<B/>",
    ] {
        assert!(
            texts.iter().any(|t| t == want || t.contains(want)),
            "{want:?} is drawn: {texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|t| t.contains("**") || t.contains("##")),
        "markdown markers are not shown: {texts:?}"
    );
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|_, tx| tx.select_all_text("assistant-said-0-md"));
    step(&mut rt, 2);
    rt.key(KeyEvent {
        key: Key::Command('c'),
        mods: rune::Mods {
            cmd: true,
            ..Default::default()
        },
    });
    step(&mut rt, 2);
    let copied = clipboard.text().map(|t| t.to_string()).unwrap_or_default();
    for want in ["Title", "First bold line.", "one", "two", "<A/>", "<B/>"] {
        assert!(copied.contains(want), "{want:?} in {copied:?}");
    }
}

#[test]
fn a_backend_that_is_not_allowed_shows_its_consent_card_and_no_question_box() {
    let (mut a, _dir) = app("panel-consent");
    a.settings.prefs.assistant.backend = Some(Backend::Ollama);
    let mut rt = open(a);
    assert!(rt.find("assistant-consent").is_some());
    assert!(
        rt.find("assistant-input").is_none(),
        "no way to ask before Allow"
    );
    assert!(rt.find("assistant-allow").is_some());
    rt.click("assistant-allow");
    step(&mut rt, 3);
    assert!(rt.state.settings.prefs.assistant.allowed(Backend::Ollama));
    assert!(rt.find("assistant-consent").is_none());
    assert!(rt.find("assistant-input").is_some());
}

#[test]
fn what_was_allowed_is_taken_back_from_the_setup_cards() {
    let (mut a, _dir) = app("panel-revoke");
    a.settings.prefs.assistant.backend = Some(Backend::Ollama);
    a.settings.prefs.assistant.allow(Backend::Ollama);
    let mut rt = open(a);
    assert!(rt.find("assistant-chat").is_some());
    rt.click("assistant-switch");
    step(&mut rt, 3);
    assert!(rt.find("assistant-setup").is_some());
    assert!(rt.find("assistant-allowed-ollama").is_some());
    rt.click("assistant-revoke-ollama");
    step(&mut rt, 3);
    assert!(rt.state.settings.prefs.assistant.consented.is_empty());
    assert!(rt.find("assistant-allowed-ollama").is_none());
    // Using it again asks again.
    rt.click("assistant-use-ollama");
    step(&mut rt, 3);
    assert!(rt.find("assistant-consent").is_some());
}

#[test]
fn enter_asks_and_shift_enter_breaks_the_line() {
    let fake = Fake::start(vec![Say::Sse(vec![text("Because of a patch."), finish()])]);
    let (mut a, _dir) = app("panel-enter");
    a.chat.net = true;
    let cfg = &mut a.settings.prefs.assistant;
    cfg.backend = Some(Backend::Custom);
    cfg.custom_url = fake.base.clone();
    cfg.allow(Backend::Custom);
    cfg.models.insert("custom".into(), "made-up/model".into());
    let mut rt = open(a);
    rt.click("assistant-input");
    rt.key(KeyEvent {
        key: Key::Text("why".into()),
        mods: Default::default(),
    });
    step(&mut rt, 2);
    press(&mut rt, Key::Enter, true);
    assert!(
        rt.state.chat.entries.is_empty(),
        "Shift+Enter only breaks the line"
    );
    assert!(rt.state.chat.input.text.contains('\n'));
    press(&mut rt, Key::Enter, false);
    assert!(matches!(
        rt.state.chat.entries.first(),
        Some(Entry::You { .. })
    ));
    for _ in 0..200 {
        rt.update(|s, _| {
            chat::poll(s);
        });
        if !rt.state.chat.is_running() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    step(&mut rt, 3);
    assert!(
        rt.state
            .chat
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Said { shown, .. } if shown == "Because of a patch."))
    );
    assert_eq!(fake.count(), 1);
}

#[test]
fn a_d_and_v_act_on_the_focused_proposal_card() {
    for (key, status) in [
        ("a", Some(Status::Approved)),
        ("d", Some(Status::Dismissed)),
        ("v", None),
    ] {
        let (mut a, _dir) = app("panel-keys");
        chat::made_up(&mut a, false);
        let before = a.mods.list(Side::Active).to_vec();
        let mut rt = open(a);
        assert!(rt.find("assistant-proposal-1").is_some());
        rt.click("assistant-proposal-1");
        step(&mut rt, 2);
        press(&mut rt, Key::Text(key.into()), false);
        let p = rt.state.assistant.get(1).unwrap();
        match status {
            Some(s) => assert_eq!(p.status, s, "{key}"),
            None => {
                assert_eq!(p.status, Status::Pending);
                assert_eq!(
                    rt.state.screen,
                    crate::layout::Screen::Mods,
                    "V shows it on Mods"
                );
            }
        }
        if key == "a" {
            assert_ne!(
                rt.state.mods.list(Side::Active),
                before.as_slice(),
                "approving moved the mod"
            );
        } else {
            assert_eq!(
                rt.state.mods.list(Side::Active),
                before.as_slice(),
                "{key} changes no order"
            );
        }
    }
}

#[test]
fn the_step_cap_is_set_from_the_setup_cards_within_four_to_twenty() {
    let (a, _dir) = app("panel-steps");
    let mut rt = open(a);
    assert!(rt.find("assistant-steps").is_some());
    rt.click("assistant-steps-more");
    step(&mut rt, 2);
    assert_eq!(rt.state.settings.prefs.assistant.steps, 9);
    rt.state.settings.prefs.assistant.steps = 4;
    step(&mut rt, 2);
    rt.click("assistant-steps-fewer");
    step(&mut rt, 2);
    assert_eq!(
        rt.state.settings.prefs.assistant.steps, 4,
        "four is the least"
    );
}

#[test]
fn the_models_title_is_quoted_and_the_card_heading_is_ours() {
    let (mut a, _dir) = app("panel-title");
    chat::made_up(&mut a, false);
    let rt = open(a);
    let card = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("assistant-proposal-1"))
        .unwrap();
    assert_eq!(card.label.as_deref(), Some("Proposal: Load order"));
    let p = rt.state.assistant.get(1).unwrap();
    assert_eq!(p.said_title.as_deref(), Some("Fix the patch order"));
}

#[test]
fn ask_about_opens_the_panel_with_the_mod_attached_and_it_shows_in_what_is_sent() {
    let (mut a, _dir) = app("panel-about");
    assert!(!a.layout.contains(&Panel::Assistant));
    a.apply(&Action::AssistantAskAbout {
        about: chat::About::Mod,
        name: "test.mod1".into(),
    })
    .unwrap();
    assert!(a.layout.contains(&Panel::Assistant));
    assert!(a.chat.attached[0].contains("Made-up 1"));
    a.apply(&Action::AssistantPreview { show: true }).unwrap();
    let shown = a.chat.preview.clone().unwrap();
    assert!(shown.contains("Made-up 1"), "{shown}");
    assert!(
        a.apply(&Action::AssistantAskAbout {
            about: chat::About::LogGroup,
            name: "0".into()
        })
        .is_err(),
        "no log is loaded"
    );
}

#[test]
fn coding_cli_cards_show_only_for_what_was_found_and_codex_warns_before_allow() {
    use super::acp::Found;
    let (a, _dir) = app("panel-cli");
    let rt = open(a);
    assert!(rt.find("assistant-setup").is_some());
    for id in ["claude-code", "codex", "gemini"] {
        assert!(
            rt.find(&format!("assistant-card-{id}")).is_none(),
            "{id} is not on this PC"
        );
    }
    let at = |n: &str| Some(std::path::PathBuf::from(n));
    // npx alone offers nothing: the adapters also need the CLI's own login.
    let (mut b, _dir) = app("panel-cli-found");
    b.chat.found = Found {
        npx: at("npx"),
        codex: at("codex"),
        ..Found::default()
    };
    let mut rt = open(b);
    assert!(rt.find("assistant-card-codex").is_some());
    assert!(rt.find("assistant-card-claude-code").is_none());
    assert!(rt.find("assistant-card-gemini").is_none());

    rt.click("assistant-use-codex");
    step(&mut rt, 3);
    assert!(rt.find("assistant-consent").is_some());
    assert!(
        rt.find("assistant-consent-codex").is_some(),
        "Codex's reads outside its folder are said before Allow"
    );
    assert!(rt.find("assistant-input").is_none());
    rt.click("assistant-allow");
    step(&mut rt, 3);
    assert!(rt.state.settings.prefs.assistant.allowed(Backend::Codex));
    assert!(
        !rt.state
            .settings
            .prefs
            .assistant
            .allowed(Backend::ClaudeCode)
    );
    assert!(rt.find("assistant-input").is_some());
    assert!(
        rt.find("assistant-model").is_none(),
        "a coding CLI has no model picker"
    );
}
