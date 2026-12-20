//! Setting a backend up: a custom server's address comes before its consent, "What's sent" is
//! readable on the consent card, LM Studio is gone from new setups but old prefs still work,
//! and OpenRouter starts on its free router with paid models opt in. No request leaves the
//! test: `chat.net` stays off, and model lists are filled in by hand.

use rune::{Env, Runtime};
use serde_json::json;

use super::chat::Config;
use super::openai::{self, Backend, Model, OPENROUTER_FREE};
use super::proposals_tests::app;
use crate::app::{Action, App};
use crate::layout::Panel;
use crate::ui;

fn open(mut a: App) -> Runtime<App> {
    a.apply(&Action::Open {
        panel: Panel::Assistant,
    })
    .unwrap();
    a.apply(&Action::Maximize {
        panel: Panel::Assistant,
    })
    .unwrap();
    let mut rt = Runtime::new(a, ui::view, (1200.0, 800.0), Env::new(true, 1.0));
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

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is laid out"))
        .rect
}

fn model(id: &str, free: bool) -> Model {
    Model {
        id: id.into(),
        name: id.into(),
        context: None,
        free,
        price: (!free).then(|| "$1.00/M".into()),
    }
}

#[test]
fn a_custom_server_asks_for_its_address_before_consent_and_allow_then_works() {
    let (mut a, _dir) = app("setup-custom");
    a.settings.prefs.assistant.backend = Some(Backend::Custom);
    let mut rt = open(a);
    // Consent is given to an address, so with none there is nothing to allow yet.
    assert!(rt.find("assistant-address").is_some());
    assert!(rt.find("assistant-allow").is_none());
    rt.update(|s, _| {
        s.apply(&Action::AssistantUrl {
            url: "http://localhost:8888/v1".into(),
        })
        .unwrap();
    });
    step(&mut rt, 3);
    assert!(rt.find("assistant-consent").is_some());
    rt.click("assistant-allow");
    step(&mut rt, 3);
    assert!(rt.state.settings.prefs.assistant.allowed(Backend::Custom));
    assert!(rt.find("assistant-consent").is_none());
    assert!(rt.find("assistant-chat").is_some());
}

#[test]
fn whats_sent_on_the_consent_card_shows_its_text() {
    let (mut a, _dir) = app("setup-preview");
    a.settings.prefs.assistant.backend = Some(Backend::Ollama);
    let mut rt = open(a);
    rt.click("assistant-sent");
    step(&mut rt, 3);
    assert!(
        rt.state
            .chat
            .preview
            .as_deref()
            .is_some_and(|p| p.contains("== System ==")),
        "the preview was built"
    );
    let r = rect(&rt, "assistant-preview-text");
    assert!(r[3] > 40.0, "the preview's text has room: {r:?}");
}

#[test]
fn lm_studio_is_no_longer_offered_but_old_prefs_still_load_and_work() {
    assert!(!Backend::ALL.contains(&Backend::LmStudio));
    assert_eq!(Backend::from_id("lm-studio"), Some(Backend::LmStudio));
    let cfg: Config = serde_json::from_value(json!({
        "backend": "lm_studio",
        "consented": ["lm-studio@http://localhost:1234"],
    }))
    .unwrap();
    assert_eq!(cfg.backend, Some(Backend::LmStudio));
    assert!(cfg.allowed(Backend::LmStudio), "what was allowed still is");
    assert_eq!(cfg.base_of(Backend::LmStudio), openai::LM_STUDIO_URL);

    // New setups don't see it ...
    let (a, _dir) = app("setup-legacy-none");
    let rt = open(a);
    assert!(rt.find("assistant-setup").is_some());
    assert!(rt.find("assistant-card-lm-studio").is_none());
    assert!(rt.find("assistant-card-custom").is_some());

    // ... but someone who allowed it can still use it or take it back.
    let (mut a, _dir) = app("setup-legacy-allowed");
    a.settings.prefs.assistant.allow(Backend::LmStudio);
    let mut rt = open(a);
    assert!(rt.find("assistant-card-lm-studio").is_some());
    rt.click("assistant-revoke-lm-studio");
    step(&mut rt, 3);
    assert!(!rt.state.settings.prefs.assistant.allowed(Backend::LmStudio));
    assert!(rt.find("assistant-card-lm-studio").is_none());
}

