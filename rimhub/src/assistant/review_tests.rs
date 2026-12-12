//! Passive error review, driven through `Action` with a fake backend on this machine and a
//! made-up log: it needs consent and a window, never runs when off, reviews once per game
//! session, sends only error groups it hasn't sent, keeps to its daily cap, waits out the debounce
//! during play, and the floating chat and Settings section are there to be used.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rune::{Env, Key, KeyEvent, Runtime};

use super::chat::review::{self, Mode};
use super::chat::{self, Entry};
use super::openai::Backend;
use super::openai_tests::{Fake, Say, finish, text};
use super::proposals_tests::app;
use crate::app::{Action, App};
use crate::session::Session;
use crate::ui;

fn line(error: &str) -> String {
    format!("2026-12-07 00:00:00.000 ERROR {error}\n")
}

fn write_log(path: &Path, errors: &[&str]) {
    let body: String = errors.iter().map(|e| line(e)).collect();
    std::fs::write(path, format!("2026-12-07 00:00:00.000 INFO  hello\n{body}")).unwrap();
}

fn append(path: &Path, error: &str) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(line(error).as_bytes()).unwrap();
}

/// An app with the fake backend allowed and chosen, a made-up log, and review in `mode`.
fn setup(tag: &str, fake: &Fake, mode: Mode) -> (App, PathBuf) {
    let (mut a, config) = app(tag);
    let dir = config.parent().unwrap().to_path_buf();
    a.chat.net = true;
    let cfg = &mut a.settings.prefs.assistant;
    cfg.backend = Some(Backend::Custom);
    cfg.custom_url = fake.base.clone();
    cfg.allow(Backend::Custom);
    cfg.models.insert("custom".into(), "made-up/model".into());
    let log = dir.join("Player.log");
    write_log(&log, &[]);
    a.chat.review.log = Some(log.clone());
    if mode != Mode::Off {
        a.apply(&Action::AssistantReviewMode { mode }).unwrap();
    }
    (a, log)
}

/// A game RimHub started, and its exit.
fn session_ends(a: &mut App, at: u64) {
    a.sessions.observe(
        true,
        Some(Session {
            time: at,
            ..Session::default()
        }),
        false,
    );
    a.sessions.observe(false, None, false);
}

/// Polls until the log has been read and any turn has finished.
fn settle(a: &mut App) {
    for _ in 0..300 {
        review::tick(a);
        chat::poll(a);
        if !a.chat.is_running() && !a.chat.review.is_busy() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the review didn't finish");
}

fn answer() -> Say {
    Say::Sse(vec![text("Two errors, one mod."), finish()])
}

/// The question the `n`th request ended with: the review's own text, not the chat before it.
fn asked(fake: &Fake, n: usize) -> String {
    let body = fake.body(n);
    let last = body["messages"]
        .as_array()
        .and_then(|m| m.iter().rfind(|m| m["role"] == "user"))
        .map(|m| m["content"].to_string());
    last.unwrap_or_default()
}

fn reviews(a: &App) -> usize {
    a.chat
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::Review(_)))
        .count()
}

#[test]
fn it_needs_consent_and_never_runs_when_off_or_headless() {
    let fake = Fake::start(vec![answer()]);
    let (mut a, log) = setup("review-consent", &fake, Mode::Off);
    write_log(&log, &["Patch failed in Made-up 1"]);

    // Not allowed: neither the mode nor "Review now" is accepted.
    a.settings.prefs.assistant.revoke(Backend::Custom);
    assert!(
        a.apply(&Action::AssistantReviewMode {
            mode: Mode::AfterSession
        })
        .is_err()
    );
    assert!(a.apply(&Action::AssistantReviewNow).is_err());
    assert_eq!(a.settings.prefs.assistant.review, Mode::Off);
    a.settings.prefs.assistant.allow(Backend::Custom);

    // Off: a finished game does nothing.
    session_ends(&mut a, 1);
    settle(&mut a);
    assert_eq!(fake.count(), 0);
    assert!(!a.chat.review.is_busy());

    // A window is needed: a headless run (no network) never reviews, even when set to.
    a.settings.prefs.assistant.review = Mode::AfterSession;
    a.chat.net = false;
    session_ends(&mut a, 2);
    settle(&mut a);
    assert!(a.apply(&Action::AssistantReviewNow).is_err());
    assert_eq!(fake.count(), 0);
    assert_eq!(reviews(&a), 0);

    // Stopping the consent turns the mode off.
    a.chat.net = true;
    a.apply(&Action::AssistantConsent {
        backend: Backend::Custom,
        allow: false,
    })
    .unwrap();
    assert_eq!(a.settings.prefs.assistant.review, Mode::Off);
}

