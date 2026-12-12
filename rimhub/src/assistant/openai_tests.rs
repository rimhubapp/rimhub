//! A4's tests, against a fake server on 127.0.0.1 that serves canned answers. Nothing here
//! touches the network or the real credential store.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::chat::{Config, Entry, ToolState};
use super::openai::*;
use super::proposals_tests::app;
use super::redact::{Env, Redactor};
use crate::app::Action;

/// What the fake server will say to the next request.
pub(super) enum Say {
    /// 200 with these `data:` payloads, then `[DONE]`.
    Sse(Vec<Value>),
    /// 200 with these payloads, a pause before each after the first.
    Slow(Vec<Value>, u64),
    Json(u16, Value),
    Status(u16, &'static str, Value),
}

struct Seen {
    path: String,
    auth: Option<String>,
    body: Value,
}

pub(super) struct Fake {
    pub(super) base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Fake {
    pub(super) fn start(script: Vec<Say>) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for say in script {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                if let Some(request) = read_request(&mut stream) {
                    log.lock().unwrap().push(request);
                }
                let _ = answer(&mut stream, say);
            }
        });
        Fake { base, seen }
    }

    pub(super) fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    pub(super) fn body(&self, n: usize) -> Value {
        self.seen.lock().unwrap()[n].body.clone()
    }

    fn endpoint(&self, key: Option<&str>) -> Endpoint {
        Endpoint {
            backend: Backend::Custom,
            base: self.base.clone(),
            model: "made-up/model".into(),
            key: key.map(Secret::new),
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&chunk[..n]);
        if let Some(p) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&data[..head_end]).to_string();
    let len = head
        .lines()
        .find_map(|l| {
            l.to_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
        })
        .unwrap_or(0);
    while data.len() < head_end + len {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n]);
    }
    let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
    let auth = head
        .lines()
        .find_map(|l| {
            l.strip_prefix("authorization: ")
                .or_else(|| l.strip_prefix("Authorization: "))
        })
        .map(|v| v.trim().to_owned());
    let body = serde_json::from_slice(&data[head_end..]).unwrap_or(Value::Null);
    Some(Seen { path, auth, body })
}

fn sse(stream: &mut TcpStream, payloads: &[Value], pause: u64) -> std::io::Result<()> {
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    )?;
    stream.write_all(b": comment lines are ignored\n\n")?;
    for (i, p) in payloads.iter().enumerate() {
        if i > 0 && pause > 0 {
            std::thread::sleep(Duration::from_millis(pause));
        }
        stream.write_all(format!("data: {p}\n\n").as_bytes())?;
        stream.flush()?;
    }
    stream.write_all(b"data: [DONE]\n\n")?;
    stream.flush()
}

fn answer(stream: &mut TcpStream, say: Say) -> std::io::Result<()> {
    match say {
        Say::Sse(p) => sse(stream, &p, 0),
        Say::Slow(p, ms) => sse(stream, &p, ms),
        Say::Json(code, v) => reply(stream, code, "", &v),
        Say::Status(code, header, v) => reply(stream, code, header, &v),
    }
}

fn reply(stream: &mut TcpStream, code: u16, header: &str, v: &Value) -> std::io::Result<()> {
    let body = v.to_string();
    let extra = if header.is_empty() {
        String::new()
    } else {
        format!("{header}\r\n")
    };
    stream.write_all(
        format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
            .as_bytes(),
    )
}

pub(super) fn text(s: &str) -> Value {
    json!({ "choices": [{ "delta": { "content": s } }] })
}

pub(super) fn finish() -> Value {
    json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] })
}

fn call(index: u64, id: Option<&str>, name: Option<&str>, args: &str) -> Value {
    let mut tc = json!({ "index": index, "function": { "arguments": args } });
    if let Some(id) = id {
        tc["id"] = json!(id);
    }
    if let Some(n) = name {
        tc["function"]["name"] = json!(n);
    }
    json!({ "choices": [{ "delta": { "tool_calls": [tc] } }] })
}

fn redactor() -> Mutex<Redactor> {
    Mutex::new(Redactor::new(&Env {
        home: Some(r"C:\Users\madeup_user".into()),
        user: Some("madeup_user".into()),
        ..Env::default()
    }))
}

