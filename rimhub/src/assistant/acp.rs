//! A6: the ACP backend. RimHub speaks the Agent Client Protocol (JSON-RPC 2.0, one message a
//! line, over a child's stdio) to a coding CLI the player already has: Claude Code or Codex
//! through their `npx` adapters, or Gemini CLI. No async runtime: one worker thread per session
//! owns the child and the conversation, a reader thread turns its stdout into messages, and
//! the window hears of it through a callback ([`Out`]).
//!
//! These CLIs ignore `fs.writeTextFile: false` and `terminal: false`: A0 saw both edit files and
//! run commands on their own, in their default modes, without asking. So the fences are RimHub's
//! own, and each has a test against a fake agent (`acp_tests.rs`):
//!
//! 1. Right after `session/new`, `session/set_mode` puts the agent in a mode that asks before it
//!    acts. A mode not offered, or a refusal, and the backend is refused: it never runs in
//!    `auto` or `agent`.
//! 2. Every `session/request_permission` is rejected, except for RimHub's own MCP tools. Each
//!    rejection is reported ([`Out::Blocked`]).
//! 3. The client advertises no `fs` and no `terminal`; any `fs/*` or `terminal/*` request is
//!    refused.
//! 4. The agent's working folder is an empty folder of RimHub's own, made anew for each session.
//! 5. A cancel, a close and the app's exit send `session/cancel` and then kill the adapter's
//!    whole process tree (Codex leaves its shell child running).
//! 7. RimHub's MCP server is handed over as a stdio server (our own exe, `--mcp-bridge`), the
//!    token in the environment, never in the arguments.
//!
//! The consent line for Codex (6) and the redaction of what is sent and shown (8) live in
//! `chat.rs`, which owns the consent and the redactor.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::openai::Backend;
use crate::language::tr;
use crate::tr;

/// The name RimHub's MCP server goes by in `session/new`; a permission request is RimHub's own
/// only if it names this server.
pub const SERVER_NAME: &str = "rimhub";
/// The adapters, pinned to the versions A0 checked: `npx` would otherwise run whatever is
/// newest, with the player's login, on every start.
pub const CLAUDE_ADAPTER: &str = "@agentclientprotocol/claude-agent-acp@0.101.0";
pub const CODEX_ADAPTER: &str = "@agentclientprotocol/codex-acp@2.14.0";
/// The one ACP protocol version RimHub speaks.
pub const PROTOCOL: u64 = 1;
/// A message line is read up to here; a longer one is dropped.
const MAX_LINE: usize = 1024 * 1024;
/// `initialize` and `session/new` may take long: `npx` downloads the adapter on first use.
const HANDSHAKE: Duration = Duration::from_secs(180);
/// After `session/cancel`, how long the agent has before its process tree is killed.
const CANCEL_GRACE: Duration = Duration::from_millis(250);
const STEP: Duration = Duration::from_secs(30);
/// No word from the agent for this long during a question: the panel offers Stop.
pub const QUIET: Duration = Duration::from_secs(60);
/// A whole question may take this long.
pub const TURN_TIMEOUT: Duration = Duration::from_secs(600);
/// What "what it tried" shows of a command or path.
const MAX_WHAT: usize = 160;

// ---------------------------------------------------------------------------------------------
// Finding the CLIs

/// The programs found on `PATH`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub npx: Option<PathBuf>,
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub gemini: Option<PathBuf>,
}

impl Found {
    /// Looks on this process's `PATH`. Stats files: never call it on the window's thread.
    pub fn detect() -> Found {
        Found::on(&std::env::var_os("PATH").unwrap_or_default())
    }

    pub fn on(path: &OsStr) -> Found {
        Found {
            npx: find_on_path("npx", path),
            claude: find_on_path("claude", path),
            codex: find_on_path("codex", path),
            gemini: find_on_path("gemini", path),
        }
    }

    /// The CLI backends worth offering: the adapters need `npx` (they run on Node) and the CLI
    /// itself for its login; Gemini CLI runs by itself.
    pub fn offers(&self, backend: Backend) -> bool {
        match backend {
            Backend::ClaudeCode => self.npx.is_some() && self.claude.is_some(),
            Backend::Codex => self.npx.is_some() && self.codex.is_some(),
            Backend::Gemini => self.gemini.is_some(),
            _ => false,
        }
    }

    pub fn offered(&self) -> Vec<Backend> {
        Backend::CLIS
            .into_iter()
            .filter(|b| self.offers(*b))
            .collect()
    }