#[test]
fn after_a_session_it_reviews_once_and_sends_only_new_errors() {
    let fake = Fake::start(vec![answer(), answer()]);
    let (mut a, log) = setup("review-session", &fake, Mode::AfterSession);
    write_log(&log, &["Alpha patch failed"]);

    session_ends(&mut a, 1);
    settle(&mut a);
    assert_eq!(fake.count(), 1);
    assert!(asked(&fake, 0).contains("Alpha patch failed"));
    assert!(asked(&fake, 0).contains("automatic review"));
    assert_eq!(reviews(&a), 1);
    assert!(
        a.chat
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Said { shown, .. } if shown.contains("Two errors")))
    );
    assert_eq!(a.chat.review.unseen, 1, "the badge");
    assert!(a.notice.contains("reviewed"), "{}", a.notice);
    assert_eq!(a.settings.prefs.assistant.reviewed.len(), 1);

    // The same session doesn't trigger again.
    settle(&mut a);
    assert_eq!(fake.count(), 1);

    // The next session has the same error and nothing else: no request.
    session_ends(&mut a, 2);
    settle(&mut a);
    assert_eq!(fake.count(), 1, "nothing new, nothing sent");
    assert!(a.chat.review.last.contains("No new errors"));

    // A new error is the only one sent.
    append(&log, "Beta texture missing");
    session_ends(&mut a, 3);
    settle(&mut a);
    assert_eq!(fake.count(), 2);
    let second = asked(&fake, 1);
    assert!(second.contains("Beta texture missing"), "{second}");
    assert!(!second.contains("Alpha patch failed"), "{second}");
}

#[test]
fn what_counts_as_the_same_error_ignores_numbers() {
    assert_eq!(
        review::fingerprint("Could not load Things/Pawn_12 after 3 tries"),
        review::fingerprint("Could not load Things/Pawn_907 after 41 tries")
    );
    assert_ne!(
        review::fingerprint("Could not load Things/Pawn"),
        review::fingerprint("Could not load Things/Plant")
    );
}

#[test]
fn the_fingerprints_kept_are_bounded() {
    let fake = Fake::start(vec![answer()]);
    let (mut a, log) = setup("review-bounded", &fake, Mode::AfterSession);
    a.settings.prefs.assistant.reviewed =
        (0..review::MAX_KEPT).map(|n| format!("{n:016x}")).collect();
    write_log(&log, &["Gamma broke"]);
    session_ends(&mut a, 1);
    settle(&mut a);
    let kept = &a.settings.prefs.assistant.reviewed;
    assert_eq!(kept.len(), review::MAX_KEPT);
    assert_eq!(kept.last().unwrap(), &review::fingerprint("Gamma broke"));
}

#[test]
fn it_keeps_to_the_daily_cap() {
    static NOW: AtomicU64 = AtomicU64::new(10_000);
    fn clock() -> u64 {
        NOW.load(Ordering::Relaxed)
    }
    let fake = Fake::start(vec![answer(), answer()]);
    let (mut a, log) = setup("review-cap", &fake, Mode::AfterSession);
    a.chat.review.clock = clock;
    assert!(
        a.apply(&Action::AssistantReviewsPerDay { count: 0 })
            .is_err(),
        "1 to 20"
    );
    a.apply(&Action::AssistantReviewsPerDay { count: 1 })
        .unwrap();

    write_log(&log, &["First problem"]);
    session_ends(&mut a, 1);
    settle(&mut a);
    assert_eq!(fake.count(), 1);
    assert_eq!(review::made_today(&a), 1);

    append(&log, "Second problem");
    session_ends(&mut a, 2);
    settle(&mut a);
    assert_eq!(fake.count(), 1, "the day's one review is used");
    assert!(a.chat.review.last.contains("automatic reviews are used"));

    // Tomorrow it may run again, and still sends the error it held back.
    NOW.fetch_add(86_400, Ordering::Relaxed);
    session_ends(&mut a, 3);
    settle(&mut a);
    assert_eq!(fake.count(), 2);
    assert!(asked(&fake, 1).contains("Second problem"));
}