struct Run {
    result: Result<Finish, Failure>,
    messages: Vec<Value>,
    events: Vec<Event>,
    ran: Vec<(String, Value)>,
}

fn go(
    ep: &Endpoint,
    steps: usize,
    cancel: &AtomicBool,
    mut tool: impl FnMut(&str, &Value) -> Result<Value, String>,
) -> Run {
    let red = redactor();
    let t = Turn {
        endpoint: ep,
        tools: tool_schemas(),
        steps,
        max_chars: DEFAULT_MAX_CHARS,
        cancel,
        redactor: &red,
        deadline: std::time::Instant::now() + Duration::from_secs(60),
    };
    let mut messages = vec![
        json!({ "role": "system", "content": "system" }),
        json!({ "role": "user", "content": "why does it crash?" }),
    ];
    let (mut events, mut ran) = (Vec::new(), Vec::new());
    let result = run_turn(
        &t,
        &mut messages,
        &mut |n, a| {
            ran.push((n.to_owned(), a.clone()));
            tool(n, a)
        },
        &mut |e| events.push(e),
    );
    Run {
        result,
        messages,
        events,
        ran,
    }
}

fn plain(ep: &Endpoint) -> Run {
    go(ep, 8, &AtomicBool::new(false), |_, _| Ok(json!({})))
}

#[test]
fn text_deltas_are_assembled_and_the_key_goes_in_the_header_only() {
    let fake = Fake::start(vec![Say::Sse(vec![
        text("Hello"),
        text(", "),
        text("there"),
        finish(),
    ])]);
    let ep = fake.endpoint(Some("sk-made-up-key"));
    let run = plain(&ep);
    assert_eq!(
        run.result,
        Ok(Finish {
            requests: 1,
            capped: false
        })
    );
    let last = run.messages.last().unwrap();
    assert_eq!(last["role"], "assistant");
    assert_eq!(last["content"], "Hello, there");
    let deltas: Vec<_> = run
        .events
        .iter()
        .filter(|e| matches!(e, Event::Delta(_)))
        .collect();
    assert_eq!(deltas.len(), 3);
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen[0].path, "/v1/chat/completions");
    assert_eq!(seen[0].auth.as_deref(), Some("Bearer sk-made-up-key"));
    assert_eq!(seen[0].body["stream"], true);
    assert_eq!(seen[0].body["model"], "made-up/model");
    let names: Vec<_> = seen[0].body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"read_skill") && names.contains(&"log_errors"));
    // The key is in the header and nowhere in what the model is sent.
    assert!(!seen[0].body.to_string().contains("sk-made-up-key"));
}

#[test]
fn a_multi_tool_turn_completes_and_its_results_are_redacted() {
    let fake = Fake::start(vec![
        Say::Sse(vec![
            call(0, Some("c1"), Some("state"), ""),
            call(1, Some("c2"), Some("mod_info"), "{\"id\":"),
            call(1, None, None, "\"made.up\"}"),
        ]),
        Say::Sse(vec![text("Done."), finish()]),
    ]);
    let ep = fake.endpoint(None);
    let run = go(&ep, 8, &AtomicBool::new(false), |name, _| {
        Ok(json!({ "tool": name, "path": r"C:\Users\madeup_user\Mods\x.xml" }))
    });
    assert_eq!(
        run.result,
        Ok(Finish {
            requests: 2,
            capped: false
        })
    );
    assert_eq!(
        run.ran,
        vec![
            ("state".to_owned(), json!({})),
            ("mod_info".to_owned(), json!({ "id": "made.up" })),
        ]
    );
    let second = fake.body(1);
    let msgs = second["messages"].as_array().unwrap();
    let tools: Vec<_> = msgs.iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["tool_call_id"], "c1");
    assert_eq!(tools[1]["tool_call_id"], "c2");
    for t in tools {
        let c = t["content"].as_str().unwrap();
        assert!(!c.contains("madeup_user"), "redacted before it left: {c}");
        assert!(c.contains('~'));
    }
    let assistant = msgs.iter().find(|m| m.get("tool_calls").is_some()).unwrap();
    assert_eq!(assistant["tool_calls"].as_array().unwrap().len(), 2);
}

