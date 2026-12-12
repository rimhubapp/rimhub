//! A7: RimHub's assistant tools as an MCP server (JSON-RPC 2.0 over the streamable HTTP
//! transport's plain-POST form), for ACP agents (A6).
//!
//! Off until the ACP backend calls [`start`]; it listens on `127.0.0.1` only, on a random port.
//! Every request must come from a loopback peer, carry a `Host` (and, if sent, `Origin`) that
//! names this loopback address (so a web page can't reach it by DNS rebinding), and carry the
//! session's random bearer token. Requests and answers are bounded in size, time and number.
//!
//! The tools are not run here: [`Dispatch`] hands each call to the window's thread (`App` lives
//! there), which answers with the usual [`Outcome`]; a file job then runs on the connection's
//! own thread. Every result passes through [`tools::result_for_model`]. A `propose_*` call only
//! makes a card. No async runtime: one accept thread, and a thread per connection up to
//! [`MAX_CONNECTIONS`].
//!
//! [`run_bridge`] is the `rimhub --mcp-bridge <port>` relay for agents that can
//! only spawn a stdio server: it forwards each stdin line to the HTTP server and prints the
//! answer.

use std::io::{self, BufRead, Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::redact::Redactor;
use super::skills;
use super::tools::{self, Kind, Outcome};

/// Protocol versions served, newest first. The client's is echoed if it is one of these.
pub const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
/// A request body may be this long.
pub const MAX_BODY: usize = 256 * 1024;
const MAX_HEAD: usize = 16 * 1024;
/// Requests handled at once; more are answered 503.
pub const MAX_CONNECTIONS: usize = 8;
/// Reading a request, and waiting for the window to run a tool.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// A whole request, head and body, must arrive within this.
const REQUEST_DEADLINE: Duration = Duration::from_secs(30);
const MAX_ANSWER: usize = 4 * 1024 * 1024;

/// Asks the window's thread to run a tool (see `chat::mcp_dispatch`).
/// The `Instant` is when the caller gives up: the window drops a call that is run after it.
pub type Dispatch =
    Arc<dyn Fn(String, Value, Instant) -> Receiver<Result<Outcome, String>> + Send + Sync>;

struct Shared {
    token: String,
    port: u16,
    dispatch: Dispatch,
    redactor: Arc<Mutex<Redactor>>,
    busy: AtomicUsize,
    stop: AtomicBool,
}

/// A running server. Stops when dropped.
pub struct Handle {
    shared: Arc<Shared>,
}

impl Handle {
    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// The bearer token. Hand it to the agent's process, never to the model.
    pub fn token(&self) -> &str {
        &self.shared.token
    }

    pub fn stop(&self) {
        if !self.shared.stop.swap(true, Ordering::SeqCst) {
            // Wake the blocked accept.
            let _ = TcpStream::connect(("127.0.0.1", self.shared.port));
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts the server on a random loopback port. The redactor is the chat's own, shared: what a
/// tool result hides here is put back for the screen by the same table.
pub fn start(dispatch: Dispatch, redactor: Arc<Mutex<Redactor>>) -> io::Result<Handle> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| io::Error::other(e.to_string()))?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let shared = Arc::new(Shared {
        token,
        port,
        dispatch,
        redactor,
        busy: AtomicUsize::new(0),
        stop: AtomicBool::new(false),
    });
    let s = shared.clone();
    std::thread::Builder::new()
        .name("rimhub-mcp".into())
        .spawn(move || accept_loop(listener, s))?;
    Ok(Handle { shared })
}

struct Slot(Arc<Shared>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.busy.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(mut stream) = stream else { continue };
        if shared.busy.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            shared.busy.fetch_sub(1, Ordering::SeqCst);
            let _ = reply(&mut stream, 503, "Service Unavailable", "");
            continue;
        }
        let s = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("rimhub-mcp-conn".into())
            .spawn(move || {
                // Frees the slot even if a job panics.
                let _slot = Slot(s.clone());
                serve(stream, &s);
            });
        if spawned.is_err() {
            shared.busy.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

fn reply(out: &mut TcpStream, code: u16, reason: &str, body: &str) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    out.write_all(head.as_bytes())?;
    out.write_all(body.as_bytes())?;
    out.flush()
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Why a request wasn't read.
enum Bad {
    Status(u16, &'static str),
    Closed,
}

/// Reads some bytes before `deadline`.
fn read_some(stream: &mut TcpStream, chunk: &mut [u8], deadline: Instant) -> Result<usize, Bad> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Bad::Status(408, "Request Timeout"));
    }
    let _ = stream.set_read_timeout(Some(left.min(READ_TIMEOUT)));
    match stream.read(chunk) {
        Ok(0) | Err(_) => Err(Bad::Closed),
        Ok(n) => Ok(n),
    }
}

/// The request line and headers, the body bytes that came with them, and the body's length.
fn read_head(stream: &mut TcpStream, deadline: Instant) -> Result<(Request, Vec<u8>, usize), Bad> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err(Bad::Status(431, "Request Header Fields Too Large"));
        }
        let n = read_some(stream, &mut chunk, deadline)?;
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = std::str::from_utf8(&buf[..end]).map_err(|_| Bad::Status(400, "Bad Request"))?;
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let (method, path) = (
        parts.next().unwrap_or("").to_owned(),
        parts.next().unwrap_or("").to_owned(),
    );
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    let req = Request {
        method,
        path,
        headers,
        body: Vec::new(),
    };
    if req.header("transfer-encoding").is_some() {
        return Err(Bad::Status(411, "Length Required"));
    }
    let lengths = req
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .count();
    if lengths > 1 {
        return Err(Bad::Status(400, "Bad Request"));
    }
    let len = match req.header("content-length") {
        None => 0,
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| Bad::Status(400, "Bad Request"))?,
    };
    if len > MAX_BODY {
        return Err(Bad::Status(413, "Payload Too Large"));
    }
    let rest = buf[end + 4..].to_vec();
    Ok((req, rest, len))
}