#[test]
fn during_play_a_change_waits_out_the_debounce_and_is_reviewed_once() {
    static NOW: AtomicU64 = AtomicU64::new(1_000);
    fn clock() -> u64 {
        NOW.load(Ordering::Relaxed)
    }
    let fake = Fake::start(vec![answer(), answer()]);
    let (mut a, log) = setup("review-play", &fake, Mode::DuringPlay);
    a.chat.review.clock = clock;
    let see = |a: &mut App| review::on_stamp(a, review::stat(&log));

    write_log(&log, &["Old problem"]);
    see(&mut a);
    review::tick(&mut a);
    assert!(
        !a.chat.review.is_busy(),
        "the first sight is only a baseline"
    );

    // Errors arrive at t=1010 and keep arriving; nothing happens for a minute.
    NOW.store(1_010, Ordering::Relaxed);
    append(&log, "New problem one");
    see(&mut a);
    NOW.store(1_040, Ordering::Relaxed);
    append(&log, "New problem two");
    see(&mut a);
    review::tick(&mut a);
    assert!(!a.chat.review.is_busy(), "debounced");
    NOW.store(1_069, Ordering::Relaxed);
    review::tick(&mut a);
    assert!(!a.chat.review.is_busy(), "59 seconds in");
    assert_eq!(fake.count(), 0);

    NOW.store(1_070, Ordering::Relaxed);
    settle(&mut a);
    assert_eq!(fake.count(), 1, "one review for the burst");
    let first = asked(&fake, 0);
    // The old problem was there at the baseline but never reviewed: it is a new group too.
    assert!(first.contains("New problem one") && first.contains("New problem two"));

    // Quiet log, no change: nothing more, however long it waits.
    NOW.store(2_000, Ordering::Relaxed);
    see(&mut a);
    settle(&mut a);
    assert_eq!(fake.count(), 1);

    // Another change, another minute: one more review, with only what is new.
    append(&log, "Later problem");
    see(&mut a);
    NOW.store(2_061, Ordering::Relaxed);
    settle(&mut a);
    assert_eq!(fake.count(), 2);
    let second = asked(&fake, 1);
    assert!(second.contains("Later problem"));
    assert!(!second.contains("New problem one"));
}

#[test]
fn review_now_runs_whatever_the_mode_and_a_question_in_progress_defers_it() {
    let fake = Fake::start(vec![answer()]);
    let (mut a, log) = setup("review-now", &fake, Mode::Off);
    write_log(&log, &["Manual problem"]);
    a.apply(&Action::AssistantReviewNow).unwrap();
    settle(&mut a);
    assert_eq!(fake.count(), 1);
    assert_eq!(reviews(&a), 1);
    // Nothing new now: the notice says so, and nothing is sent.
    a.apply(&Action::AssistantReviewNow).unwrap();
    settle(&mut a);
    assert_eq!(fake.count(), 1);
    assert!(a.notice.contains("No new errors"), "{}", a.notice);
}

// ---- the bubble, the floating chat and the Settings section ----

fn window(a: App) -> Runtime<App> {
    window_of(a, (900.0, 560.0))
}