#[test]
fn the_step_cap_ends_with_an_answer_made_without_tools() {
    let fake = Fake::start(vec![
        Say::Sse(vec![call(0, Some("a"), Some("state"), "{}")]),
        Say::Sse(vec![call(0, Some("b"), Some("state"), "{}")]),
        Say::Sse(vec![text("Here is what I have."), finish()]),
    ]);
    let ep = fake.endpoint(None);
    let run = go(&ep, 2, &AtomicBool::new(false), |_, _| Ok(json!({})));
    assert_eq!(
        run.result,
        Ok(Finish {
            requests: 3,
            capped: true
        })
    );
    assert_eq!(fake.count(), 3, "two steps and one answer, no more");
    assert!(fake.body(0).get("tools").is_some());
    assert!(
        fake.body(2).get("tools").is_none(),
        "the last request offers no tools"
    );
    assert!(run.events.contains(&Event::StepCap(2)));
    assert_eq!(
        run.messages.last().unwrap()["content"],
        "Here is what I have."
    );
}

#[test]
fn a_429_with_a_short_retry_after_waits_once_then_the_message() {
    let limit = || {
        Say::Status(
            429,
            "Retry-After: 0",
            json!({ "error": { "message": "slow down" } }),
        )
    };
    let fake = Fake::start(vec![limit(), Say::Sse(vec![text("ok"), finish()])]);
    let ep = fake.endpoint(None);
    let run = plain(&ep);
    assert!(run.result.is_ok());
    assert!(run.events.contains(&Event::Waiting(0)));
    assert_eq!(fake.count(), 2);

    // A second 429 is not waited out: the player is told.
    let fake = Fake::start(vec![
        limit(),
        limit(),
        Say::Sse(vec![text("never"), finish()]),
    ]);
    let ep = fake.endpoint(None);
    let run = plain(&ep);
    assert_eq!(
        run.result,
        Err(Failure::Limit {
            wait: Some(0),
            daily: false
        })
    );
    assert_eq!(fake.count(), 2, "one wait, no more");

    // A long one isn't waited at all.
    let fake = Fake::start(vec![Say::Status(429, "Retry-After: 600", json!({}))]);
    let ep = fake.endpoint(None);
    let run = plain(&ep);
    assert_eq!(
        run.result,
        Err(Failure::Limit {
            wait: Some(600),
            daily: false
        })
    );
    assert_eq!(fake.count(), 1);
    assert!(run.result.unwrap_err().say(&ep).contains("10 minutes"));
}