fn read_body(
    stream: &mut TcpStream,
    mut body: Vec<u8>,
    len: usize,
    deadline: Instant,
) -> Result<Vec<u8>, Bad> {
    let mut chunk = [0u8; 4096];
    body.truncate(len);
    while body.len() < len {
        let n = read_some(stream, &mut chunk, deadline)?;
        body.extend_from_slice(&chunk[..n.min(len - body.len())]);
    }
    Ok(body)
}

/// `host:port` or `[::1]:port`, down to the host.
fn host_of(authority: &str) -> &str {
    match authority.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or(rest, |(h, _)| h),
        None => authority.rsplit_once(':').map_or(authority, |(h, _)| h),
    }
}

fn is_local_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

/// A `Host` that names this server: a loopback name and our port.
fn host_ok(host: &str, port: u16) -> bool {
    host.rsplit_once(':')
        .is_some_and(|(_, p)| p.parse() == Ok(port))
        && is_local_host(host_of(host))
}

/// An `Origin` that is this server's own address (a loopback name and our port).
fn origin_ok(origin: &str, port: u16) -> bool {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    rest.is_some_and(|r| host_ok(r.split('/').next().unwrap_or(""), port))
}

/// Compares in time that depends only on the length.
pub fn same_token(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn serve(mut stream: TcpStream, shared: &Shared) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
    let peer_ok = stream.peer_addr().is_ok_and(|a| match a.ip() {
        IpAddr::V4(v) => v.is_loopback(),
        IpAddr::V6(v) => v.is_loopback(),
    });
    if !peer_ok {
        let _ = reply(&mut stream, 403, "Forbidden", "");
        return;
    }
    let deadline = Instant::now() + REQUEST_DEADLINE;
    let (mut req, rest, len) = match read_head(&mut stream, deadline) {
        Ok(r) => r,
        Err(Bad::Status(code, why)) => {
            let _ = reply(&mut stream, code, why, "");
            return;
        }
        Err(Bad::Closed) => return,
    };
    // Who is asking is settled before the body is read.
    if let Err((code, why)) = check(&req, shared) {
        let _ = reply(&mut stream, code, why, "");
        return;
    }
    req.body = match read_body(&mut stream, rest, len, deadline) {
        Ok(b) => b,
        Err(Bad::Status(code, why)) => {
            let _ = reply(&mut stream, code, why, "");
            return;
        }
        Err(Bad::Closed) => return,
    };
    let (code, why, body) = answer(&req, shared);
    let _ = reply(&mut stream, code, why, &body);
    let _ = stream.shutdown(Shutdown::Both);
}