fn window_of(a: App, size: (f32, f32)) -> Runtime<App> {
    let mut rt = Runtime::new(a, ui::view, size, Env::new(true, 1.0));
    rt.on_key = Some(ui::on_key);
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

fn chat_ready(tag: &str) -> App {
    let fake = Fake::start(vec![]);
    let (a, _) = setup(tag, &fake, Mode::Off);
    a
}

#[test]
fn the_bubble_opens_the_floating_chat_and_esc_or_minimise_puts_it_back() {
    let mut rt = window(chat_ready("float-open"));
    assert!(rt.find("assistant-bubble").is_some());
    assert!(rt.find("assistant-float").is_none());
    rt.click("assistant-bubble");
    step(&mut rt, 3);
    assert!(rt.state.chat.float_open);
    assert!(rt.find("assistant-float").is_some());
    assert!(
        rt.find("assistant-bubble").is_none(),
        "the chat takes its place"
    );

    rt.click("assistant-float-min");
    step(&mut rt, 3);
    assert!(!rt.state.chat.float_open);
    assert!(rt.find("assistant-bubble").is_some());

    // Esc, with the focus inside, minimises.
    rt.click("assistant-bubble");
    step(&mut rt, 3);
    rt.click("assistant-input");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Default::default(),
    });
    step(&mut rt, 3);
    // The first Esc leaves the question box (the box's own), the next puts the chat away.
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Default::default(),
    });
    step(&mut rt, 3);
    assert!(!rt.state.chat.float_open);

    // The screen changes under it and the conversation is still there.
    rt.update(|s, _| {
        s.apply(&Action::AssistantFloat { open: true }).unwrap();
        s.chat.entries.push(Entry::Note("kept".into()));
        s.apply(&Action::Screen {
            screen: crate::layout::Screen::Logs,
        })
        .unwrap();
    });
    step(&mut rt, 3);
    assert!(rt.find("assistant-float").is_some());
    assert!(
        rt.state
            .chat
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Note(n) if n == "kept"))
    );
}

#[test]
fn ctrl_j_toggles_it_and_the_docked_panel_shares_the_conversation() {
    let mut rt = window(chat_ready("float-key"));
    let ctrl = rune::Mods {
        ctrl: true,
        ..Default::default()
    };
    rt.key(KeyEvent {
        key: Key::Command('j'),
        mods: ctrl,
    });
    step(&mut rt, 3);
    assert!(rt.state.chat.float_open);
    // With the docked panel open as well, only it draws: one chat on screen.
    rt.update(|s, _| {
        s.apply(&Action::Open {
            panel: crate::layout::Panel::Assistant,
        })
        .unwrap();
    });
    step(&mut rt, 3);
    assert!(rt.find("assistant-float").is_none());
    rt.key(KeyEvent {
        key: Key::Command('j'),
        mods: ctrl,
    });
    step(&mut rt, 3);
    assert!(!rt.state.chat.float_open);
}

#[test]
fn the_badge_shows_new_findings_and_opening_the_chat_clears_it() {
    let mut a = chat_ready("float-badge");
    a.chat.review.unseen = 2;
    let mut rt = window(a);
    assert!(rt.find("assistant-bubble-badge").is_some());
    rt.click("assistant-bubble");
    step(&mut rt, 3);
    assert_eq!(rt.state.chat.review.unseen, 0);
    rt.click("assistant-float-min");
    step(&mut rt, 3);
    assert!(rt.find("assistant-bubble-badge").is_none());
}

#[test]
fn the_bubble_gives_way_to_a_modal_and_can_be_turned_off() {
    let mut rt = window(chat_ready("float-modal"));
    rt.update(|s, _| {
        s.apply(&Action::PaletteOpen { query: None }).unwrap();
    });
    step(&mut rt, 3);
    assert!(
        rt.find("assistant-bubble").is_none(),
        "hidden under the palette"
    );
    rt.update(|s, _| {
        s.apply(&Action::PaletteClose).unwrap();
        s.apply(&Action::AssistantBubble { show: false }).unwrap();
    });
    step(&mut rt, 3);
    assert!(rt.find("assistant-bubble").is_none());
    // Off, it is still reachable by Ctrl+J and the palette.
    rt.update(|s, _| {
        s.apply(&Action::AssistantFloat { open: true }).unwrap();
    });
    step(&mut rt, 3);
    assert!(rt.find("assistant-float").is_some());
    assert!(
        crate::palette::matches(&rt.state, "assistant")
            .iter()
            .any(|e| e.label.contains("assistant"))
    );
}