#[test]
fn broken_tool_json_goes_back_to_the_model_once() {
    let fake = Fake::start(vec![
        Say::Sse(vec![call(0, Some("c1"), Some("state"), "{not json")]),
        Say::Sse(vec![text("Sorry."), finish()]),
    ]);
    let ep = fake.endpoint(None);
    let run = plain(&ep);
    assert!(run.result.is_ok());
    assert!(run.ran.is_empty(), "a call that can't be read is never run");
    let back = fake.body(1);
    let tool = back["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "tool")
        .unwrap()
        .clone();
    assert!(tool["content"].as_str().unwrap().contains("not valid JSON"));

    let fake = Fake::start(vec![
        Say::Sse(vec![call(0, Some("c1"), Some("state"), "{bad")]),
        Say::Sse(vec![call(0, Some("c2"), Some("state"), "[1]")]),
        Say::Sse(vec![text("never"), finish()]),
    ]);
    let run = plain(&fake.endpoint(None));
    assert_eq!(run.result, Err(Failure::Broken(Broken::BadToolCalls)));
    assert_eq!(fake.count(), 2);
}

#[test]
fn cancelling_stops_the_stream_in_the_middle() {
    let many: Vec<Value> = (0..12).map(|i| text(&format!("word{i} "))).collect();
    let fake = Fake::start(vec![Say::Slow(many, 60)]);
    let ep = fake.endpoint(None);
    let cancel = AtomicBool::new(false);
    let red = redactor();
    let t = Turn {
        endpoint: &ep,
        tools: tool_schemas(),
        steps: 8,
        max_chars: DEFAULT_MAX_CHARS,
        cancel: &cancel,
        redactor: &red,
        deadline: std::time::Instant::now() + Duration::from_secs(60),
    };
    let mut messages = vec![json!({ "role": "user", "content": "hi" })];
    let mut got = 0;
    let result = run_turn(&t, &mut messages, &mut |_, _| Ok(json!({})), &mut |e| {
        if matches!(e, Event::Delta(_)) {
            got += 1;
            if got == 2 {
                cancel.store(true, Ordering::Relaxed);
            }
        }
    });
    assert_eq!(result, Err(Failure::Cancelled));
    assert!(got < 12, "the rest of the answer was not read: {got}");
}

#[test]
fn a_server_that_refuses_tools_is_asked_again_without_them() {
    let fake = Fake::start(vec![
        Say::Json(
            400,
            json!({ "error": { "message": "this model does not support tools" } }),
        ),
        Say::Sse(vec![text("From context only."), finish()]),
    ]);
    let run = plain(&fake.endpoint(None));
    assert!(run.result.is_ok());
    assert!(run.events.contains(&Event::AnswerOnly));
    assert!(fake.body(0).get("tools").is_some());
    assert!(fake.body(1).get("tools").is_none());
}

#[test]
fn errors_are_worded_and_never_carry_the_key() {
    let fake = Fake::start(vec![
        Say::Json(401, json!({})),
        Say::Json(
            500,
            json!({ "error": { "message": "bad key sk-made-up-key here" } }),
        ),
    ]);
    let ep = fake.endpoint(Some("sk-made-up-key"));
    let first = plain(&ep).result.unwrap_err();
    assert_eq!(first, Failure::Refused);
    assert!(first.say(&ep).contains("refused the key"));
    let second = plain(&ep).result.unwrap_err();
    let said = second.say(&ep);
    assert!(
        said.contains("500") && !said.contains("sk-made-up-key"),
        "{said}"
    );
    // Nothing answers: the local words.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let gone = Endpoint {
        base: format!("http://{}/v1", listener.local_addr().unwrap()),
        ..ep.clone()
    };
    drop(listener);
    let f = plain(&gone).result.unwrap_err();
    assert_eq!(f, Failure::Unreachable);
    assert!(f.say(&gone).starts_with("Nothing answers at 127.0.0.1:"));
}

#[test]
fn the_key_never_prints_or_serialises() {
    let key = Secret::new("sk-made-up-key");
    let ep = Endpoint {
        backend: Backend::OpenRouter,
        base: OPENROUTER_URL.into(),
        model: "m".into(),
        key: Some(key.clone()),
    };
    assert!(!format!("{ep:?} {key:?}").contains("sk-made"));
    let action = Action::AssistantSetKey { key: key.clone() };
    assert!(!serde_json::to_string(&action).unwrap().contains("sk-made"));
    assert!(!format!("{action:?}").contains("sk-made"));
    // A script can still hand one over.
    let parsed: Action =
        serde_json::from_str(r#"{"do":"assistant_set_key","key":" sk-made-up-key "}"#).unwrap();
    assert_eq!(parsed, action);
    // Prefs hold no key field at all.
    let prefs = serde_json::to_string(&Config::default()).unwrap();
    assert!(!prefs.contains("key\":") && !prefs.contains("sk-"));
}

#[test]
fn the_model_list_keeps_tool_models_free_first_with_prices() {
    let list = parse_models(&json!({ "data": [
        { "id": "vendor/big", "name": "Big", "context_length": 128000,
          "pricing": { "prompt": "0.0000005", "completion": "0.000002" }, "supported_parameters": ["tools", "temperature"] },
        { "id": "vendor/plain", "supported_parameters": ["temperature"] },
        { "id": "vendor/small:free", "name": "Small", "pricing": { "prompt": "0", "completion": "0" },
          "supported_parameters": ["tools"] },
        { "id": "llama3" },
    ]}));
    let ids: Vec<_> = list.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["vendor/small:free", "llama3", "vendor/big"]);
    assert!(
        list.iter()
            .find(|m| m.id == "vendor/small:free")
            .unwrap()
            .free
    );
    let big = list.iter().find(|m| m.id == "vendor/big").unwrap();
    assert_eq!(big.price.as_deref(), Some("$0.50/M"));
    assert_eq!(big.context, Some(128000));
}

