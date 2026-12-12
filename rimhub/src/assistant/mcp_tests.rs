//! A7's tests: the token, loopback-only checks, the tool list, a `propose_*` call, the size cap
//! and the stdio bridge. Loopback sockets only.

use std::io::{Cursor, Read, Write};
use std::net::TcpStream;

use serde_json::{Value, json};

use super::mcp::{self, Handle};
use super::proposals_tests::{app, order};
use super::redact::Redactor;
use super::{chat, tools};
use crate::app::App;

/// One request on a fresh connection: the status and the body.
fn http(port: u16, headers: &[(&str, String)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!("POST /mcp HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("Connection: close\r\n\r\n");
    s.write_all(req.as_bytes()).unwrap();
    s.write_all(body.as_bytes()).unwrap();
    let mut raw = String::new();
    s.read_to_string(&mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    (
        head.split(' ').nth(1).unwrap().parse().unwrap(),
        body.to_owned(),
    )
}

fn good(h: &Handle) -> Vec<(&'static str, String)> {
    vec![
        ("Host", format!("127.0.0.1:{}", h.port())),
        ("Authorization", format!("Bearer {}", h.token())),
    ]
}

fn rpc(h: &Handle, method: &str, params: Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let (code, text) = http(h.port(), &good(h), &body.to_string());
    assert_eq!(code, 200, "{text}");
    serde_json::from_str(&text).unwrap()
}

/// A server whose tool calls the test's own thread answers, as the window's does: `client` runs
/// on another thread while this one pumps `chat::poll`.
fn serve<R: Send>(app: &mut App, client: impl FnOnce(&Handle) -> R + Send) -> R {
    let h = mcp::start(
        chat::mcp_dispatch(app),
        std::sync::Arc::new(std::sync::Mutex::new(Redactor::default())),
    )
    .unwrap();
    std::thread::scope(|s| {
        let t = s.spawn(|| client(&h));
        while !t.is_finished() {
            chat::poll(app);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        t.join().unwrap()
    })
}

fn idle() -> Handle {
    let dispatch: mcp::Dispatch = std::sync::Arc::new(|_, _, _| std::sync::mpsc::channel().1);
    mcp::start(
        dispatch,
        std::sync::Arc::new(std::sync::Mutex::new(Redactor::default())),
    )
    .unwrap()
}

#[test]
fn a_missing_or_wrong_token_is_refused() {
    let h = idle();
    let host = ("Host", format!("127.0.0.1:{}", h.port()));
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string();
    assert_eq!(http(h.port(), std::slice::from_ref(&host), &body).0, 401);
    let wrong = ("Authorization", "Bearer nope".to_owned());
    assert_eq!(http(h.port(), &[host.clone(), wrong], &body).0, 401);
    let short = ("Authorization", format!("Bearer {}", &h.token()[1..]));
    assert_eq!(http(h.port(), &[host, short], &body).0, 401);
    assert_eq!(http(h.port(), &good(&h), &body).0, 200);
    assert_eq!(h.token().len(), 64);
    assert!(mcp::same_token("abc", "abc") && !mcp::same_token("abc", "abd"));
}

#[test]
fn only_loopback_hosts_and_origins_are_accepted() {
    let h = idle();
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string();
    let auth = ("Authorization", format!("Bearer {}", h.token()));
    let port = h.port();
    let with = |host: &str, origin: Option<&str>| {
        let mut hd = vec![("Host", host.to_owned()), auth.clone()];
        if let Some(o) = origin {
            hd.push(("Origin", o.to_owned()));
        }
        http(port, &hd, &body).0
    };
    assert_eq!(with(&format!("localhost:{port}"), None), 200);
    assert_eq!(with(&format!("[::1]:{port}"), None), 200);
    let local = format!("127.0.0.1:{port}");
    assert_eq!(with(&local, Some(&format!("http://localhost:{port}"))), 200);
    // DNS rebinding: a name that resolves here, a foreign page, a wrong port, no Host at all.
    assert_eq!(with(&format!("evil.example:{port}"), None), 403);
    assert_eq!(with(&local, Some("https://evil.example")), 403);
    assert_eq!(with(&local, Some("http://localhost.evil.example")), 403);
    assert_eq!(with("127.0.0.1:1", None), 403);
    assert_eq!(http(port, std::slice::from_ref(&auth), &body).0, 403);
    // The listener is bound to the loopback address, so another machine can't reach it (a
    // non-loopback peer is also refused in `serve`); a stopped server accepts nothing.
    h.stop();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}

#[test]
fn an_oversized_request_is_refused_before_it_is_read() {
    let h = idle();
    let mut s = TcpStream::connect(("127.0.0.1", h.port())).unwrap();
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n",
        h.port(),
        h.token(),
        mcp::MAX_BODY + 1
    );
    s.write_all(head.as_bytes()).unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    assert!(raw.starts_with("HTTP/1.1 413"), "{raw}");
}

#[test]
fn initialize_and_the_tool_list_match_the_registry() {
    let h = idle();
    let init = rpc(&h, "initialize", json!({ "protocolVersion": "2025-06-18" }));
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "rimhub");
    let init = rpc(&h, "initialize", json!({ "protocolVersion": "1999-01-01" }));
    assert_eq!(init["result"]["protocolVersion"], mcp::VERSIONS[0]);
    let listed = rpc(&h, "tools/list", json!({}));
    let mut got: Vec<String> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    let mut want: Vec<String> = tools::list().iter().map(|t| t.name.to_owned()).collect();
    got.sort();
    want.sort();
    assert_eq!(got, want);
    assert!(want.iter().any(|n| n == "propose_order"));
    assert!(
        got.iter().any(|n| n == "propose_patch"),
        "the registry's patch tool is served"
    );
    for t in listed["result"]["tools"].as_array().unwrap() {
        assert_eq!(t["inputSchema"]["type"], "object");
    }
    assert_eq!(rpc(&h, "nope", json!({}))["error"]["code"], -32601);
    // A notification gets no answer body.
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string();
    assert_eq!(http(h.port(), &good(&h), &note).0, 202);
}

#[test]
fn skills_are_served_as_prompts() {
    let h = idle();
    let list = rpc(&h, "prompts/list", json!({}));
    let names: Vec<&str> = list["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert!(!names.is_empty());
    let got = rpc(&h, "prompts/get", json!({ "name": names[0] }));
    let text = got["result"]["messages"][0]["content"]["text"].as_str();
    assert!(text.is_some_and(|t| !t.is_empty()));
    let missing = rpc(&h, "prompts/get", json!({ "name": "zzz" }));
    assert_eq!(missing["error"]["code"], -32602);
}

#[test]
fn a_read_tool_runs_on_the_window_and_a_propose_tool_only_makes_a_card() {
    let (mut app, _) = app("mcp");
    let before = order(&app);
    let (state, proposed, unknown) = serve(&mut app, |h| {
        (
            rpc(h, "tools/call", json!({ "name": "state", "arguments": {} })),
            rpc(
                h,
                "tools/call",
                json!({ "name": "propose_order", "arguments": { "moves": [
                    { "name": "Made-up 6", "before": "Made-up 1" } ] } }),
            ),
            rpc(h, "tools/call", json!({ "name": "save", "arguments": {} })),
        )
    });
    assert_eq!(state["result"]["isError"], false);
    assert_eq!(proposed["result"]["isError"], false, "{proposed}");
    let text = proposed["result"]["content"][0]["text"].as_str().unwrap();
    let text: Value = serde_json::from_str(text).unwrap();
    assert!(text["proposal"].is_u64());
    // One card, waiting; the load order is untouched.
    assert_eq!(app.assistant.proposals.len(), 1);
    assert_eq!(order(&app), before);
    // A tool the registry doesn't have can't be called, whatever the Action set holds.
    assert_eq!(unknown["error"]["code"], -32602);
}

#[test]
fn the_bridge_relays_a_round_trip() {
    let (mut app, _) = app("mcp-bridge");
    let lines = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "state", "arguments": {} } }),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n";
    let (out, bad) = serve(&mut app, |h| {
        let mut out = Vec::new();
        mcp::run_bridge(h.port(), h.token(), Cursor::new(lines), &mut out).unwrap();
        // A wrong token comes back as an error for the request, not a hang.
        let mut bad = Vec::new();
        let one = json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" }).to_string() + "\n";
        mcp::run_bridge(h.port(), "wrong", Cursor::new(one), &mut bad).unwrap();
        (
            String::from_utf8(out).unwrap(),
            String::from_utf8(bad).unwrap(),
        )
    });
    let replies: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // The notification has no reply.
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["id"], 1);
    assert_eq!(replies[1]["id"], 2);
    assert_eq!(replies[1]["result"]["isError"], false);
    let bad: Value = serde_json::from_str(bad.trim()).unwrap();
    assert_eq!(bad["id"], 9);
    assert!(bad["error"].is_object());
}