    /// How to start `backend`'s agent.
    pub fn launch(&self, backend: Backend) -> Option<Launch> {
        let npx = |package: &str| {
            Some(Launch {
                program: self.npx.clone()?,
                args: vec!["-y".to_owned(), package.to_owned()],
                env: Vec::new(),
            })
        };
        match backend {
            Backend::ClaudeCode => npx(CLAUDE_ADAPTER),
            Backend::Codex => npx(CODEX_ADAPTER),
            Backend::Gemini => Some(Launch {
                program: self.gemini.clone()?,
                args: vec!["--experimental-acp".to_owned()],
                env: Vec::new(),
            }),
            _ => None,
        }
    }
}

/// `name` as a program in one of `path`'s folders. On Windows only what can be started
/// (`.exe`, `.cmd`, `.bat`); elsewhere a file with an execute bit.
pub fn find_on_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    let exts: &[&str] = match cfg!(windows) {
        true => &[".exe", ".cmd", ".bat"],
        false => &[""],
    };
    for dir in std::env::split_paths(path) {
        // A relative entry (`.`, an empty one) would run whatever the current folder holds.
        if !dir.is_absolute() {
            continue;
        }
        for ext in exts {
            let at = dir.join(format!("{name}{ext}"));
            if at.is_file()
                && runnable(&at)
                && let Ok(real) = at.canonicalize()
            {
                return Some(plain(real));
            }
        }
    }
    None
}

/// Windows' `\\?\C:\...` form is hard on `cmd.exe`: give the ordinary drive path back.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

#[cfg(unix)]
fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runnable(_: &Path) -> bool {
    true
}

/// A program and its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Added to the environment the agent inherits.
    pub env: Vec<(String, String)>,
}

/// The modes that ask before they edit or run anything, best first. Anything else is never
/// used: Claude's `auto` and Codex's `agent` write and run commands without asking (A0).
pub fn safe_modes(backend: Backend) -> &'static [&'static str] {
    match backend {
        Backend::ClaudeCode => &["default"],
        Backend::Codex => &["read-only"],
        Backend::Gemini => &["default"],
        _ => &[],
    }
}

/// The first of `backend`'s safe modes that the agent's `session/new` answer offers.
pub fn pick_mode(backend: Backend, new: &Value) -> Option<&'static str> {
    let offered: Vec<&str> = new
        .pointer("/modes/availableModes")?
        .as_array()?
        .iter()
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .collect();
    safe_modes(backend)
        .iter()
        .copied()
        .find(|m| offered.contains(m))
}

// ---------------------------------------------------------------------------------------------
// What the session says to the window

#[derive(Clone, Debug, PartialEq)]
pub enum AcpError {
    /// The program couldn't be started.
    Spawn(String),
    /// The scratch folder couldn't be made.
    Scratch(String),
    /// The agent speaks another protocol version.
    Version(u64),
    /// The agent offers no mode that asks before it acts.
    NoSafeMode,
    /// The agent refused to switch to the safe mode.
    ModeFailed,
    /// The CLI isn't signed in.
    Login,
    /// The agent ended, or stopped answering.
    Died,
    /// No answer in time.
    Timeout,
    /// The agent answered with an error.
    Rpc(String),
    /// The agent left the safe mode on its own.
    Drift,
    /// The window ended the session (not shown).
    Ended,
}

impl AcpError {
    pub fn say(&self, backend: Backend) -> String {
        let name = tr(backend.label());
        match self {
            AcpError::Spawn(why) => tr!("Couldn't start {}: {}", name, why),
            AcpError::Scratch(why) => tr!("Couldn't make the assistant's working folder: {}", why),
            AcpError::Version(n) => tr!(
                "{} speaks ACP version {}, and RimHub speaks version {}. Update the adapter or RimHub.",
                name,
                n,
                PROTOCOL
            ),
            AcpError::NoSafeMode => tr!(
                "{} offers no mode that asks before it acts, so RimHub won't use it.",
                name
            ),
            AcpError::ModeFailed => tr!(
                "{} wouldn't switch to its safe mode, so RimHub won't use it.",
                name
            ),
            AcpError::Login => tr!(
                "{} isn't signed in. Run it once in a terminal to sign in, then try again.",
                name
            ),
            AcpError::Died => tr!("{} stopped unexpectedly", name),
            AcpError::Timeout => tr("The question took too long and was stopped").into(),
            AcpError::Rpc(why) => tr!("{} answered: {}", name, why),
            AcpError::Drift => tr!("{} left its safe mode, so RimHub ended the session.", name),
            AcpError::Ended => tr("Stopped").into(),
        }
    }
}