#[test]
fn openrouter_lists_its_free_router_first_so_it_is_the_default() {
    let list = openai::with_free_router(vec![model("a/paid", false), model("b/x:free", true)]);
    assert_eq!(list[0].id, OPENROUTER_FREE);
    assert!(list[0].free);
    // Listed by the server already: moved, not doubled.
    let listed = vec![
        model("a/paid", false),
        Model {
            price: Some("$0.00/M".into()),
            ..model(OPENROUTER_FREE, false)
        },
    ];
    let list = openai::with_free_router(listed);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id, OPENROUTER_FREE);
    assert!(list[0].free && list[0].price.is_none());

    assert!(openai::is_free_model(OPENROUTER_FREE));
    assert!(openai::is_free_model("v/m:free"));
    assert!(!openai::is_free_model("v/m"));
    let parsed = openai::parse_models(&json!({ "data": [{ "id": OPENROUTER_FREE }] }));
    assert!(parsed[0].free);
}

#[test]
fn paid_models_are_listed_only_once_asked_for() {
    let list = openai::with_free_router(vec![model("a/paid", false), model("b/x:free", true)]);
    let ids = |paid, current: &str| {
        openai::shown_models(Backend::OpenRouter, &list, paid, current)
            .into_iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(false, OPENROUTER_FREE),
        vec![OPENROUTER_FREE, "b/x:free"]
    );
    assert_eq!(ids(true, OPENROUTER_FREE).len(), 3);
    // A paid model already chosen stays visible, so the list doesn't hide what is in use.
    assert_eq!(ids(false, "a/paid").len(), 3);
    // Other servers say nothing of price: all of theirs are listed.
    let local = vec![model("llama3", false)];
    assert_eq!(
        openai::shown_models(Backend::Custom, &local, false, "").len(),
        1
    );
}

#[test]
fn the_openrouter_key_card_says_how_to_get_a_key_step_by_step() {
    let (mut a, _dir) = app("setup-key-steps");
    let cfg = &mut a.settings.prefs.assistant;
    cfg.backend = Some(Backend::OpenRouter);
    cfg.allow(Backend::OpenRouter);
    let rt = open(a);
    assert!(rt.find("assistant-key-card").is_some());
    for i in 1..=4 {
        assert!(
            rt.find(&format!("assistant-key-step-{i}")).is_some(),
            "step {i}"
        );
    }
}

#[test]
fn the_picker_hides_paid_openrouter_models_until_shown() {
    let (mut a, _dir) = app("setup-picker");
    let cfg = &mut a.settings.prefs.assistant;
    cfg.backend = Some(Backend::OpenRouter);
    cfg.allow(Backend::OpenRouter);
    // A key "kept in the store" shows the chat; nothing is read or sent in a test.
    cfg.keys_kept.insert(Backend::OpenRouter);
    cfg.models
        .insert("openrouter".into(), OPENROUTER_FREE.into());
    a.chat.models = openai::with_free_router(vec![model("a/paid", false), model("b/x:free", true)]);
    a.chat.picking_model = true;
    let mut rt = open(a);
    let rows = |rt: &Runtime<App>| {
        (0..10)
            .filter(|i| rt.find(&format!("assistant-model-{i}")).is_some())
            .count()
    };
    assert_eq!(rows(&rt), 2, "free ones only");
    assert!(rt.find("assistant-paid-warning").is_none());
    rt.click("assistant-paid-toggle");
    step(&mut rt, 3);
    assert_eq!(rows(&rt), 3);
    assert!(rt.find("assistant-paid-warning").is_some());
    rt.click("assistant-paid-toggle");
    step(&mut rt, 3);
    assert_eq!(rows(&rt), 2, "hidden again");
}

#[test]
fn removing_attachments_and_session_history_does_not_send_anything() {
    use super::chat::Entry;
    let (mut a, _dir) = app("chat-history");
    a.chat.attached.push("Log error group 0".into());
    a.chat.from_logs = true;
    a.apply(&Action::AssistantDetach { index: 0 }).unwrap();
    assert!(!a.chat.from_logs && a.chat.attached.is_empty());
    a.chat.entries.push(Entry::Note("temporary".into()));
    a.chat.entries.push(Entry::You {
        text: "test".into(),
        attached: vec![],
    });
    a.apply(&Action::AssistantRemove { index: 0 }).unwrap();
    a.apply(&Action::AssistantNew).unwrap();
    assert!(a.chat.entries.is_empty());
    assert!(a.chat.history[0].contains("test"));
    assert!(!a.chat.history[0].contains("temporary"));
    a.apply(&Action::AssistantForgetHistory).unwrap();
    assert!(a.chat.history.is_empty());
}