#[test]
fn models_and_usage_come_from_the_server() {
    let fake = Fake::start(vec![
        Say::Json(
            200,
            json!({ "data": [{ "id": "a:free", "supported_parameters": ["tools"] }] }),
        ),
        Say::Json(
            200,
            json!({ "data": { "usage": 0.25, "limit": 5.0, "is_free_tier": true } }),
        ),
    ]);
    let ep = fake.endpoint(Some("sk-made-up-key"));
    let models = models(&ep).unwrap();
    assert_eq!(models.len(), 1);
    let u = usage(&ep).unwrap();
    assert_eq!((u.used, u.limit, u.free_tier), (0.25, Some(5.0), true));
    let seen = fake.seen.lock().unwrap();
    assert_eq!(
        (seen[0].path.as_str(), seen[1].path.as_str()),
        ("/v1/models", "/v1/key")
    );
}

#[test]
fn old_tool_results_shrink_before_old_turns_go() {
    let big = "x".repeat(5_000);
    let mut m = vec![
        json!({ "role": "system", "content": "system" }),
        json!({ "role": "user", "content": "first" }),
        json!({ "role": "tool", "tool_call_id": "a", "content": json!({ "data": big }).to_string() }),
        json!({ "role": "assistant", "content": "answer" }),
        json!({ "role": "user", "content": "second" }),
    ];
    fit(&mut m, 2_000);
    assert!(m[2]["content"].as_str().unwrap().contains("shortened"));
    assert_eq!(m.len(), 5, "shortening was enough");
    let mut m2 = m.clone();
    m2[3]["content"] = json!("y".repeat(5_000));
    fit(&mut m2, 2_000);
    assert_eq!(m2[0]["role"], "system");
    assert_eq!(m2.last().unwrap()["content"], "second");
    assert!(m2.len() < 5, "the oldest exchange went");
}

// The window's side: consent, the key, the transcript.

fn chat_app(tag: &str, fake: &Fake) -> crate::app::App {
    let (mut app, _dir) = app(tag);
    app.chat.net = true;
    let cfg = &mut app.settings.prefs.assistant;
    cfg.backend = Some(Backend::Custom);
    cfg.custom_url = fake.base.clone();
    cfg.models.insert("custom".into(), "made-up/model".into());
    app
}

fn settle(app: &mut crate::app::App) {
    for _ in 0..300 {
        super::chat::poll(app);
        if !app.chat.is_running() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the turn didn't finish");
}

#[test]
fn nothing_is_sent_before_consent_and_revoking_stops_the_next_send() {
    let fake = Fake::start(vec![
        Say::Json(200, json!({ "data": [{ "id": "made-up/model" }] })),
        Say::Sse(vec![text("Hi."), finish()]),
        Say::Sse(vec![text("never"), finish()]),
    ]);
    let mut app = chat_app("consent", &fake);
    let err = app
        .apply(&Action::AssistantAsk {
            text: "why?".into(),
        })
        .unwrap_err();
    assert!(err.contains("allow"), "{err}");
    assert!(app.chat.entries.is_empty() && !app.chat.is_running());
    // The panel's other actions send nothing either.
    app.apply(&Action::AssistantRetry).unwrap();
    app.apply(&Action::AssistantPreview { show: true }).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(fake.count(), 0, "no request before consent");

    // Allowing asks the server what models it has; then a question.
    app.apply(&Action::AssistantConsent {
        backend: Backend::Custom,
        allow: true,
    })
    .unwrap();
    for _ in 0..200 {
        super::chat::poll(&mut app);
        if !app.chat.models.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(app.chat.models.len(), 1);
    app.apply(&Action::AssistantAsk {
        text: "why?".into(),
    })
    .unwrap();
    settle(&mut app);
    assert!(
        app.chat
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Said { shown, .. } if shown == "Hi."))
    );

    app.apply(&Action::AssistantConsent {
        backend: Backend::Custom,
        allow: false,
    })
    .unwrap();
    let before = fake.count();
    assert!(
        app.apply(&Action::AssistantAsk {
            text: "again".into()
        })
        .is_err()
    );
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(fake.count(), before, "revoked: the next send never happens");
}

#[test]
fn headless_runs_never_use_the_network() {
    let (mut app, _dir) = app("headless");
    let cfg = &mut app.settings.prefs.assistant;
    cfg.backend = Some(Backend::Ollama);
    cfg.allow(Backend::Ollama);
    cfg.models.insert("ollama".into(), "llama3".into());
    assert!(!app.chat.net);
    assert!(
        app.apply(&Action::AssistantAsk { text: "hi".into() })
            .unwrap_err()
            .contains("headless")
    );
}