/// What a session reports, on its worker's thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// The handshake is done, the safe mode is on: prompts run now.
    Ready,
    /// More of the answer's text.
    Said(String),
    Tool {
        id: String,
        name: String,
        args: String,
    },
    ToolDone {
        id: String,
        ok: bool,
        note: String,
    },
    /// The agent asked for something RimHub doesn't allow, and was refused: what it tried.
    Blocked(String),
    /// No word from the agent for [`QUIET`].
    Quiet,
    /// A question ended: the agent's stop reason, or why it failed. The session goes on.
    Turn(Result<String, AcpError>),
    /// The session is over and the agent's process tree is gone.
    Closed(Option<AcpError>),
}

enum Cmd {
    Prompt(String),
    End,
}

/// RimHub's own MCP server, as the agent is told to start it.
#[derive(Clone)]
pub struct McpLaunch {
    /// Our own executable, which runs `--mcp-bridge <port>`.
    pub command: String,
    pub port: u16,
    pub token: String,
}

pub struct Config {
    pub backend: Backend,
    pub launch: Launch,
    /// The agent's working folder: emptied when the session starts. Its last part must be
    /// `scratch`.
    pub scratch: PathBuf,
    pub mcp: Option<McpLaunch>,
    /// The names of RimHub's own tools, as the MCP server lists them.
    pub tools: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// The session

/// Live sessions' process ids and doors, so the app's exit can end them all.
type Door = (u64, Arc<AtomicU32>, Sender<Cmd>);
static LIVE: Mutex<Vec<Door>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

/// A running agent. Dropping it ends it.
pub struct Session {
    cmds: Sender<Cmd>,
    pid: Arc<AtomicU32>,
}

impl Session {
    /// Starts the worker; returns at once. `sink` is called on the worker's thread.
    pub fn start(cfg: Config, sink: impl Fn(Out) + Send + 'static) -> Session {
        let (cmds, rx) = channel();
        let pid = Arc::new(AtomicU32::new(0));
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        live().push((id, pid.clone(), cmds.clone()));
        let cell = pid.clone();
        let spawned = std::thread::Builder::new()
            .name("rimhub-acp".into())
            .spawn(move || {
                let error = drive(&cfg, &rx, &cell, &sink);
                live().retain(|(i, ..)| *i != id);
                sink(Out::Closed(match error {
                    AcpError::Ended => None,
                    e => Some(e),
                }));
            });
        if spawned.is_err() {
            live().retain(|(i, ..)| *i != id);
        }
        Session { cmds, pid }
    }

    /// Asks a question. Runs once the session is ready.
    pub fn prompt(&self, text: String) -> bool {
        self.cmds.send(Cmd::Prompt(text)).is_ok()
    }

    /// The agent's process id while it lives (for tests).
    pub fn pid(&self) -> u32 {
        self.pid.load(Ordering::SeqCst)
    }