#[test]
fn the_float_is_sized_and_the_size_is_kept() {
    let mut a = chat_ready("float-size");
    assert!(
        a.apply(&Action::AssistantFloatSize {
            width: f32::NAN,
            height: 10.0
        })
        .is_err()
    );
    a.apply(&Action::AssistantFloatSize {
        width: 9_000.0,
        height: 10.0,
    })
    .unwrap();
    let cfg = &a.settings.prefs.assistant;
    assert_eq!(
        (cfg.float_w, cfg.float_h),
        (chat::FLOAT_MAX.0, chat::FLOAT_MIN.1)
    );
    let kept = serde_json::to_string(cfg).unwrap();
    let back: chat::Config = serde_json::from_str(&kept).unwrap();
    assert_eq!(back.float_w, chat::FLOAT_MAX.0);
}

#[test]
fn settings_has_an_assistant_section_with_every_control() {
    let mut a = chat_ready("settings-section");
    a.apply(&Action::SettingsOpen).unwrap();
    a.apply(&Action::SettingsPage {
        page: crate::settings_screen::Page::Assistant,
    })
    .unwrap();
    let mut rt = window_of(a, (900.0, 1300.0));
    for key in [
        "settings-assistant-backend",
        "settings-assistant-forget-key",
        "settings-assistant-consent",
        "settings-assistant-revoke-custom",
        "settings-assistant-steps",
        "settings-assistant-steps-count",
        "settings-assistant-sent",
        "settings-assistant-bubble",
        "settings-assistant-review-mode",
        "settings-assistant-review-mode-during-play",
        "settings-assistant-reviews-per-day",
        "settings-assistant-review-now",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    // They run the same Actions as the panel's cards.
    rt.click("settings-assistant-sent");
    step(&mut rt, 3);
    assert!(rt.state.chat.preview.is_some());
    assert!(rt.find("settings-assistant-preview").is_some());
    rt.click("settings-assistant-reviews-more");
    step(&mut rt, 3);
    assert_eq!(
        rt.state.settings.prefs.assistant.reviews_per_day,
        review::DEFAULT_PER_DAY + 1
    );
    rt.click("settings-assistant-revoke-custom");
    step(&mut rt, 3);
    assert!(!rt.state.settings.prefs.assistant.allowed(Backend::Custom));
}

// ---- the review's edges ----

fn slow() -> Say {
    Say::Slow(vec![text("Working on it. "), text("Done."), finish()], 400)
}

/// Polls until `done` holds (or fails the test after a few seconds).
fn until(a: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..400 {
        review::tick(a);
        chat::poll(a);
        if done(a) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("never happened: {what}");
}

#[test]
fn the_daily_cap_counts_local_days_and_a_clock_set_back_does_not_reset_it() {
    static NOW: AtomicU64 = AtomicU64::new(5_000_000);
    fn clock() -> u64 {
        NOW.load(Ordering::Relaxed)
    }
    let fake = Fake::start(vec![answer(), answer()]);
    let (mut a, log) = setup("review-clock", &fake, Mode::AfterSession);
    a.chat.review.clock = clock;
    a.apply(&Action::AssistantReviewsPerDay { count: 1 })
        .unwrap();
    assert!(review::local_day(86_400 * 3) > review::local_day(86_400 * 2));
    write_log(&log, &["Clock problem one"]);
    session_ends(&mut a, 1);
    settle(&mut a);
    assert_eq!(fake.count(), 1);
    // The clock goes back two days: the day kept is later than "today", and still counts.
    NOW.store(5_000_000 - 2 * 86_400, Ordering::Relaxed);
    assert_eq!(review::made_today(&a), 1);
    append(&log, "Clock problem two");
    session_ends(&mut a, 2);
    settle(&mut a);
    assert_eq!(
        fake.count(),
        1,
        "no extra reviews by setting the clock back"
    );
    // Later than the stored day, it resets.
    NOW.store(5_000_000 + 2 * 86_400, Ordering::Relaxed);
    assert_eq!(review::made_today(&a), 0);
}

#[test]
fn a_review_that_fails_is_not_counted_or_remembered_and_is_tried_again() {
    let fake = Fake::start(vec![
        Say::Json(401, serde_json::json!({ "error": "no" })),
        answer(),
    ]);
    let (mut a, log) = setup("review-fail", &fake, Mode::Off);
    write_log(&log, &["Flaky problem"]);
    a.apply(&Action::AssistantReviewNow).unwrap();
    settle(&mut a);
    assert_eq!(fake.count(), 1);
    assert!(a.settings.prefs.assistant.reviewed.is_empty());
    assert_eq!(review::made_today(&a), 0);
    a.apply(&Action::AssistantReviewNow).unwrap();
    settle(&mut a);
    assert_eq!(fake.count(), 2);
    assert!(asked(&fake, 1).contains("Flaky problem"));
    assert_eq!(a.settings.prefs.assistant.reviewed.len(), 1);
    assert_eq!(review::made_today(&a), 1);
}

#[test]
fn a_session_that_ends_while_the_assistant_is_busy_is_reviewed_when_it_is_idle() {
    let fake = Fake::start(vec![slow(), answer()]);
    let (mut a, log) = setup("review-retry", &fake, Mode::AfterSession);
    write_log(&log, &["Busy problem"]);
    a.apply(&Action::AssistantAsk {
        text: "hello".into(),
    })
    .unwrap();
    session_ends(&mut a, 1);
    until(&mut a, "the review's request", |_| fake.count() == 2);
    settle(&mut a);
    assert!(asked(&fake, 1).contains("Busy problem"));
    assert_eq!(reviews(&a), 1);
}

#[test]
fn a_question_asked_during_a_review_goes_next_and_the_review_leaves_no_history() {
    let fake = Fake::start(vec![slow(), answer()]);
    let (mut a, log) = setup("review-queue", &fake, Mode::Off);
    write_log(&log, &["Queued problem"]);
    a.apply(&Action::AssistantReviewNow).unwrap();
    until(&mut a, "the review to start", |a| a.chat.is_running());
    a.apply(&Action::AssistantAsk {
        text: "and then?".into(),
    })
    .unwrap();
    assert!(
        a.chat
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Note(n) if n.contains("your question is next")))
    );
    assert!(a.chat.review.queued.is_some());
    until(&mut a, "the question to be sent", |_| fake.count() == 2);
    settle(&mut a);
    let second = fake.body(1)["messages"].to_string();
    assert!(second.contains("and then?"));
    assert!(
        !second.contains("automatic review") && !second.contains("Queued problem"),
        "the review's prompt stays out of the history"
    );
    // Its summary entry is still in the transcript.
    assert_eq!(reviews(&a), 1);
    assert!(
        a.chat
            .entries
            .iter()
            .any(|e| matches!(e, Entry::You { text, .. } if text == "and then?"))
    );
}