#[test]
fn a_question_runs_tools_on_the_window_and_proposals_become_cards() {
    let fake = Fake::start(vec![
        Say::Sse(vec![
            call(0, Some("c1"), Some("problems"), "{}"),
            call(
                1,
                Some("c2"),
                Some("propose_hunt"),
                "{\"title\":\"Find the culprit\"}",
            ),
        ]),
        Say::Sse(vec![text("I propose a hunt."), finish()]),
    ]);
    let mut app = chat_app("tools", &fake);
    app.settings.prefs.assistant.allow(Backend::Custom);
    app.apply(&Action::AssistantAsk {
        text: "it crashes".into(),
    })
    .unwrap();
    assert!(app.chat.is_running());
    settle(&mut app);
    let e = &app.chat.entries;
    assert!(matches!(e[0], Entry::You { .. }));
    assert!(e.iter().any(
        |x| matches!(x, Entry::Tool { name, state: ToolState::Done(_), .. } if name == "problems")
    ));
    assert!(e.iter().any(|x| matches!(x, Entry::Proposal(1))));
    assert!(
        e.iter()
            .any(|x| matches!(x, Entry::Said { shown, .. } if shown == "I propose a hunt."))
    );
    assert_eq!(
        app.assistant.proposals.len(),
        1,
        "a card, and nothing changed"
    );
    // The first message carried the system prompt, the context and the question.
    let first = fake.body(0);
    let msgs = first["messages"].as_array().unwrap();
    assert_eq!(msgs[0]["role"], "system");
    assert!(msgs[0]["content"].as_str().unwrap().contains("read_skill"));
    assert!(msgs[1]["content"].as_str().unwrap().contains("it crashes"));
    // And the chat goes on: a second question adds to it.
    assert!(app.chat.entries.len() >= 5);
}

#[test]
fn stop_ends_the_answer_and_a_new_chat_clears_it() {
    let many: Vec<Value> = (0..30).map(|i| text(&format!("w{i} "))).collect();
    let fake = Fake::start(vec![Say::Slow(many, 40)]);
    let mut app = chat_app("stop", &fake);
    app.settings.prefs.assistant.allow(Backend::Custom);
    app.apply(&Action::AssistantAsk { text: "go".into() })
        .unwrap();
    assert!(
        app.apply(&Action::AssistantAsk {
            text: "again".into()
        })
        .is_err(),
        "one answer at a time"
    );
    std::thread::sleep(Duration::from_millis(150));
    super::chat::poll(&mut app);
    app.apply(&Action::AssistantStop).unwrap();
    assert!(!app.chat.is_running());
    assert!(matches!(app.chat.entries.last(), Some(Entry::Note(_))));
    let frozen = app.chat.entries.len();
    std::thread::sleep(Duration::from_millis(250));
    super::chat::poll(&mut app);
    assert_eq!(
        app.chat.entries.len(),
        frozen,
        "what the stopped turn still sends is ignored"
    );
    app.apply(&Action::AssistantNew).unwrap();
    assert!(app.chat.entries.is_empty());
}