    /// Cancels, then kills the agent and all it started. Returns at once; if the worker is
    /// stuck (a full pipe), a watchdog kills the tree itself a moment later.
    pub fn close(&self) {
        end(&self.cmds, &self.pid);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

fn live() -> std::sync::MutexGuard<'static, Vec<Door>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

fn end(cmds: &Sender<Cmd>, pid: &Arc<AtomicU32>) {
    let _ = cmds.send(Cmd::End);
    let pid = pid.clone();
    let _ = std::thread::Builder::new()
        .name("rimhub-acp-watchdog".into())
        .spawn(move || {
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(100));
                if pid.load(Ordering::SeqCst) == 0 {
                    return;
                }
            }
            let at = pid.swap(0, Ordering::SeqCst);
            if at != 0 {
                kill_tree(at);
            }
        });
}

/// The app is exiting: end every session, and kill what is left of each within a moment.
pub fn shutdown_all() {
    shutdown(None);
}

/// Ends the sessions whose process ids are given (all of them for `None`).
pub fn shutdown(only: Option<&[u32]>) {
    let all: Vec<_> = live()
        .iter()
        .filter(|(_, p, _)| only.is_none_or(|ids| ids.contains(&p.load(Ordering::SeqCst))))
        .map(|(_, p, c)| (p.clone(), c.clone()))
        .collect();
    for (_, c) in &all {
        let _ = c.send(Cmd::End);
    }
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until && all.iter().any(|(p, _)| p.load(Ordering::SeqCst) != 0) {
        std::thread::sleep(Duration::from_millis(20));
    }
    for (p, _) in &all {
        let at = p.swap(0, Ordering::SeqCst);
        if at != 0 {
            kill_tree(at);
        }
    }
}

/// Kills `pid` and everything it started. No `unsafe`: Windows uses `taskkill /T`, elsewhere
/// the process group the agent was started in.
pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // By absolute path: a `taskkill.exe` in a folder we are run from isn't ours.
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let exe = Path::new(&root).join("System32").join("taskkill.exe");
        let _ = Command::new(exe)
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        for target in [format!("-{pid}"), pid.to_string()] {
            let _ = Command::new("kill")
                .args(["-KILL", "--", &target])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// Empties and recreates the scratch folder. Only a folder named `scratch` is ever emptied.
pub fn prepare_scratch(dir: &Path) -> std::io::Result<()> {
    if dir.file_name() != Some(OsStr::new("scratch")) || dir.components().count() < 3 {
        return Err(std::io::Error::other("not a scratch folder"));
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir)
}

// ---------------------------------------------------------------------------------------------
// The child

enum Line {
    Msg(Value),
    Eof,
}

/// The agent's process. Dropping it kills the tree, so every way out of a session ends it.
struct Proc {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Line>,
    pid: Arc<AtomicU32>,
    /// Closing it kills everything in it, even if RimHub itself dies first.
    #[cfg(windows)]
    job: Option<win32job::Job>,
}

/// A job object with kill-on-close that holds the child. A failure leaves `taskkill` to do it.
#[cfg(windows)]
fn job_for(child: &Child) -> Option<win32job::Job> {
    use std::os::windows::io::AsRawHandle;
    let mut info = win32job::ExtendedLimitInfo::new();
    info.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&info).ok()?;
    job.assign_process(child.as_raw_handle() as isize).ok()?;
    Some(job)
}

impl Proc {
    fn spawn(cfg: &Config, pid: &Arc<AtomicU32>) -> Result<Proc, AcpError> {
        let mut cmd = Command::new(&cfg.launch.program);
        cmd.args(&cfg.launch.args)
            .envs(cfg.launch.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&cfg.scratch)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        // Its own process group, so the whole tree can be signalled.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().map_err(|e| AcpError::Spawn(e.to_string()))?;
        #[cfg(windows)]
        let job = job_for(&child);
        pid.store(child.id(), Ordering::SeqCst);
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            kill_tree(child.id());
            pid.store(0, Ordering::SeqCst);
            return Err(AcpError::Spawn("no pipes".into()));
        };
        let (tx, lines) = sync_channel(64);
        std::thread::Builder::new()
            .name("rimhub-acp-read".into())
            .spawn(move || read_lines(stdout, tx))
            .map_err(|e| AcpError::Spawn(e.to_string()))?;
        Ok(Proc {
            child,
            stdin,
            lines,
            pid: pid.clone(),
            #[cfg(windows)]
            job,
        })
    }

