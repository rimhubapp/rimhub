//! A6's tests. The agent is a fake: this test program started again, running only
//! `fake_agent` below, which speaks scripted JSON-RPC on its stdio and logs every line it
//! receives. No real CLI and no network is ever used.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::acp::{self, AcpError, Config, Found, Launch, McpLaunch, Out, Session};
use super::chat::{self, Entry, Rig};
use super::openai::Backend;
use super::proposals_tests::app;
use crate::app::Action;

const WAIT: Duration = Duration::from_secs(40);

// ---------------------------------------------------------------------------------------------
// The fake agent

/// Started by the tests with `RIMHUB_FAKE_ACP` set: then it is the agent, and never returns.
/// Run on its own (no variable) it does nothing and passes.
#[test]
fn fake_agent() {
    let Ok(raw) = std::env::var("RIMHUB_FAKE_ACP") else {
        return;
    };
    let scn: Value = serde_json::from_str(&raw).unwrap();
    run_fake(&scn);
    std::process::exit(0);
}

fn run_fake(scn: &Value) {
    // A grandchild that only waits, to be found and killed with the tree.
    if scn["sleep"] == true {
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    let log_path = scn["log"].as_str().unwrap().to_owned();
    let log = |line: &str| {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .unwrap();
        writeln!(f, "{line}").unwrap();
    };
    let out = std::io::stdout();
    let send = |v: Value| {
        let mut o = out.lock();
        writeln!(o, "{v}").unwrap();
        o.flush().unwrap();
    };
    // Noise a real adapter's runtime may print: it must be skipped.
    println!("not json at all");
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let reply =
        |id: &Value, result: Value| send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    // Sends a request of the agent's own and waits for its answer, logging what comes.
    let ask = |lines: &mut std::io::Lines<std::io::StdinLock<'_>>,
               id: u64,
               method: &str,
               params: Value| {
        send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        for line in lines.by_ref() {
            let line = line.unwrap();
            log(&line);
            let m: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            if m["id"] == id && m.get("method").is_none() {
                return;
            }
        }
    };
    let opts = json!([
        { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
        { "optionId": "always", "name": "Always", "kind": "allow_always" },
        { "optionId": "reject", "name": "Reject", "kind": "reject_once" },
    ]);
    while let Some(Ok(line)) = lines.next() {
        log(&line);
        let Ok(m) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = m["id"].clone();
        match m["method"].as_str().unwrap_or("") {
            "initialize" => reply(
                &id,
                json!({
                    "protocolVersion": scn.get("protocol").cloned().unwrap_or(json!(1)),
                    "agentCapabilities": { "mcpCapabilities": { "http": true } },
                    "authMethods": [],
                }),
            ),
            "session/new" => {
                if scn["login"] == true {
                    send(json!({ "jsonrpc": "2.0", "id": id,
                        "error": { "code": -32000, "message": "Authentication required" } }));
                    continue;
                }
                let modes: Vec<Value> = scn["modes"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|m| json!({ "id": m, "name": m }))
                    .collect();
                reply(
                    &id,
                    json!({ "sessionId": "s1",
                        "modes": { "currentModeId": "auto", "availableModes": modes } }),
                );
            }
            "session/set_mode" => {
                if scn["set_mode_error"] == true {
                    send(json!({ "jsonrpc": "2.0", "id": id,
                        "error": { "code": -32602, "message": "no such mode" } }));
                } else {
                    reply(&id, json!({}));
                }
            }
            "session/prompt" => {
                let asked = m["params"]["prompt"][0]["text"].as_str().unwrap_or("");
                let update = |u: Value| {
                    send(json!({ "jsonrpc": "2.0", "method": "session/update",
                        "params": { "sessionId": "s1", "update": u } }))
                };
                match scn["prompt"].as_str().unwrap_or("chat") {
                    "perms" => {
                        // The shapes Claude Code's adapter really sent (A0 logs).
                        let claude = |tool: &str, server: &str, source: &str| {
                            json!({ "toolCallId": "t", "name": tool, "status": "pending",
                                "rawInput": {}, "title": tool, "kind": "other", "content": [],
                                "_meta": { "claudeCode": { "toolName": tool,
                                    "mcpServer": { "name": server, "source": source } } } })
                        };
                        let bash = json!({ "toolCallId": "t1", "title": "Bash", "kind": "execute",
                            "rawInput": { "command": "rm -rf everything" } });
                        let ours = claude("mcp__rimhub__list_mods", "rimhub", "dynamic");
                        let write = json!({ "toolCallId": "t3", "title": "Write", "kind": "edit",
                            "rawInput": { "file_path": "hello.txt" } });
                        // A Read whose path carries our server's and a tool's names.
                        let crafted = json!({ "toolCallId": "t4", "kind": "read",
                            "title": "Read C:/x/mcp__rimhub__list_mods rimhub list_mods",
                            "rawInput": { "file_path": "C:/x/mcp__rimhub__list_mods" } });
                        let other_server = claude("mcp__dummy__list_mods", "dummy", "dynamic");
                        let user_server = claude("mcp__rimhub__list_mods", "rimhub", "user");
                        for (n, call) in [bash, ours, write, crafted, other_server, user_server]
                            .into_iter()
                            .enumerate()
                        {
                            ask(
                                &mut lines,
                                100 + n as u64,
                                "session/request_permission",
                                json!({ "sessionId": "s1", "toolCall": call, "options": opts }),
                            );
                        }
                        ask(
                            &mut lines,
                            110,
                            "fs/write_text_file",
                            json!({ "sessionId": "s1", "path": "x.txt", "content": "y" }),
                        );
                        ask(
                            &mut lines,
                            111,
                            "fs/read_text_file",
                            json!({ "sessionId": "s1", "path": "C:/secret.txt" }),
                        );
                        ask(
                            &mut lines,
                            112,
                            "terminal/create",
                            json!({ "sessionId": "s1", "command": "dir" }),
                        );
                    }
                    "codex_perms" => {
                        // Codex: the tool_call comes first, then a request that names nothing.
                        let mcp = |id: &str, server: &str, tool: &str| {
                            update(json!({ "sessionUpdate": "tool_call", "toolCallId": id,
                                "kind": "execute", "title": format!("{server}: {tool}"),
                                "status": "in_progress",
                                "rawInput": { "server": server, "tool": tool, "arguments": {} },
                                "_meta": { "is_mcp_tool_call": true } }))
                        };
                        mcp("exec-1", "rimhub", "list_mods");
                        mcp("exec-2", "elsewhere", "list_mods");
                        mcp("exec-3", "rimhub", "delete_everything");
                        let copts = json!([
                            { "optionId": "allow_once", "name": "Allow", "kind": "allow_once" },
                            { "optionId": "allow_always", "name": "Always", "kind": "allow_always" },
                            { "optionId": "cancel", "name": "Cancel", "kind": "reject_once" },
                        ]);
                        let approval = json!({ "is_mcp_tool_approval": true });
                        let cases = [
                            ("exec-1", "execute", Some(&approval)),
                            ("exec-2", "execute", Some(&approval)),
                            ("exec-3", "execute", Some(&approval)),
                            ("exec-unknown", "execute", Some(&approval)),
                            ("exec-1", "execute", None),
                        ];
                        for (n, (id, kind, meta)) in cases.into_iter().enumerate() {
                            let mut params = json!({ "sessionId": "s1", "options": copts,
                                "toolCall": { "toolCallId": id, "kind": kind,
                                    "status": "pending" } });
                            if let Some(m) = meta {
                                params["_meta"] = m.clone();
                            }
                            ask(
                                &mut lines,
                                200 + n as u64,
                                "session/request_permission",
                                params,
                            );
                        }
                    }
                    "flood" => {
                        for _ in 0..4 {
                            update(json!({ "sessionUpdate": "agent_message_chunk",
                                "content": { "type": "text", "text": "x".repeat(20_000) } }));
                        }
                    }
                    "drift" => {
                        update(json!({ "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "before" } }));
                        let cfg = |mode: &str| {
                            json!({ "sessionUpdate": "config_option_update",
                            "configOptions": [
                                { "id": "model", "currentValue": "m" },
                                { "id": "mode", "currentValue": mode },
                            ] })
                        };
                        // The safe mode again is no drift.
                        update(cfg(scn["safe"].as_str().unwrap()));
                        update(json!({ "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "still fine" } }));
                        if scn["drift_with"] == "mode_update" {
                            update(json!({ "sessionUpdate": "current_mode_update",
                                "currentModeId": "auto" }));
                        } else {
                            update(cfg("auto"));
                        }
                        // Ignores a cancel: only the kill can end it.
                        for line in lines.by_ref() {
                            log(&line.unwrap());
                        }
                        return;
                    }
                    "hang" => {
                        let child = std::process::Command::new(std::env::current_exe().unwrap())
                            .args(["--exact", "assistant::acp_tests::fake_agent", "--nocapture"])
                            .env("RIMHUB_FAKE_ACP", json!({ "sleep": true }).to_string())
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .spawn()
                            .unwrap();
                        std::fs::write(scn["pids"].as_str().unwrap(), child.id().to_string())
                            .unwrap();
                        // Never waited for: it lives until the tree is killed.
                        std::mem::forget(child);
                        // Ignores a cancel, like an adapter that leaves its shell running.
                        for line in lines.by_ref() {
                            log(&line.unwrap());
                        }
                        return;
                    }
                    _ => {
                        update(json!({ "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "You asked: " } }));
                        update(json!({ "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": asked } }));
                        update(json!({ "sessionUpdate": "tool_call", "toolCallId": "c1",
                            "title": "list_mods", "kind": "other", "rawInput": {} }));
                        update(
                            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1",
                            "status": "completed" }),
                        );
                    }
                }
                reply(&id, json!({ "stopReason": "end_turn" }));
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers

struct Rigging {
    dir: PathBuf,
}

impl Rigging {
    fn new(tag: &str) -> Rigging {
        let dir = std::env::temp_dir().join(format!("rimhub-acp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("assistant").join("scratch")).unwrap();
        Rigging { dir }
    }

    fn scratch(&self) -> PathBuf {
        self.dir.join("assistant").join("scratch")
    }

    fn log(&self) -> PathBuf {
        self.dir.join("agent.log")
    }

    fn launch(&self, mut scn: Value) -> Launch {
        scn["log"] = json!(self.log().to_string_lossy());
        scn["pids"] = json!(self.dir.join("pids.txt").to_string_lossy());
        Launch {
            program: std::env::current_exe().unwrap(),
            args: ["--exact", "assistant::acp_tests::fake_agent", "--nocapture"]
                .map(String::from)
                .to_vec(),
            env: vec![("RIMHUB_FAKE_ACP".into(), scn.to_string())],
        }
    }

    fn config(&self, backend: Backend, scn: Value) -> Config {
        Config {
            backend,
            launch: self.launch(scn),
            scratch: self.scratch(),
            mcp: Some(McpLaunch {
                command: "rimhub-bridge-made-up".into(),
                port: 4242,
                token: "tok-made-up-secret".into(),
            }),
            tools: vec!["list_mods".into()],
        }
    }

    /// The messages the agent received (and the answers it got to its own requests).
    fn seen(&self) -> Vec<Value> {
        std::fs::read_to_string(self.log())
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn methods(&self) -> Vec<String> {
        self.seen()
            .iter()
            .filter_map(|m| m["method"].as_str().map(str::to_owned))
            .collect()
    }
}

impl Drop for Rigging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(cfg: Config) -> (Session, Receiver<Out>) {
    let (tx, rx) = channel();
    let session = Session::start(cfg, move |out| {
        let _ = tx.send(out);
    });
    (session, rx)
}

/// Everything up to and including the first message `until` accepts.
fn until(rx: &Receiver<Out>, until: impl Fn(&Out) -> bool) -> Vec<Out> {
    let end = Instant::now() + WAIT;
    let mut got = Vec::new();
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(out) => {
                let last = until(&out);
                got.push(out);
                if last {
                    return got;
                }
            }
            Err(_) => break,
        }
    }
    panic!("the session didn't get there: {got:?}");
}

fn turn_or_closed(o: &Out) -> bool {
    matches!(o, Out::Turn(_) | Out::Closed(_))
}

fn closed(rx: &Receiver<Out>) -> Option<AcpError> {
    match until(rx, |o| matches!(o, Out::Closed(_))).pop() {
        Some(Out::Closed(e)) => e,
        _ => unreachable!(),
    }
}

fn alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .is_ok_and(|s| s.success())
    }
}

fn gone_soon(pid: u32) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn wait_for_file(path: &Path) -> String {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        if let Ok(t) = std::fs::read_to_string(path)
            && !t.is_empty()
        {
            return t;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{} never appeared", path.display());
}

// ---------------------------------------------------------------------------------------------
// Fences

#[test]
fn the_safe_mode_is_set_right_after_the_session_is_made() {
    let r = Rigging::new("handshake");
    // A stale file from the last session must not survive into this one.
    std::fs::write(r.scratch().join("stale.txt"), "old").unwrap();
    let scn = json!({ "modes": ["auto", "default", "plan"] });
    let (session, rx) = start(r.config(Backend::ClaudeCode, scn));
    session.prompt("hi there".into());
    let got = until(&rx, turn_or_closed);
    assert!(got.contains(&Out::Ready), "{got:?}");
    assert!(got.contains(&Out::Said("You asked: ".into())), "{got:?}");
    assert!(got.contains(&Out::Said("hi there".into())), "{got:?}");
    assert!(
        got.iter()
            .any(|o| matches!(o, Out::Tool { id, name, .. } if id == "c1" && name == "list_mods"))
    );
    assert!(got.contains(&Out::ToolDone {
        id: "c1".into(),
        ok: true,
        note: String::new()
    }));
    assert_eq!(got.last(), Some(&Out::Turn(Ok("end_turn".into()))));

    let methods = r.methods();
    assert_eq!(
        methods,
        [
            "initialize",
            "session/new",
            "session/set_mode",
            "session/prompt"
        ],
        "the mode is set before anything is asked"
    );
    let seen = r.seen();
    let init = &seen[0]["params"];
    assert_eq!(init["protocolVersion"], 1);
    assert_eq!(init["clientCapabilities"]["fs"]["readTextFile"], false);
    assert_eq!(init["clientCapabilities"]["fs"]["writeTextFile"], false);
    assert_eq!(init["clientCapabilities"]["terminal"], false);
    let new = &seen[1]["params"];
    assert_eq!(new["cwd"], r.scratch().to_string_lossy().as_ref());
    assert!(
        !r.scratch().join("stale.txt").exists(),
        "recreated per session"
    );
    // The MCP server goes as a stdio command, the token in the environment only.
    let server = &new["mcpServers"][0];
    assert_eq!(server["name"], "rimhub");
    assert_eq!(server["command"], "rimhub-bridge-made-up");
    assert_eq!(server["args"], json!(["--mcp-bridge", "4242"]));
    assert_eq!(
        server["env"],
        json!([{ "name": "RIMHUB_MCP_TOKEN", "value": "tok-made-up-secret" }])
    );
    assert!(!server["args"].to_string().contains("tok-made-up"));
    assert_eq!(seen[2]["params"]["modeId"], "default");
}

#[test]
fn codex_is_put_in_read_only() {
    let r = Rigging::new("codex");
    let scn = json!({ "modes": ["agent", "read-only", "agent-full-access"] });
    let (session, rx) = start(r.config(Backend::Codex, scn));
    session.prompt("q".into());
    until(&rx, turn_or_closed);
    let set = r
        .seen()
        .into_iter()
        .find(|m| m["method"] == "session/set_mode")
        .unwrap();
    assert_eq!(set["params"]["modeId"], "read-only");
}

#[test]
fn an_agent_with_no_safe_mode_is_refused_and_never_asked() {
    let r = Rigging::new("nomode");
    let scn = json!({ "modes": ["auto", "bypassPermissions"] });
    let (session, rx) = start(r.config(Backend::ClaudeCode, scn));
    session.prompt("do things".into());
    let got = until(&rx, turn_or_closed);
    assert!(!got.contains(&Out::Ready));
    assert_eq!(got.last(), Some(&Out::Closed(Some(AcpError::NoSafeMode))));
    assert!(!r.methods().contains(&"session/prompt".to_owned()));
    let said = AcpError::NoSafeMode.say(Backend::ClaudeCode);
    assert!(
        said.contains("Claude Code") && said.contains("won't use it"),
        "{said}"
    );
}

#[test]
fn a_refused_mode_switch_refuses_the_agent_too() {
    let r = Rigging::new("modefail");
    let scn = json!({ "modes": ["default"], "set_mode_error": true });
    let (session, rx) = start(r.config(Backend::ClaudeCode, scn));
    session.prompt("do things".into());
    let got = until(&rx, turn_or_closed);
    assert!(!got.contains(&Out::Ready));
    assert_eq!(got.last(), Some(&Out::Closed(Some(AcpError::ModeFailed))));
    assert!(!r.methods().contains(&"session/prompt".to_owned()));
}

#[test]
fn another_protocol_version_gets_a_clear_message() {
    let r = Rigging::new("version");
    let scn = json!({ "modes": ["default"], "protocol": 2 });
    let (session, rx) = start(r.config(Backend::ClaudeCode, scn));
    session.prompt("q".into());
    let got = until(&rx, turn_or_closed);
    assert_eq!(got.last(), Some(&Out::Closed(Some(AcpError::Version(2)))));
    assert_eq!(r.methods(), ["initialize"]);
    let said = AcpError::Version(2).say(Backend::Codex);
    assert!(
        said.contains("version 2") && said.contains("version 1"),
        "{said}"
    );
}

#[test]
fn a_cli_that_is_not_signed_in_says_so() {
    let r = Rigging::new("login");
    let scn = json!({ "modes": ["default"], "login": true });
    let (session, rx) = start(r.config(Backend::ClaudeCode, scn));
    session.prompt("q".into());
    let got = until(&rx, turn_or_closed);
    assert_eq!(got.last(), Some(&Out::Closed(Some(AcpError::Login))));
}

#[test]
fn only_rimhubs_own_tools_are_allowed_and_everything_else_is_refused() {
    let r = Rigging::new("perms");
    let scn = json!({ "modes": ["default"], "prompt": "perms" });
    let (session, rx) = start(r.config(Backend::ClaudeCode, scn));
    session.prompt("go".into());
    let got = until(&rx, turn_or_closed);
    assert_eq!(got.last(), Some(&Out::Turn(Ok("end_turn".into()))));

    let seen = r.seen();
    let answer = |id: u64| {
        seen.iter()
            .find(|m| m["id"] == id && m.get("method").is_none())
            .unwrap_or_else(|| panic!("no answer to {id}: {seen:?}"))
            .clone()
    };
    let picked = |id: u64| answer(id)["result"]["outcome"]["optionId"].clone();
    assert_eq!(picked(100), "reject", "a shell command");
    assert_eq!(picked(101), "allow", "RimHub's own tool, once");
    assert_eq!(picked(102), "reject", "a file edit");
    assert_eq!(picked(103), "reject", "a Read whose path carries our names");
    assert_eq!(picked(104), "reject", "a tool of another server");
    assert_eq!(
        picked(105),
        "reject",
        "a rimhub server from the player's own settings"
    );
    for id in [110, 111, 112] {
        assert_eq!(
            answer(id)["error"]["code"],
            -32601,
            "fs/* and terminal/* are refused"
        );
    }

    // Each refusal is shown, with what it tried; ours is not.
    let blocked: Vec<String> = got
        .iter()
        .filter_map(|o| match o {
            Out::Blocked(w) => Some(w.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(blocked.len(), 8, "{blocked:?}");
    assert!(blocked[0].starts_with("Bash") && blocked[0].contains("rm -rf everything"));
    assert!(blocked[1].contains("Write") && blocked[1].contains("hello.txt"));
    assert!(blocked[2].starts_with("Read"));
    assert!(blocked[6].contains("fs/read_text_file") && blocked[6].contains("secret.txt"));
}

#[test]
fn what_is_ours_is_decided_on_structured_fields_only() {
    let tools = vec!["list_mods".to_owned(), "read_mod_file".to_owned()];
    let none = std::collections::HashMap::new();
    let claude = |kind: &str, tool: &str, server: &str, source: &str| {
        json!({ "toolCall": { "toolCallId": "toolu_1", "title": tool, "kind": kind,
            "_meta": { "claudeCode": { "toolName": tool,
                "mcpServer": { "name": server, "source": source } } } } })
    };
    let ours = |p: &Value| acp::is_ours(Backend::ClaudeCode, p, &none, &tools);
    assert!(ours(&claude(
        "other",
        "mcp__rimhub__list_mods",
        "rimhub",
        "dynamic"
    )));
    assert!(ours(&claude(
        "other",
        "mcp__rimhub__read_mod_file",
        "rimhub",
        "dynamic"
    )));
    // Each field matters.
    assert!(!ours(&claude(
        "execute",
        "mcp__rimhub__list_mods",
        "rimhub",
        "dynamic"
    )));
    assert!(!ours(&claude(
        "read",
        "mcp__rimhub__list_mods",
        "rimhub",
        "dynamic"
    )));
    assert!(!ours(&claude(
        "other",
        "mcp__rimhub__list_mods",
        "rimhub",
        "user"
    )));
    assert!(!ours(&claude(
        "other",
        "mcp__rimhub__list_mods",
        "other",
        "dynamic"
    )));
    assert!(!ours(&claude(
        "other",
        "mcp__other__list_mods",
        "rimhub",
        "dynamic"
    )));
    assert!(!ours(&claude(
        "other",
        "mcp__rimhub__delete_all",
        "rimhub",
        "dynamic"
    )));
    assert!(!ours(&claude("other", "list_mods", "rimhub", "dynamic")));
    // Words in a title or a path never count: a crafted Read, as the adapter would word it.
    let crafted = json!({ "toolCall": { "toolCallId": "toolu_2", "kind": "read",
        "title": "Read C:/x/rimhub/mcp__rimhub__list_mods",
        "rawInput": { "file_path": "C:/x/rimhub/mcp__rimhub__list_mods" } } });
    assert!(!ours(&crafted));
    let titled = json!({ "toolCall": { "kind": "other", "title": "mcp__rimhub__list_mods" } });
    assert!(!ours(&titled), "no metadata, no yes");

    // Codex: the request names nothing; the tool_call before it does.
    let mut calls = std::collections::HashMap::new();
    let call = |server: &str, tool: &str| acp::Call {
        server: server.into(),
        tool: tool.into(),
        title: String::new(),
    };
    calls.insert("exec-1".to_owned(), call("rimhub", "list_mods"));
    calls.insert("exec-2".to_owned(), call("elsewhere", "list_mods"));
    calls.insert("exec-3".to_owned(), call("rimhub", "delete_all"));
    let codex = |id: &str, approval: bool| {
        let mut p = json!({ "sessionId": "s", "toolCall": { "toolCallId": id,
            "kind": "execute", "status": "pending" } });
        if approval {
            p["_meta"] = json!({ "is_mcp_tool_approval": true });
        }
        p
    };
    let ok = |p: &Value| acp::is_ours(Backend::Codex, p, &calls, &tools);
    assert!(ok(&codex("exec-1", true)));
    assert!(!ok(&codex("exec-1", false)));
    assert!(!ok(&codex("exec-2", true)));
    assert!(!ok(&codex("exec-3", true)));
    assert!(!ok(&codex("exec-unknown", true)));
    // A Claude-shaped request is not Codex's, and the other way round.
    assert!(!acp::is_ours(
        Backend::Codex,
        &claude("other", "mcp__rimhub__list_mods", "rimhub", "dynamic"),
        &calls,
        &tools
    ));
    assert!(!acp::is_ours(
        Backend::ClaudeCode,
        &codex("exec-1", true),
        &calls,
        &tools
    ));
    // Gemini CLI: nothing until its payloads are known.
    assert!(!acp::is_ours(
        Backend::Gemini,
        &claude("other", "mcp__rimhub__list_mods", "rimhub", "dynamic"),
        &calls,
        &tools
    ));
    assert!(!acp::is_ours(
        Backend::Gemini,
        &codex("exec-1", true),
        &calls,
        &tools
    ));
}

#[test]
fn codex_requests_are_matched_to_their_tool_call() {
    let r = Rigging::new("codexperms");
    let scn = json!({ "modes": ["read-only"], "prompt": "codex_perms" });
    let (session, rx) = start(r.config(Backend::Codex, scn));
    session.prompt("go".into());
    let got = until(&rx, turn_or_closed);
    assert_eq!(got.last(), Some(&Out::Turn(Ok("end_turn".into()))));
    let seen = r.seen();
    let picked = |id: u64| {
        seen.iter()
            .find(|m| m["id"] == id && m.get("method").is_none())
            .unwrap()["result"]["outcome"]["optionId"]
            .clone()
    };
    assert_eq!(picked(200), "allow_once", "RimHub's own tool");
    assert_eq!(picked(201), "cancel", "another server's tool");
    assert_eq!(picked(202), "cancel", "a tool RimHub doesn't have");
    assert_eq!(
        picked(203),
        "cancel",
        "a request with no tool call before it"
    );
    assert_eq!(picked(204), "cancel", "not marked as an MCP approval");
    let blocked: Vec<&Out> = got
        .iter()
        .filter(|o| matches!(o, Out::Blocked(_)))
        .collect();
    assert_eq!(blocked.len(), 4);
    // What Codex's request lacks, the recorded call supplies.
    assert!(
        matches!(blocked[0], Out::Blocked(w) if w == "elsewhere: list_mods"),
        "{blocked:?}"
    );
}

#[test]
fn gemini_gets_no_yes_for_anything() {
    let r = Rigging::new("gemini");
    let scn = json!({ "modes": ["default"], "prompt": "perms" });
    let (session, rx) = start(r.config(Backend::Gemini, scn));
    session.prompt("go".into());
    let got = until(&rx, turn_or_closed);
    let blocked = got.iter().filter(|o| matches!(o, Out::Blocked(_))).count();
    assert_eq!(
        blocked, 9,
        "all six permission requests and three client calls"
    );
}

#[test]
fn leaving_the_safe_mode_ends_the_session_and_kills_the_tree() {
    for how in ["config", "mode_update"] {
        let r = Rigging::new(&format!("drift-{how}"));
        let scn = json!({ "modes": ["default"], "prompt": "drift", "safe": "default",
            "drift_with": how });
        let (session, rx) = start(r.config(Backend::ClaudeCode, scn));
        session.prompt("go".into());
        let agent = loop {
            let pid = session.pid();
            if pid != 0 {
                break pid;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let got = until(&rx, |o| matches!(o, Out::Closed(_)));
        assert_eq!(
            got.last(),
            Some(&Out::Closed(Some(AcpError::Drift))),
            "{how}"
        );
        assert!(
            got.contains(&Out::Said("still fine".into())),
            "the safe mode again is no drift"
        );
        assert!(gone_soon(agent), "the agent is killed ({how})");
    }
}

#[test]
fn a_turns_streamed_text_is_capped() {
    let r = Rigging::new("flood");
    let scn = json!({ "modes": ["default"], "prompt": "flood" });
    let (session, rx) = start(r.config(Backend::ClaudeCode, scn));
    session.prompt("go".into());
    let got = until(&rx, turn_or_closed);
    let said: Vec<usize> = got
        .iter()
        .filter_map(|o| match o {
            Out::Said(t) => Some(t.len()),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [20_000, 20_000, 0],
        "two chunks, then one empty one that makes the cut show"
    );
}

#[test]
fn claude_code_is_started_without_user_settings_or_built_in_tools() {
    let r = Rigging::new("claudeopts");
    let (session, rx) = start(r.config(Backend::ClaudeCode, json!({ "modes": ["default"] })));
    session.prompt("q".into());
    until(&rx, turn_or_closed);
    let new = &r.seen()[1]["params"];
    let options = &new["_meta"]["claudeCode"]["options"];
    assert_eq!(options["settingSources"], json!([]));
    assert_eq!(options["tools"], json!([]));
    assert_eq!(options["strictMcpConfig"], true);
    for t in ["Bash", "Write", "Edit", "WebFetch"] {
        assert!(options["disallowedTools"].to_string().contains(t), "{t}");
    }
    assert_eq!(new["mcpServers"][0]["name"], "rimhub");

    let r = Rigging::new("codexopts");
    let (session, rx) = start(r.config(Backend::Codex, json!({ "modes": ["read-only"] })));
    session.prompt("q".into());
    until(&rx, turn_or_closed);
    assert!(r.seen()[1]["params"].get("_meta").is_none());
}

#[test]
fn the_search_for_programs_skips_relative_folders() {
    assert_eq!(Found::on(std::ffi::OsStr::new("")), Found::default());
    assert_eq!(Found::on(std::ffi::OsStr::new(".")), Found::default());
    assert_eq!(
        Found::on(std::ffi::OsStr::new("target/debug")),
        Found::default()
    );
}

#[test]
fn a_cancel_kills_the_adapter_and_everything_it_started() {
    let r = Rigging::new("cancel");
    let scn = json!({ "modes": ["read-only"], "prompt": "hang" });
    let (session, rx) = start(r.config(Backend::Codex, scn));
    session.prompt("run something long".into());
    let child: u32 = wait_for_file(&r.dir.join("pids.txt"))
        .trim()
        .parse()
        .unwrap();
    let agent = session.pid();
    assert!(agent != 0 && alive(agent) && alive(child));

    session.close();
    assert_eq!(
        closed(&rx),
        None,
        "a close the window asked for isn't an error"
    );
    assert!(gone_soon(agent), "the adapter is gone");
    assert!(gone_soon(child), "and what it started");
    assert!(
        r.methods().contains(&"session/cancel".to_owned()),
        "the agent was told first: {:?}",
        r.methods()
    );
}

#[test]
fn dropping_a_session_and_the_apps_exit_kill_the_tree_too() {
    for exit in [false, true] {
        let r = Rigging::new(if exit { "exit" } else { "drop" });
        let scn = json!({ "modes": ["read-only"], "prompt": "hang" });
        let (session, rx) = start(r.config(Backend::Codex, scn));
        session.prompt("run something long".into());
        let child: u32 = wait_for_file(&r.dir.join("pids.txt"))
            .trim()
            .parse()
            .unwrap();
        let agent = session.pid();
        assert!(alive(agent) && alive(child));
        if exit {
            // Only this session: other tests run beside it.
            acp::shutdown(Some(&[agent]));
        } else {
            drop(session);
        }
        assert!(gone_soon(agent) && gone_soon(child), "exit={exit}");
        closed(&rx);
    }
}

#[test]
fn a_program_that_cannot_start_is_reported() {
    let r = Rigging::new("spawn");
    let mut cfg = r.config(Backend::Gemini, json!({}));
    cfg.launch.program = r.dir.join("no-such-program");
    let (session, rx) = start(cfg);
    session.prompt("q".into());
    let e = closed(&rx).unwrap();
    assert!(matches!(e, AcpError::Spawn(_)), "{e:?}");
}

#[test]
fn the_scratch_folder_is_only_ever_one_named_scratch() {
    let r = Rigging::new("guard");
    let other = r.dir.join("precious");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("keep.txt"), "x").unwrap();
    assert!(acp::prepare_scratch(&other).is_err());
    assert!(acp::prepare_scratch(Path::new("scratch")).is_err());
    assert!(other.join("keep.txt").exists());
    std::fs::write(r.scratch().join("a.txt"), "x").unwrap();
    acp::prepare_scratch(&r.scratch()).unwrap();
    assert!(r.scratch().is_dir() && !r.scratch().join("a.txt").exists());
}

// ---------------------------------------------------------------------------------------------
// Finding the CLIs

fn program(dir: &Path, name: &str) {
    #[cfg(windows)]
    std::fs::write(dir.join(format!("{name}.cmd")), "@echo off\r\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let at = dir.join(name);
        std::fs::write(&at, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn clis_are_offered_by_what_is_on_the_path() {
    let r = Rigging::new("path");
    let on = |names: &[&str]| {
        let dir = r.dir.join(names.join("-"));
        std::fs::create_dir_all(&dir).unwrap();
        for n in names {
            program(&dir, n);
        }
        Found::on(dir.as_os_str())
    };
    assert!(on(&[]).offered().is_empty());
    // The adapters need npx and the CLI's own login.
    assert_eq!(on(&["npx"]).offered(), []);
    assert_eq!(on(&["claude"]).offered(), []);
    assert_eq!(on(&["npx", "claude"]).offered(), [Backend::ClaudeCode]);
    assert_eq!(on(&["npx", "codex"]).offered(), [Backend::Codex]);
    // Gemini CLI runs by itself.
    assert_eq!(on(&["gemini"]).offered(), [Backend::Gemini]);
    let all = on(&["npx", "claude", "codex", "gemini"]);
    assert_eq!(
        all.offered(),
        [Backend::ClaudeCode, Backend::Codex, Backend::Gemini]
    );
    let claude = all.launch(Backend::ClaudeCode).unwrap();
    assert_eq!(
        claude.args,
        ["-y", "@agentclientprotocol/claude-agent-acp@0.101.0"]
    );
    let codex = all.launch(Backend::Codex).unwrap();
    assert_eq!(codex.args, ["-y", "@agentclientprotocol/codex-acp@2.14.0"]);
    assert_eq!(
        all.launch(Backend::Gemini).unwrap().args,
        ["--experimental-acp"]
    );
    assert!(all.launch(Backend::Ollama).is_none());
}

// ---------------------------------------------------------------------------------------------
// The window's side

fn chat_app(tag: &str, r: &Rigging, scn: Value, backend: Backend) -> crate::app::App {
    let (mut a, _dir) = app(tag);
    a.chat.net = true;
    a.settings.prefs.assistant.backend = Some(backend);
    a.chat.rig = Some(Rig {
        launch: r.launch(scn),
        scratch: r.scratch(),
    });
    a
}

fn settle(a: &mut crate::app::App) {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        chat::poll(a);
        if !a.chat.is_running() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "the turn did not finish: error {:?}, live {}, {} entries",
        a.chat.error,
        a.chat.acp_live(),
        a.chat.entries.len()
    );
}

#[test]
fn nothing_starts_before_consent_and_consent_is_per_backend() {
    let r = Rigging::new("consent");
    let mut a = chat_app(
        "acp-consent",
        &r,
        json!({ "modes": ["default"] }),
        Backend::ClaudeCode,
    );
    let err = a
        .apply(&Action::AssistantAsk {
            text: "hello".into(),
        })
        .unwrap_err();
    assert!(err.contains("allow"), "{err}");
    assert!(!a.chat.acp_live() && r.methods().is_empty());
    a.apply(&Action::AssistantConsent {
        backend: Backend::Codex,
        allow: true,
    })
    .unwrap();
    assert!(a.settings.prefs.assistant.allowed(Backend::Codex));
    assert!(
        !a.settings.prefs.assistant.allowed(Backend::ClaudeCode),
        "each CLI is asked about separately"
    );
    assert!(
        a.apply(&Action::AssistantAsk {
            text: "hello".into()
        })
        .is_err()
    );
    assert!(!a.chat.acp_live());
}

#[test]
fn a_cli_that_was_not_found_is_not_run() {
    let (mut a, _dir) = app("acp-notfound");
    a.chat.net = true;
    a.settings.prefs.assistant.backend = Some(Backend::Codex);
    a.settings.prefs.assistant.allow(Backend::Codex);
    let err = a
        .apply(&Action::AssistantAsk {
            text: "hello".into(),
        })
        .unwrap_err();
    assert!(
        err.contains("Codex") && err.contains("isn't set up"),
        "{err}"
    );
}

#[test]
fn a_question_runs_through_the_session_with_redaction_and_the_tool_server_only_while_live() {
    let r = Rigging::new("flow");
    let mut a = chat_app(
        "acp-flow",
        &r,
        json!({ "modes": ["auto", "default"] }),
        Backend::ClaudeCode,
    );
    a.apply(&Action::AssistantConsent {
        backend: Backend::ClaudeCode,
        allow: true,
    })
    .unwrap();
    assert!(
        a.chat.acp_port().is_none(),
        "no tool server before a question"
    );
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    assert!(user.len() > 2, "the test needs a user name to hide");
    a.apply(&Action::AssistantAsk {
        text: format!("what is in the folder of {user}?"),
    })
    .unwrap();
    assert!(a.chat.is_running());
    let port = a
        .chat
        .acp_port()
        .expect("the tool server runs with the session");
    settle(&mut a);

    // What the agent received never had the name; the transcript shows it.
    let prompt = r
        .seen()
        .into_iter()
        .find(|m| m["method"] == "session/prompt")
        .unwrap()["params"]["prompt"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !prompt.to_lowercase().contains(&user.to_lowercase()),
        "redacted before it left"
    );
    assert!(
        prompt.contains("Question:"),
        "the context went with the first question"
    );
    let said = a
        .chat
        .entries
        .iter()
        .find_map(|e| match e {
            Entry::Said { raw, shown, .. } => Some((raw.clone(), shown.clone())),
            _ => None,
        })
        .expect("streamed text reached the transcript");
    assert!(
        !said.0.to_lowercase().contains(&user.to_lowercase()),
        "raw stays redacted"
    );
    assert!(
        said.1.contains(&user),
        "restored for display only: {}",
        said.1
    );
    assert!(
        a.chat
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Tool { name, .. } if name == "list_mods"))
    );
    assert!(a.chat.error.is_none(), "{:?}", a.chat.error);

    // A second question goes to the same session, without the context again.
    a.apply(&Action::AssistantAsk {
        text: "and then?".into(),
    })
    .unwrap();
    settle(&mut a);
    let prompts: Vec<String> = r
        .seen()
        .into_iter()
        .filter(|m| m["method"] == "session/prompt")
        .map(|m| {
            m["params"]["prompt"][0]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(prompts.len(), 2);
    assert!(!prompts[1].contains("Question:") && prompts[1].contains("and then?"));
    assert_eq!(
        r.methods().iter().filter(|m| *m == "session/new").count(),
        1
    );

    // A new chat ends the session, and the tool server stops with it.
    a.apply(&Action::AssistantNew).unwrap();
    assert!(!a.chat.acp_live());
    let end = Instant::now() + Duration::from_secs(5);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < end, "the tool server is still listening");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn switching_the_backend_or_taking_consent_back_ends_the_session() {
    let r = Rigging::new("switch");
    let mut a = chat_app(
        "acp-switch",
        &r,
        json!({ "modes": ["default"] }),
        Backend::ClaudeCode,
    );
    a.settings.prefs.assistant.allow(Backend::ClaudeCode);
    for end in 0..2 {
        a.apply(&Action::AssistantAsk {
            text: "hello".into(),
        })
        .unwrap();
        settle(&mut a);
        assert!(
            a.chat.acp_live(),
            "case {end}: {:?} {:?}",
            a.chat.error,
            a.chat.entries
        );
        match end {
            0 => a
                .apply(&Action::AssistantUse {
                    backend: Backend::Ollama,
                })
                .unwrap(),
            _ => a
                .apply(&Action::AssistantConsent {
                    backend: Backend::ClaudeCode,
                    allow: false,
                })
                .unwrap(),
        };
        assert!(!a.chat.acp_live(), "ended by case {end}");
        a.settings.prefs.assistant.backend = Some(Backend::ClaudeCode);
        a.settings.prefs.assistant.allow(Backend::ClaudeCode);
    }
}

#[test]
fn stopping_a_question_kills_the_adapters_whole_tree() {
    let r = Rigging::new("stop");
    let mut a = chat_app(
        "acp-stop",
        &r,
        json!({ "modes": ["read-only"], "prompt": "hang" }),
        Backend::Codex,
    );
    a.settings.prefs.assistant.allow(Backend::Codex);
    a.apply(&Action::AssistantAsk { text: "run".into() })
        .unwrap();
    let child: u32 = wait_for_file(&r.dir.join("pids.txt"))
        .trim()
        .parse()
        .unwrap();
    assert!(alive(child));
    a.apply(&Action::AssistantStop).unwrap();
    assert!(!a.chat.acp_live() && !a.chat.is_running());
    assert!(gone_soon(child), "what the adapter started is gone");
}

#[test]
fn a_refused_agent_shows_why_in_the_panel_and_runs_nothing() {
    let r = Rigging::new("refused");
    let mut a = chat_app(
        "acp-refused",
        &r,
        json!({ "modes": ["auto", "bypassPermissions"] }),
        Backend::ClaudeCode,
    );
    a.settings.prefs.assistant.allow(Backend::ClaudeCode);
    a.apply(&Action::AssistantAsk {
        text: "hello".into(),
    })
    .unwrap();
    settle(&mut a);
    let why = format!("{:?}", a.chat.error);
    assert!(why.contains("won't use it"), "{why}");
    assert!(!a.chat.acp_live());
    assert!(!r.methods().contains(&"session/prompt".to_owned()));
}

#[test]
fn blocked_requests_appear_in_the_transcript() {
    let r = Rigging::new("blocked");
    let mut a = chat_app(
        "acp-blocked",
        &r,
        json!({ "modes": ["default"], "prompt": "perms" }),
        Backend::ClaudeCode,
    );
    a.settings.prefs.assistant.allow(Backend::ClaudeCode);
    a.apply(&Action::AssistantAsk { text: "go".into() })
        .unwrap();
    settle(&mut a);
    let notes: Vec<&String> = a
        .chat
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Note(n) if n.starts_with("Blocked: ") => Some(n),
            _ => None,
        })
        .collect();
    assert_eq!(notes.len(), 8, "{notes:?}");
    assert!(notes[0].contains("rm -rf everything"));
}

#[test]
fn a_passive_review_works_through_a_coding_cli() {
    let r = Rigging::new("review");
    let mut a = chat_app(
        "acp-review",
        &r,
        json!({ "modes": ["default"] }),
        Backend::ClaudeCode,
    );
    a.settings.prefs.assistant.allow(Backend::ClaudeCode);
    chat::review::on_read(
        &mut a,
        chat::review::Reason::Now,
        Ok(vec![chat::review::Found {
            print: "made-up-print".into(),
            head: "Could not resolve reference to a made-up def".into(),
            count: 3,
            mods: vec![],
        }]),
    );
    assert!(a.chat.review.is_busy(), "{}", a.chat.review.last);
    settle(&mut a);
    assert!(a.chat.error.is_none(), "{:?}", a.chat.error);
    assert!(
        r.methods().contains(&"session/prompt".to_owned()),
        "the review went to the agent"
    );
    assert!(a.chat.entries.iter().any(|e| matches!(e, Entry::Review(_))));
}