type Refusal = (u16, &'static str);

/// Everything that can be decided from the head: Host, Origin, token, path and method.
fn check(req: &Request, shared: &Shared) -> Result<(), Refusal> {
    if shared.stop.load(Ordering::SeqCst) {
        return Err((503, "Service Unavailable"));
    }
    if !req.header("host").is_some_and(|h| host_ok(h, shared.port)) {
        return Err((403, "Forbidden"));
    }
    if req
        .header("origin")
        .is_some_and(|o| !origin_ok(o, shared.port))
    {
        return Err((403, "Forbidden"));
    }
    let given = req
        .header("authorization")
        .and_then(|a| a.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map_or("", |(_, t)| t.trim());
    if !same_token(given, &shared.token) {
        return Err((401, "Unauthorized"));
    }
    if req.path != "/mcp" {
        return Err((404, "Not Found"));
    }
    if req.method != "POST" {
        return Err((405, "Method Not Allowed"));
    }
    if req
        .header("mcp-protocol-version")
        .is_some_and(|v| !VERSIONS.contains(&v))
    {
        return Err((400, "Bad Request"));
    }
    Ok(())
}

fn answer(req: &Request, shared: &Shared) -> (u16, &'static str, String) {
    let Ok(msg) = serde_json::from_slice::<Value>(&req.body) else {
        return (
            200,
            "OK",
            rpc_error(Value::Null, -32700, "Parse error").to_string(),
        );
    };
    match handle(&msg, shared) {
        Some(v) => (200, "OK", v.to_string()),
        None => (202, "Accepted", String::new()),
    }
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// One JSON-RPC message. None for a notification or a response, which get no answer.
fn handle(msg: &Value, shared: &Shared) -> Option<Value> {
    if !msg.is_object() {
        return Some(rpc_error(
            Value::Null,
            -32600,
            "Send one JSON-RPC message, not a batch",
        ));
    }
    let id = msg.get("id").cloned();
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return id.map(|id| rpc_error(id, -32600, "Invalid Request"));
    };
    let id = id?;
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    Some(match dispatch(method, &params, shared) {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, why)) => rpc_error(id, code, &why),
    })
}

type RpcResult = Result<Value, (i32, String)>;

fn dispatch(method: &str, params: &Value, shared: &Shared) -> RpcResult {
    match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "prompts": { "listChanged": false },
                },
                "serverInfo": { "name": "rimhub", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "RimHub's mod-list tools. Read tools return data; propose_* tools only put a card in RimHub's window for the player to approve.",
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_list() })),
        "tools/call" => call_tool(params, shared),
        "prompts/list" => Ok(json!({
            "prompts": skills::all()
                .iter()
                .filter(|s| s.name != "index")
                .map(|s| json!({ "name": s.name, "description": s.when }))
                .collect::<Vec<_>>()
        })),
        "prompts/get" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            match skills::get(name).filter(|s| s.name != "index") {
                Some(s) => Ok(json!({
                    "description": s.when,
                    "messages": [{ "role": "user", "content": { "type": "text", "text": s.body.trim() } }],
                })),
                None => Err((-32602, format!("No prompt is named {name:?}"))),
            }
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    }
}

/// The registry's tools (`never` Actions are not in it): the same list the built-in backend
/// offers.
pub fn tool_list() -> Vec<Value> {
    tools::list()
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.about,
                "inputSchema": t.schema,
                "annotations": { "readOnlyHint": t.kind == Kind::Read, "destructiveHint": false },
            })
        })
        .collect()
}

fn call_tool(params: &Value, shared: &Shared) -> RpcResult {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "`name` must be a tool's name".to_owned()))?;
    if !tools::list().iter().any(|t| t.name == name) {
        return Err((-32602, format!("Unknown tool: {name}")));
    }
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(a) if a.is_object() => a.clone(),
        Some(_) => return Err((-32602, "`arguments` must be an object".to_owned())),
    };
    let give_up = Instant::now() + CALL_TIMEOUT;
    let answer = (shared.dispatch)(name.to_owned(), args, give_up);
    let result = match answer.recv_timeout(CALL_TIMEOUT) {
        Ok(Ok(Outcome::Done(v))) => Ok(v),
        Ok(Ok(Outcome::Job(job))) => job.run(),
        Ok(Err(why)) => Err(why),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            Err("RimHub's window didn't answer in time".to_owned())
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err("RimHub's window closed".to_owned())
        }
    };
    let is_error = result.is_err();
    let given = {
        let mut r = shared.redactor.lock().unwrap_or_else(|e| e.into_inner());
        tools::result_for_model(&mut r, result)
    };
    Ok(json!({
        "content": [{ "type": "text", "text": given.to_string() }],
        "isError": is_error,
    }))
}