#[test]
fn stopping_during_a_review_cancels_only_the_review() {
    let fake = Fake::start(vec![slow(), answer()]);
    let (mut a, log) = setup("review-stop", &fake, Mode::Off);
    write_log(&log, &["Stopped problem"]);
    a.apply(&Action::AssistantReviewNow).unwrap();
    until(&mut a, "the review request", |_| fake.count() == 1);
    a.apply(&Action::AssistantAsk {
        text: "my question".into(),
    })
    .unwrap();
    a.apply(&Action::AssistantStop).unwrap();
    assert!(
        a.chat.review.queued.is_some(),
        "the question is still waiting"
    );
    until(&mut a, "the question to be sent", |_| fake.count() == 2);
    settle(&mut a);
    assert!(
        a.settings.prefs.assistant.reviewed.is_empty(),
        "not counted"
    );
    let body = fake.body(1)["messages"].to_string();
    let tail: String = body
        .chars()
        .rev()
        .take(1500)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    assert!(!body.contains("Stopped problem"), "{tail}");
}

#[test]
fn the_badge_waits_until_the_chat_can_be_seen() {
    let mut a = chat_ready("badge-visible");
    a.chat.review.unseen = 1;
    // Docked, but another panel fills the screen: not seen.
    a.apply(&Action::Open {
        panel: crate::layout::Panel::Assistant,
    })
    .unwrap();
    a.apply(&Action::Maximize {
        panel: crate::layout::Panel::Active,
    })
    .unwrap();
    review::tick(&mut a);
    assert_eq!(a.chat.review.unseen, 1);
    a.apply(&Action::Restore).unwrap();
    review::tick(&mut a);
    assert_eq!(a.chat.review.unseen, 0);
}