#[test]
fn saved_chats_survive_a_restart_and_can_be_cleared() {
    use super::chat::Entry;
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("assistant")
        .join("chats")
        .join("chats.json");
    let (mut a, _other) = app("chat-store");
    a.chat.use_store(Some(path.clone()));
    a.chat.entries.push(Entry::You {
        text: "Why does my load order break?".into(),
        attached: vec![],
    });
    a.chat.entries.push(Entry::Said {
        raw: "Because `A` loads after **B**.".into(),
        shown: "Because `A` loads after **B**.".into(),
        done: usize::MAX,
    });
    a.chat.entries.push(Entry::Note("temporary".into()));
    // Saving the chat on screen writes the current conversation; on the next start it becomes
    // a saved chat.
    a.apply(&Action::AssistantRemove { index: 2 }).unwrap();
    let wait = |done: &dyn Fn() -> bool| {
        for _ in 0..200 {
            if done() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the store was not written");
    };
    wait(&|| {
        super::store::read_file(&path)
            .current
            .contains("Why does my load order break?")
    });
    let (mut b, _third) = app("chat-store-restart");
    b.chat.use_store(Some(path.clone()));
    assert_eq!(b.chat.history.len(), 1);
    assert!(b.chat.history[0].contains("**You**"));
    assert!(b.chat.history[0].contains("Why does my load order break?"));
    assert!(b.chat.history[0].contains("Because `A` loads after **B**."));

    // A new chat archives the conversation on screen and saves the archive too.
    b.chat.entries.push(Entry::You {
        text: "Second chat".into(),
        attached: vec![],
    });
    b.apply(&Action::AssistantNew).unwrap();
    wait(&|| {
        super::store::read_file(&path)
            .archived
            .iter()
            .any(|chat| chat.contains("Second chat"))
    });
    assert_eq!(b.chat.history.len(), 2);

    let (mut c, _fourth) = app("chat-store-clear");
    c.chat.use_store(Some(path.clone()));
    assert_eq!(c.chat.history.len(), 2);
    c.apply(&Action::AssistantForgetHistory).unwrap();
    assert!(c.chat.history.is_empty());
    wait(&|| {
        let kept = super::store::read_file(&path);
        kept.archived.is_empty() && kept.current.is_empty()
    });
}

#[test]
fn source_hints_are_distinct_and_do_not_imply_blame() {
    let group = crate::logs::Group {
        head: "Cross-reference".into(),
        trace: vec![
            "[Source: Alpha Prefabs]".into(),
            "[File: D:/private]".into(),
            "[Source: Alpha Prefabs]".into(),
            "[Source: Modern Bed]".into(),
        ],
        count: 4,
        line: 0,
        mods: vec![],
        ids: vec![],
    };
    assert_eq!(
        crate::logs::sources(&group),
        ["Alpha Prefabs", "Modern Bed"]
    );
    assert!(group.mods.is_empty());
}

#[test]
fn launch_is_a_local_draft_and_ordinary_chat_omits_the_log_and_order() {
    let mut a = App::demo();
    a.apply(&Action::LogsGenerate { lines: 4000 }).unwrap();
    a.apply(&Action::AssistantPreview { show: true }).unwrap();
    let ordinary = a.chat.preview.as_deref().unwrap();
    assert!(
        !ordinary.contains("Log errors (top groups)")
            && !ordinary.contains("Active load order (package IDs")
    );
    a.apply(&Action::AssistantLaunch).unwrap();
    assert!(!a.chat.is_running());
    a.apply(&Action::AssistantPreview { show: true }).unwrap();
    let summary = a.chat.preview.as_deref().unwrap();
    assert!(summary.contains("Untrusted log excerpts"));
    assert!(!summary.contains("Active load order (package IDs"));
    a.apply(&Action::AssistantDetach { index: 0 }).unwrap();
    assert!(a.chat.preview.is_none());
}