    fn send(&mut self, v: &Value) -> Result<(), AcpError> {
        let mut text = v.to_string();
        text.push('\n');
        self.stdin
            .write_all(text.as_bytes())
            .and_then(|()| self.stdin.flush())
            .map_err(|_| AcpError::Died)
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        if self.pid.swap(0, Ordering::SeqCst) != 0 {
            kill_tree(self.child.id());
        }
        #[cfg(windows)]
        drop(self.job.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One JSON message a line. Anything else (a banner, a log line) is skipped; a line past
/// [`MAX_LINE`] is dropped whole.
fn read_lines(stdout: impl Read, tx: SyncSender<Line>) {
    let mut input = BufReader::new(stdout);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match (&mut input)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)
        {
            Ok(0) | Err(_) => {
                let _ = tx.send(Line::Eof);
                return;
            }
            Ok(_) => {}
        }
        if buf.len() > MAX_LINE {
            // Skip the rest of the oversized line.
            loop {
                buf.clear();
                match (&mut input)
                    .take(MAX_LINE as u64)
                    .read_until(b'\n', &mut buf)
                {
                    Ok(0) | Err(_) => {
                        let _ = tx.send(Line::Eof);
                        return;
                    }
                    Ok(_) if buf.last() == Some(&b'\n') => break,
                    Ok(_) => {}
                }
            }
            continue;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(buf.trim_ascii())
            && v.is_object()
            && tx.send(Line::Msg(v)).is_err()
        {
            return;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The conversation

/// A response: the request's id, and its result or error.
type Answer = (u64, Result<Value, AcpError>);

/// What an adapter said about an MCP tool call, kept so a later permission request can be
/// matched to it (Codex's request names nothing itself).
pub struct Call {
    pub server: String,
    pub tool: String,
    pub title: String,
}

/// Calls remembered; the oldest go first.
const MAX_CALLS: usize = 256;

struct Wire<'a> {
    proc: Proc,
    next: u64,
    cfg: &'a Config,
    cmds: &'a Receiver<Cmd>,
    sink: &'a dyn Fn(Out),
    sid: Option<String>,
    /// Questions that came while the handshake or an answer was going.
    queued: VecDeque<String>,
    seen: Instant,
    quiet: bool,
    calls: HashMap<String, Call>,
    call_order: VecDeque<String>,
    /// The mode `session/set_mode` put the agent in; any other is drift.
    safe: Option<&'static str>,
    /// Text streamed this turn, in bytes, and whether the cut was already reported.
    said: usize,
    cut: bool,
}

/// Runs a session from start to end; the error is why it ended ([`AcpError::Ended`] for a
/// close the window asked for).
fn drive(cfg: &Config, cmds: &Receiver<Cmd>, pid: &Arc<AtomicU32>, sink: &dyn Fn(Out)) -> AcpError {
    // The last session's agent may still be dying with its folder open (Windows won't delete
    // a folder a process works in): give it a few seconds.
    let mut tries = 0;
    let mut early = VecDeque::new();
    while let Err(e) = prepare_scratch(&cfg.scratch) {
        tries += 1;
        if tries >= 50 || e.to_string() == "not a scratch folder" {
            return AcpError::Scratch(e.to_string());
        }
        match cmds.recv_timeout(Duration::from_millis(100)) {
            Ok(Cmd::End) => return AcpError::Ended,
            Ok(Cmd::Prompt(t)) => early.push_back(t),
            Err(_) => {}
        }
    }
    let proc = match Proc::spawn(cfg, pid) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let mut wire = Wire {
        proc,
        next: 0,
        cfg,
        cmds,
        sink,
        sid: None,
        queued: early,
        seen: Instant::now(),
        quiet: false,
        calls: HashMap::new(),
        call_order: VecDeque::new(),
        safe: None,
        said: 0,
        cut: false,
    };
    let error = wire.session().unwrap_err();
    // The agent is told, then the tree goes (when `wire` drops): a cancel doesn't stop the
    // shell a Codex turn started.
    if error != AcpError::Died
        && let Some(sid) = wire.sid.clone()
    {
        let _ = wire.notify("session/cancel", json!({ "sessionId": sid }));
        // A moment for the agent to take it in (its answer is dropped), then the tree goes
        // whether or not it did.
        let until = Instant::now() + CANCEL_GRACE;
        while Instant::now() < until {
            if matches!(
                wire.proc.lines.recv_timeout(Duration::from_millis(20)),
                Ok(Line::Eof) | Err(RecvTimeoutError::Disconnected)
            ) {
                break;
            }
        }
    }
    drop(wire);
    error
}

impl Wire<'_> {
    fn session(&mut self) -> Result<(), AcpError> {
        let init = self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL,
                // No file reads or writes and no terminal: RimHub refuses all of them.
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false,
                },
                "clientInfo": {
                    "name": "rimhub",
                    "title": crate::brand::FOLDER,
                    "version": env!("CARGO_PKG_VERSION"),
                },
            }),
            HANDSHAKE,
        )?;
        let version = init
            .get("protocolVersion")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if version != PROTOCOL {
            return Err(AcpError::Version(version));
        }
        let servers: Vec<Value> = self
            .cfg
            .mcp
            .iter()
            .map(|m| {
                json!({
                    "name": SERVER_NAME,
                    "command": m.command,
                    "args": ["--mcp-bridge", m.port.to_string()],
                    // The token goes in the environment: other programs can read arguments.
                    "env": [{ "name": super::mcp::TOKEN_ENV, "value": m.token }],
                })
            })
            .collect();
        let cwd = self.cfg.scratch.to_string_lossy().into_owned();
        let mut params = json!({ "cwd": cwd, "mcpServers": servers });
        if self.cfg.backend == Backend::ClaudeCode {
            // The adapter passes these on to Claude Code. No user, project or local settings
            // (their allow rules and hooks could let a command run without a request), no
            // built-in tools at all, and only the MCP servers given here. Checked against the
            // real adapter: it then has no Write, Edit or Bash to ask about.
            params["_meta"] = json!({ "claudeCode": { "options": {
                "settingSources": [],
                "tools": [],
                "strictMcpConfig": true,
                "disallowedTools": [
                    "Bash", "Write", "Edit", "MultiEdit", "NotebookEdit", "WebFetch",
                    "WebSearch", "Task", "Agent"
                ],
            } } });
        }
        let new = self
            .request("session/new", params, HANDSHAKE)
            .map_err(|e| match e {
                // JSON-RPC's "authentication required" in the ACP schema.
                AcpError::Rpc(why) if why.starts_with("-32000") => AcpError::Login,
                e => e,
            })?;
        let sid = new
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| AcpError::Rpc("no session".into()))?
            .to_owned();
        self.sid = Some(sid.clone());
        // Straight after the session exists, before anything else: the default modes edit and
        // run commands without asking.
        let mode = pick_mode(self.cfg.backend, &new).ok_or(AcpError::NoSafeMode)?;
        self.request(
            "session/set_mode",
            json!({ "sessionId": sid, "modeId": mode }),
            STEP,
        )
        .map_err(|e| match e {
            AcpError::Rpc(_) => AcpError::ModeFailed,
            e => e,
        })?;
        self.safe = Some(mode);
        (self.sink)(Out::Ready);
        loop {
            let text = match self.queued.pop_front() {
                Some(t) => t,
                None => match self.cmds.recv_timeout(Duration::from_millis(50)) {
                    Ok(Cmd::Prompt(t)) => t,
                    Ok(Cmd::End) | Err(RecvTimeoutError::Disconnected) => {
                        return Err(AcpError::Ended);
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        // Nothing asked: still notice the agent going away.
                        self.idle()?;
                        continue;
                    }
                },
            };
            self.quiet = false;
            self.said = 0;
            self.cut = false;
            self.seen = Instant::now();
            let sent = self.request(
                "session/prompt",
                json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] }),
                TURN_TIMEOUT,
            );
            match sent {
                Ok(v) => {
                    let why = v
                        .get("stopReason")
                        .and_then(Value::as_str)
                        .unwrap_or("end_turn")
                        .to_owned();
                    (self.sink)(Out::Turn(Ok(why)));
                }
                // An error answer ends the question, not the session.
                Err(AcpError::Rpc(why)) => (self.sink)(Out::Turn(Err(AcpError::Rpc(why)))),
                Err(e) => return Err(e),
            }
        }
    }

    /// Between questions: take what the agent says (it may update or ask on its own).
    fn idle(&mut self) -> Result<(), AcpError> {
        match self.proc.lines.try_recv() {
            Ok(Line::Msg(m)) => {
                self.incoming(&m)?;
                Ok(())
            }
            Ok(Line::Eof) | Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(AcpError::Died),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(()),
        }
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), AcpError> {
        self.proc
            .send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    /// Sends a request and waits for its answer, handling everything the agent says meanwhile.
    fn request(&mut self, method: &str, params: Value, limit: Duration) -> Result<Value, AcpError> {
        self.next += 1;
        let id = self.next;
        self.proc
            .send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let until = Instant::now() + limit;
        let turn = method == "session/prompt";
        loop {
            match self.cmds.try_recv() {
                Ok(Cmd::End) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err(AcpError::Ended);
                }
                Ok(Cmd::Prompt(t)) => self.queued.push_back(t),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            if Instant::now() > until {
                return Err(AcpError::Timeout);
            }
            if turn && !self.quiet && self.seen.elapsed() > QUIET {
                self.quiet = true;
                (self.sink)(Out::Quiet);
            }
            let msg = match self.proc.lines.recv_timeout(Duration::from_millis(50)) {
                Ok(Line::Msg(m)) => m,
                Ok(Line::Eof) | Err(RecvTimeoutError::Disconnected) => return Err(AcpError::Died),
                Err(RecvTimeoutError::Timeout) => continue,
            };
            self.seen = Instant::now();
            self.quiet = false;
            if let Some(answer) = self.incoming(&msg)?
                && answer.0 == id
            {
                return answer.1;
            }
        }
    }

    /// One message from the agent. A response is returned; a notification or a request is
    /// handled here.
    fn incoming(&mut self, m: &Value) -> Result<Option<Answer>, AcpError> {
        let method = m.get("method").and_then(Value::as_str);
        let id = m.get("id").cloned();
        match (method, id) {
            (None, Some(id)) => {
                let Some(n) = id.as_u64() else {
                    return Ok(None);
                };
                let result = match m.get("error") {
                    Some(e) => {
                        let code = e.get("code").and_then(Value::as_i64).unwrap_or(0);
                        let msg = e.get("message").and_then(Value::as_str).unwrap_or("");
                        Err(AcpError::Rpc(format!("{code}: {msg}")))
                    }
                    None => Ok(m.get("result").cloned().unwrap_or(Value::Null)),
                };
                Ok(Some((n, result)))
            }
            (Some(method), Some(id)) => {
                self.agent_request(method, id, m.get("params").unwrap_or(&Value::Null))?;
                Ok(None)
            }
            (Some("session/update"), None) => {
                if let Some(u) = m.pointer("/params/update") {
                    self.update(u)?;
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn answer(&mut self, id: Value, result: Value) -> Result<(), AcpError> {
        self.proc
            .send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    fn refuse(&mut self, id: Value) -> Result<(), AcpError> {
        self.proc.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": "RimHub doesn't allow this" },
        }))
    }

    fn agent_request(&mut self, method: &str, id: Value, params: &Value) -> Result<(), AcpError> {
        if method == "session/request_permission" {
            let ours = is_ours(self.cfg.backend, params, &self.calls, &self.cfg.tools);
            let options = params.get("options").and_then(Value::as_array);
            let pick = |kinds: &[&str]| -> Option<String> {
                options?
                    .iter()
                    .find(|o| {
                        o.get("kind")
                            .and_then(Value::as_str)
                            .is_some_and(|k| kinds.contains(&k))
                    })
                    .and_then(|o| o.get("optionId").and_then(Value::as_str))
                    .map(str::to_owned)
            };
            // Only a one-time yes, and only for RimHub's own tools.
            let chosen = match ours {
                true => pick(&["allow_once"]),
                false => pick(&["reject_once", "reject_always"]),
            };
            if !ours {
                let id = params
                    .pointer("/toolCall/toolCallId")
                    .and_then(Value::as_str);
                let title = id.and_then(|i| self.calls.get(i)).map(|c| c.title.as_str());
                (self.sink)(Out::Blocked(describe(params, title)));
            }
            let outcome = match chosen {
                Some(option) => json!({ "outcome": "selected", "optionId": option }),
                None => json!({ "outcome": "cancelled" }),
            };
            return self.answer(id, json!({ "outcome": outcome }));
        }
        // `fs/*` and `terminal/*` were never offered: say what the agent tried, and refuse.
        if method.starts_with("fs/") || method.starts_with("terminal/") {
            (self.sink)(Out::Blocked(describe_call(method, params)));
        }
        self.refuse(id)
    }

    fn update(&mut self, u: &Value) -> Result<(), AcpError> {
        let kind = u.get("sessionUpdate").and_then(Value::as_str).unwrap_or("");
        let text = |v: &Value| v.as_str().map(str::to_owned);
        match kind {
            "agent_message_chunk" => {
                if u.pointer("/content/type").and_then(Value::as_str) == Some("text")
                    && let Some(t) = u.pointer("/content/text").and_then(text)
                {
                    // One turn's text is bounded here too: past the cap one empty piece lets
                    // the transcript say it was cut, and the rest is dropped.
                    if self.said <= super::chat::MAX_SAID {
                        self.said += t.len();
                        (self.sink)(Out::Said(t));
                    } else if !self.cut {
                        self.cut = true;
                        (self.sink)(Out::Said(String::new()));
                    }
                }
            }
            "tool_call" | "tool_call_update" => {
                self.remember(u);
                if kind == "tool_call" {
                    let id = u.get("toolCallId").and_then(text).unwrap_or_default();
                    let name = u
                        .get("title")
                        .and_then(text)
                        .or_else(|| u.get("kind").and_then(text))
                        .unwrap_or_else(|| "tool".to_owned());
                    let args = u
                        .get("rawInput")
                        .map(|v| clip(&v.to_string(), 400))
                        .unwrap_or_default();
                    (self.sink)(Out::Tool { id, name, args });
                } else {
                    let status = u.get("status").and_then(Value::as_str).unwrap_or("");
                    if matches!(status, "completed" | "failed") {
                        let id = u.get("toolCallId").and_then(text).unwrap_or_default();
                        let note = u.get("title").and_then(text).unwrap_or_default();
                        (self.sink)(Out::ToolDone {
                            id,
                            ok: status == "completed",
                            note,
                        });
                    }
                }
            }
            // Once the safe mode is on, any other mode is the agent changing it by itself.
            "current_mode_update" => {
                if let Some(safe) = self.safe
                    && u.get("currentModeId").and_then(Value::as_str) != Some(safe)
                {
                    return Err(AcpError::Drift);
                }
            }
            "config_option_update" => {
                if let Some(safe) = self.safe
                    && let Some(options) = u.get("configOptions").and_then(Value::as_array)
                    && options.iter().any(|o| {
                        o.get("id").and_then(Value::as_str) == Some("mode")
                            && o.get("currentValue").and_then(Value::as_str) != Some(safe)
                    })
                {
                    return Err(AcpError::Drift);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Notes an MCP tool call (Codex marks them `_meta.is_mcp_tool_call` and puts the server
    /// and tool in `rawInput`), bounded in number.
    fn remember(&mut self, u: &Value) {
        let Some(id) = u.get("toolCallId").and_then(Value::as_str) else {
            return;
        };
        let title = u.get("title").and_then(Value::as_str).unwrap_or("");
        if u.pointer("/_meta/is_mcp_tool_call") == Some(&Value::Bool(true))
            && let (Some(server), Some(tool)) = (
                u.pointer("/rawInput/server").and_then(Value::as_str),
                u.pointer("/rawInput/tool").and_then(Value::as_str),
            )
        {
            if self.calls.len() >= MAX_CALLS
                && let Some(old) = self.call_order.pop_front()
            {
                self.calls.remove(&old);
            }
            if self
                .calls
                .insert(
                    id.to_owned(),
                    Call {
                        server: server.to_owned(),
                        tool: tool.to_owned(),
                        title: title.to_owned(),
                    },
                )
                .is_none()
            {
                self.call_order.push_back(id.to_owned());
            }
        } else if let Some(c) = self.calls.get_mut(id)
            && !title.is_empty()
        {
            c.title = title.to_owned();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// What a permission request is

fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_owned(),
    }
}

/// The permission request is for one of RimHub's own MCP tools. Decided on structured fields
/// only, never on words in a title or a path (a file named `rimhub list_mods` must not pass).
/// Anything not recognised is refused.
///
/// - Claude Code (adapter): a `kind: "other"` request whose `_meta.claudeCode` names a tool
///   `mcp__rimhub__<tool>` of the server `rimhub` that came `dynamic`ally, i.e. from our
///   `session/new`, not from the player's own settings.
/// - Codex (adapter): the request says only `_meta.is_mcp_tool_approval`; the `tool_call`
///   before it with the same id (`_meta.is_mcp_tool_call`) names the server and tool.
/// - Gemini CLI: nothing is allowed until its real payloads are known.
pub fn is_ours(
    backend: Backend,
    params: &Value,
    calls: &HashMap<String, Call>,
    tools: &[String],
) -> bool {
    let known = |t: &str| tools.iter().any(|k| k == t);
    match backend {
        Backend::ClaudeCode => {
            let call = params.get("toolCall");
            let claude = call.and_then(|c| c.pointer("/_meta/claudeCode"));
            let kind = call.and_then(|c| c.get("kind")).and_then(Value::as_str);
            let server = claude.and_then(|c| c.pointer("/mcpServer/name"));
            let source = claude.and_then(|c| c.pointer("/mcpServer/source"));
            let name = claude
                .and_then(|c| c.get("toolName"))
                .and_then(Value::as_str);
            kind == Some("other")
                && server.and_then(Value::as_str) == Some(SERVER_NAME)
                && source.and_then(Value::as_str) == Some("dynamic")
                && name
                    .and_then(|n| n.strip_prefix(&format!("mcp__{SERVER_NAME}__")))
                    .is_some_and(known)
        }
        Backend::Codex => {
            if params.pointer("/_meta/is_mcp_tool_approval") != Some(&Value::Bool(true)) {
                return false;
            }
            params
                .pointer("/toolCall/toolCallId")
                .and_then(Value::as_str)
                .and_then(|id| calls.get(id))
                .is_some_and(|c| c.server == SERVER_NAME && known(&c.tool))
        }
        _ => false,
    }
}

/// What the agent tried, for "Blocked: ...".
fn describe(params: &Value, recorded: Option<&str>) -> String {
    let title = params
        .pointer("/toolCall/title")
        .and_then(Value::as_str)
        .or(recorded.filter(|t| !t.is_empty()))
        .or_else(|| params.pointer("/toolCall/kind").and_then(Value::as_str))
        .unwrap_or("an action");
    let input = params.pointer("/toolCall/rawInput");
    let detail = ["command", "file_path", "path", "url"]
        .iter()
        .find_map(|k| {
            input
                .and_then(|i| i.get(k))
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    match detail {
        Some(d) if !title.contains(&d) => clip(&format!("{title}: {d}"), MAX_WHAT),
        _ => clip(title, MAX_WHAT),
    }
}

fn describe_call(method: &str, params: &Value) -> String {
    let at = ["path", "command"]
        .iter()
        .find_map(|k| params.get(k).and_then(Value::as_str));
    match at {
        Some(a) => clip(&format!("{method}: {a}"), MAX_WHAT),
        None => method.to_owned(),
    }
}