#[test]
fn with_the_docked_panel_showing_the_bubble_and_ctrl_j_use_it_not_a_second_copy() {
    let mut a = chat_ready("float-docked");
    a.apply(&Action::Open {
        panel: crate::layout::Panel::Assistant,
    })
    .unwrap();
    let mut rt = window(a);
    rt.click("assistant-bubble");
    step(&mut rt, 3);
    assert!(!rt.state.chat.float_open, "no second chat");
    assert!(rt.find("assistant-float").is_none());
    let inputs = rt
        .elements()
        .iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some("assistant-input"))
        .count();
    assert_eq!(inputs, 1, "one question box on screen");
    rt.key(KeyEvent {
        key: Key::Command('j'),
        mods: rune::Mods {
            ctrl: true,
            ..Default::default()
        },
    });
    step(&mut rt, 3);
    assert!(!rt.state.chat.float_open);
}

#[test]
fn ctrl_j_does_nothing_under_a_modal() {
    let mut rt = window(chat_ready("float-key-modal"));
    rt.update(|s, _| {
        s.apply(&Action::PaletteOpen { query: None }).unwrap();
    });
    rt.key(KeyEvent {
        key: Key::Command('j'),
        mods: rune::Mods {
            ctrl: true,
            ..Default::default()
        },
    });
    step(&mut rt, 3);
    assert!(!rt.state.chat.float_open);
}

#[test]
fn the_bubble_is_dragged_to_a_corner_and_a_click_still_opens_the_chat() {
    let mut rt = window(chat_ready("bubble-drag"));
    let at = |rt: &Runtime<App>| rect_of(rt, "assistant-bubble");
    let r = at(&rt);
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    // Dragged to the top left of the window.
    rt.pointer_down(x, y);
    rt.frame(2.0 / 60.0);
    rt.pointer_move(x - 400.0, y - 250.0);
    rt.frame(3.0 / 60.0);
    rt.pointer_move(60.0, 80.0);
    rt.frame(4.0 / 60.0);
    rt.pointer_up(60.0, 80.0);
    step(&mut rt, 3);
    assert_eq!(
        rt.state.settings.prefs.assistant.bubble_corner,
        chat::Corner::TopLeft
    );
    assert!(!rt.state.chat.float_open, "a drag is not a click");
    let moved = at(&rt);
    assert!(
        moved[0] < 100.0 && moved[1] >= 40.0,
        "{moved:?} clears the top bar"
    );
    // The chat opens toward the centre from there.
    rt.click("assistant-bubble");
    step(&mut rt, 3);
    assert!(rt.state.chat.float_open);
    let float = rect_of(&rt, "assistant-float");
    assert!(
        float[1] >= moved[1] + moved[3],
        "{float:?} below the bubble"
    );
    assert!(float[0] < 100.0);
}

#[test]
fn the_tour_skips_the_assistant_step_when_the_bubble_is_off() {
    let mut a = chat_ready("tour-skip");
    let at = crate::tour::STEPS
        .iter()
        .position(|s| s.anchors.contains(&"assistant-bubble"))
        .unwrap();
    a.apply(&Action::TourStart).unwrap();
    a.apply(&Action::TourStep { to: at }).unwrap();
    assert_eq!(a.tour.step, Some(at));
    a.apply(&Action::AssistantBubble { show: false }).unwrap();
    a.apply(&Action::TourStep { to: at - 1 }).unwrap();
    a.apply(&Action::TourStep { to: at }).unwrap();
    assert_eq!(a.tour.step, Some(at + 1), "forward skips it");
    a.apply(&Action::TourStep { to: at }).unwrap();
    assert_eq!(a.tour.step, Some(at - 1), "back skips it too");
}

fn rect_of(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is laid out"))
        .rect
}