#[test]
fn the_key_is_kept_in_the_store_and_never_in_prefs_or_describe() {
    let fake = Fake::start(vec![]);
    let mut app = chat_app("key", &fake);
    let store = Arc::new(crate::workshop::key::Memory::default());
    app.chat.use_vault(Backend::OpenRouter, store.clone());
    app.settings.prefs.assistant.backend = Some(Backend::OpenRouter);
    app.apply(&Action::AssistantSetKey {
        key: Secret::new("sk-made-up-key"),
    })
    .unwrap();
    for _ in 0..100 {
        super::chat::poll(&mut app);
        if app
            .settings
            .prefs
            .assistant
            .keys_kept
            .contains(&Backend::OpenRouter)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    use crate::workshop::key::Vault;
    assert_eq!(store.get(), Ok(Some("sk-made-up-key".into())));
    assert!(
        app.settings
            .prefs
            .assistant
            .keys_kept
            .contains(&Backend::OpenRouter)
    );
    let prefs = serde_json::to_string(&app.settings.prefs).unwrap();
    let described = crate::agent::describe(&app).to_string();
    for text in [prefs, described, format!("{:?}", app.settings.prefs)] {
        assert!(!text.contains("sk-made-up-key"));
    }
    assert!(app.chat.has_key(Backend::OpenRouter));
    app.apply(&Action::AssistantForgetKey).unwrap();
    assert!(!app.chat.has_key(Backend::OpenRouter));
    for _ in 0..100 {
        if store.get() == Ok(None) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(store.get(), Ok(None));
}

#[test]
fn the_free_requests_of_the_day_start_again_each_day() {
    let mut cfg = Config::default();
    assert_eq!(super::chat::requests_today(&cfg), 0);
    cfg.day = 1;
    cfg.requests = 7;
    assert_eq!(
        super::chat::requests_today(&cfg),
        0,
        "another day starts again"
    );
}

#[test]
fn consent_is_for_one_host_and_a_new_address_asks_again() {
    let fake = Fake::start(vec![]);
    let mut app = chat_app("host", &fake);
    app.apply(&Action::AssistantConsent {
        backend: Backend::Custom,
        allow: true,
    })
    .unwrap();
    assert!(app.settings.prefs.assistant.allowed(Backend::Custom));
    app.apply(&Action::AssistantUrl {
        url: "http://127.0.0.1:9/v1".into(),
    })
    .unwrap();
    assert!(!app.settings.prefs.assistant.allowed(Backend::Custom));
    app.settings
        .prefs
        .assistant
        .models
        .insert("custom".into(), "m".into());
    let err = app
        .apply(&Action::AssistantAsk { text: "hi".into() })
        .unwrap_err();
    assert!(err.contains("allow"), "{err}");
    // Going back to the first address doesn't bring the consent back either.
    app.apply(&Action::AssistantUrl {
        url: fake.base.clone(),
    })
    .unwrap();
    assert!(!app.settings.prefs.assistant.allowed(Backend::Custom));
    assert_eq!(fake.count(), 0);
}

#[test]
fn a_key_is_never_sent_over_plain_http_to_another_machine() {
    let ep = Endpoint {
        backend: Backend::Custom,
        base: "http://models.example.invalid/v1".into(),
        model: "m".into(),
        key: Some(Secret::new("sk-made-up-key")),
    };
    assert!(!ep.secure());
    let run = plain(&ep);
    assert_eq!(run.result, Err(Failure::Insecure));
    assert!(run.result.unwrap_err().say(&ep).contains("https"));
    assert!(models(&ep).is_err());
    for ok in [
        "https://models.example.invalid/v1",
        "http://localhost:1/v1",
        "http://127.0.0.1:1/v1",
        "http://[::1]:1/v1",
    ] {
        assert!(
            Endpoint {
                base: ok.into(),
                ..ep.clone()
            }
            .secure(),
            "{ok}"
        );
    }
    // The address setting refuses it too.
    let (mut app, _dir) = app("plain-http");
    app.settings.prefs.assistant.backend = Some(Backend::Custom);
    assert!(
        app.apply(&Action::AssistantUrl {
            url: "http://models.example.invalid/v1".into()
        })
        .is_err()
    );
    app.apply(&Action::AssistantUrl {
        url: "https://models.example.invalid/v1".into(),
    })
    .unwrap();
    app.apply(&Action::AssistantUrl {
        url: "http://localhost:8080/v1".into(),
    })
    .unwrap();
}

#[test]
fn streamed_text_is_restored_piece_by_piece_and_capped() {
    use super::chat::{MAX_SAID, grow_said};
    let red = redactor();
    // Names the model quotes from its redacted context come back for the screen.
    let (mut raw, mut shown, mut done) = (String::new(), String::new(), 0);
    for piece in ["Look in ", "<us", "er>'s folder", " now"] {
        grow_said(&mut raw, &mut shown, &mut done, piece, &red);
    }
    super::chat::flush_one(&raw, &mut shown, &mut done, &red);
    assert_eq!(raw, "Look in <user>'s folder now");
    assert_eq!(shown, "Look in madeup_user's folder now");
    // A long answer stops growing and says so.
    let (mut raw, mut shown, mut done) = (String::new(), String::new(), 0);
    for _ in 0..(MAX_SAID / 1000 + 5) {
        grow_said(&mut raw, &mut shown, &mut done, &"x".repeat(1000), &red);
    }
    assert!(
        raw.len() < MAX_SAID + 1000 && shown.contains("cut:"),
        "{}",
        raw.len()
    );
    assert_eq!(done, usize::MAX);
}

#[test]
fn the_step_note_never_costs_the_question_and_this_turns_results_shrink() {
    let big = json!({ "data": "y".repeat(6_000) }).to_string();
    let mut m = vec![
        json!({ "role": "system", "content": "system" }),
        json!({ "role": "user", "content": "the real question" }),
        json!({ "role": "tool", "tool_call_id": "a", "content": big }),
        json!({ "role": "user", "content": super::openai::STEP_NOTE }),
    ];
    fit(&mut m, 1_500);
    assert!(m.iter().any(|x| x["content"] == "the real question"));
    assert!(m[2]["content"].as_str().unwrap().contains("shortened"));
    assert!(m.len() == 4);
}

#[test]
fn retry_after_may_be_a_date_and_a_plain_429_does_not_claim_a_daily_limit() {
    use super::openai::parse_retry_after;
    assert_eq!(parse_retry_after(" 7 "), Some(7));
    let soon = chrono::Utc::now() + chrono::Duration::seconds(90);
    let header = soon.format("%a, %d %b %Y %H:%M:%S GMT").to_string();
    let got = parse_retry_after(&header).unwrap();
    assert!((85..=91).contains(&got), "{got}");
    assert_eq!(parse_retry_after("Sun, 06 Nov 1994 08:49:37 GMT"), Some(0));
    assert_eq!(parse_retry_after("soon"), None);
    let fake = Fake::start(vec![Say::Status(
        429,
        "",
        json!({ "error": { "message": "rate limited" } }),
    )]);
    let ep = fake.endpoint(None);
    let f = plain(&ep).result.unwrap_err();
    assert_eq!(
        f,
        Failure::Limit {
            wait: None,
            daily: false
        }
    );
    assert!(!f.say(&ep).contains("today"));
    let fake = Fake::start(vec![Say::Status(
        429,
        "",
        json!({ "error": { "message": "Rate limit exceeded: free-models-per-day" } }),
    )]);
    let ep = fake.endpoint(None);
    let f = plain(&ep).result.unwrap_err();
    assert!(f.say(&ep).contains("today"));
}

#[test]
fn tool_names_are_cut_and_a_silent_server_can_be_stopped_or_timed_out() {
    let long = "n".repeat(300);
    let fake = Fake::start(vec![
        Say::Sse(vec![call(0, Some("c"), Some(&long), "{}")]),
        Say::Sse(vec![text("ok"), finish()]),
    ]);
    let run = plain(&fake.endpoint(None));
    assert!(run.ran.is_empty() || run.ran[0].0.chars().count() <= 64);
    let seen = fake.body(1);
    let call_name = seen["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|m| m.get("tool_calls"))
        .unwrap()[0]["function"]["name"]
        .as_str()
        .unwrap()
        .chars()
        .count();
    assert_eq!(call_name, 64);

    // The server says one word and goes quiet; Esc lands at once, not when it speaks.
    let fake = Fake::start(vec![Say::Slow(vec![text("a"), text("b")], 4_000)]);
    let ep = fake.endpoint(None);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.store(true, Ordering::Relaxed);
    });
    let started = std::time::Instant::now();
    let run = go(&ep, 8, &cancel, |_, _| Ok(json!({})));
    stopper.join().unwrap();
    assert_eq!(run.result, Err(Failure::Cancelled));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );

    // And a question past its time limit is ended.
    let fake = Fake::start(vec![Say::Slow(vec![text("a"), text("b")], 4_000)]);
    let ep = fake.endpoint(None);
    let red = redactor();
    let cancel = AtomicBool::new(false);
    let t = Turn {
        endpoint: &ep,
        tools: tool_schemas(),
        steps: 8,
        max_chars: DEFAULT_MAX_CHARS,
        cancel: &cancel,
        redactor: &red,
        deadline: std::time::Instant::now() + Duration::from_millis(400),
    };
    let mut messages = vec![json!({ "role": "user", "content": "hi" })];
    let started = std::time::Instant::now();
    let result = run_turn(&t, &mut messages, &mut |_, _| Ok(json!({})), &mut |_| {});
    assert_eq!(result, Err(Failure::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(2));
}