#[test]
fn a_call_that_timed_out_is_not_run_later() {
    let (mut app, _) = app("mcp-late");
    let dispatch = chat::mcp_dispatch(&app);
    let gone = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let late = dispatch(
        "propose_order".into(),
        json!({ "moves": [{ "name": "Made-up 6", "before": "Made-up 1" }] }),
        gone,
    );
    chat::poll(&mut app);
    assert!(late.recv().unwrap().is_err());
    assert!(app.assistant.proposals.is_empty());
}

#[test]
fn the_head_is_checked_before_the_body_and_the_small_rules_hold() {
    let h = idle();
    let port = h.port();
    let send = |head: String| {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(head.as_bytes()).unwrap();
        let mut raw = String::new();
        let _ = s.read_to_string(&mut raw);
        raw
    };
    // A wrong token is answered at once, though the promised body never comes.
    let early = send(format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer no\r\nContent-Length: 100\r\n\r\n"
    ));
    assert!(early.starts_with("HTTP/1.1 401"), "{early}");
    // Two lengths are refused.
    let twice = send(format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\n{{}}"
    ));
    assert!(twice.starts_with("HTTP/1.1 400"), "{twice}");
    // The scheme is case-insensitive; an Origin on another port is not ours.
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string();
    let lower = vec![
        ("Host", format!("127.0.0.1:{port}")),
        ("Authorization", format!("bearer {}", h.token())),
    ];
    assert_eq!(http(port, &lower, &body).0, 200);
    let mut other = good(&h);
    other.push(("Origin", "http://localhost:1".into()));
    assert_eq!(http(port, &other, &body).0, 403);
}

#[test]
fn the_bridge_gives_up_when_the_server_is_gone() {
    let h = idle();
    let port = h.port();
    h.stop();
    std::thread::sleep(std::time::Duration::from_millis(200));
    let line = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string() + "\n";
    let mut out = Vec::new();
    let r = mcp::run_bridge(port, "t", Cursor::new(line.repeat(10)), &mut out);
    assert!(r.is_err());
    assert_eq!(String::from_utf8(out).unwrap().lines().count(), 5);
    // A line of exactly the cap is not "too large".
    let pad = mcp::MAX_BODY - json!({ "id": 1, "p": "" }).to_string().len();
    let exact = json!({ "id": 1, "p": "x".repeat(pad) }).to_string();
    assert_eq!(exact.len(), mcp::MAX_BODY);
    let mut out = Vec::new();
    let _ = mcp::run_bridge(port, "t", Cursor::new(exact + "\r\n"), &mut out);
    assert!(!String::from_utf8(out).unwrap().contains("too large"));
}