// ---------------------------------------------------------------------------------------------
// The stdio bridge

/// The environment variable that carries the token to the bridge (never argv, which other
/// programs can read).
pub const TOKEN_ENV: &str = "RIMHUB_MCP_TOKEN";
/// The bridge gives up after this many connection failures in a row.
const MAX_FAILURES: u32 = 5;

/// `--mcp-bridge <port>`, with the token in [`TOKEN_ENV`]: if the arguments ask for it,
/// relays and returns the exit code.
pub fn bridge_from_args() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let at = args.iter().position(|a| a == "--mcp-bridge")?;
    let Some(port) = args.get(at + 1).and_then(|p| p.parse::<u16>().ok()) else {
        eprintln!("usage: rimhub --mcp-bridge <port>   (the token is in {TOKEN_ENV})");
        return Some(2);
    };
    let token = std::env::var(TOKEN_ENV).unwrap_or_default();
    if token.trim().is_empty() {
        eprintln!("{TOKEN_ENV} is not set");
        return Some(2);
    }
    let stdin = io::stdin();
    let stdout = io::stdout();
    Some(
        match run_bridge(port, token.trim(), stdin.lock(), stdout.lock()) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
    )
}

/// Reads one JSON-RPC message a line from `input`, posts it to the server and writes the
/// answer as a line to `output`. Ends at the end of `input`.
pub fn run_bridge(
    port: u16,
    token: &str,
    mut input: impl BufRead,
    mut output: impl Write,
) -> io::Result<()> {
    let mut line = Vec::new();
    let mut failures = 0;
    loop {
        line.clear();
        let n = (&mut input)
            .take(MAX_BODY as u64 + 3)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(());
        }
        if line.trim_ascii_end().len() > MAX_BODY {
            // Drop the rest of the oversized line.
            while line.last() != Some(&b'\n') {
                line.clear();
                if (&mut input)
                    .take(MAX_BODY as u64)
                    .read_until(b'\n', &mut line)?
                    == 0
                {
                    break;
                }
            }
            let why = rpc_error(Value::Null, -32600, "Message too large");
            writeln!(output, "{why}")?;
            output.flush()?;
            continue;
        }
        let text = String::from_utf8_lossy(&line).trim().to_owned();
        if text.is_empty() {
            continue;
        }
        let id = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("id").cloned());
        match post(port, token, &text) {
            Ok((200, body)) if !body.is_empty() => {
                writeln!(output, "{}", body.replace(['\r', '\n'], " "))?;
            }
            Ok((200 | 202, _)) => {}
            Ok((code, _)) => {
                if let Some(id) = id {
                    let why = format!("RimHub refused the request (HTTP {code})");
                    writeln!(output, "{}", rpc_error(id, -32000, &why))?;
                }
            }
            Err(e) => {
                failures += 1;
                if let Some(id) = id {
                    let why = format!("RimHub isn't answering: {e}");
                    writeln!(output, "{}", rpc_error(id, -32000, &why))?;
                }
                output.flush()?;
                if failures >= MAX_FAILURES {
                    return Err(io::Error::other("RimHub's MCP server is gone"));
                }
                continue;
            }
        }
        failures = 0;
        output.flush()?;
    }
}

/// One POST to the server; the status and the body.
fn post(port: u16, token: &str, body: &str) -> io::Result<(u16, String)> {
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(CALL_TIMEOUT + READ_TIMEOUT))?;
    s.set_write_timeout(Some(READ_TIMEOUT))?;
    write!(
        s,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut raw = Vec::new();
    (&mut s).take(MAX_ANSWER as u64).read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let code = head
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| io::Error::other("not an HTTP answer"))?;
    Ok((code, body.to_owned()))
}
