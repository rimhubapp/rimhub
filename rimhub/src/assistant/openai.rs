//! The built-in backend (ROADMAP 12, A4): chat completions with tools, as OpenRouter, Ollama,
//! LM Studio and any other OpenAI-compatible server speak them, over `ureq` and `serde_json`
//! (no async runtime). Everything here blocks: callers run it on a thread and wake the window.
//!
//! [`run_turn`] is one question's whole loop: stream a step, run the tool calls it asks for
//! through the caller's runner, send the results back (always through
//! [`tools::result_for_model`], so redacted), and go on until the model answers, the step cap
//! is reached, or the player cancels. It knows nothing of the window, so a fake HTTP server can
//! test it. The key is a [`Secret`]: it prints and serialises as `***`.

use std::io::{BufRead, BufReader, Read};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rimstack_core::base::translate::named;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::redact::Redactor;
use super::tools;
use crate::language::tr;
use crate::tr;

pub const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1";
pub const OLLAMA_URL: &str = "http://localhost:11434/v1";
/// LM Studio's usual address. It is no longer offered as its own backend (a Custom server at
/// this address does the same), but prefs that chose it still work.
pub const LM_STUDIO_URL: &str = "http://localhost:1234/v1";
/// OpenRouter's router over its free models: the default, so a new key works with no choice
/// made and costs nothing. Paid models are listed only once the player asks for them.
pub const OPENROUTER_FREE: &str = "openrouter/free";

/// A wait for `Retry-After` longer than this is told to the player instead.
pub const MAX_WAIT: u64 = 20;
/// Model steps one question may take (a setting, 4 to 20).
pub const DEFAULT_STEPS: usize = 8;
pub const STEPS: std::ops::RangeInclusive<usize> = 4..=20;
/// What a request may hold, in characters (about 4 to a token), before old results shrink.
pub const DEFAULT_MAX_CHARS: usize = 48_000;
/// Added when the step cap is reached. `fit` knows it is not a question of the player's.
pub(super) const STEP_NOTE: &str = "(RimHub: the step limit is reached, so no more tools. Answer now with what you have, and say what you could not check.)";
/// A tool's name is cut here before it is kept or shown.
const MAX_TOOL_NAME: usize = 64;
/// A whole question, from the first request to the answer, may take this long.
pub const TURN_TIMEOUT: Duration = Duration::from_secs(600);
/// One streamed answer is read up to here, so a runaway server can't fill memory.
const MAX_STREAM: u64 = 4 * 1024 * 1024;

/// A key. It never prints, serialises or compares as its text, so a log line, a prefs file,
/// `--describe` or the journal can't carry it.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Secret {
        Secret(text.into().trim().to_owned())
    }

    /// For the one place that sends it, in an `Authorization` header.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str("***")
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Secret, D::Error> {
        String::deserialize(d).map(Secret::new)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    #[serde(alias = "openrouter")]
    OpenRouter,
    Ollama,
    /// Legacy: no longer offered, kept so prefs that chose it (`lm_studio`) still load and work.
    LmStudio,
    Custom,
    /// A local coding CLI, spoken to over ACP (A6): Claude Code's adapter ...
    ClaudeCode,
    /// ... Codex's adapter ...
    Codex,
    /// ... or Gemini CLI itself.
    Gemini,
}

impl Backend {
    /// The backends that need no program on this PC; always offered.
    pub const ALL: [Backend; 3] = [Backend::OpenRouter, Backend::Ollama, Backend::Custom];

    /// Backends no longer offered for new setups. Prefs that chose one keep it working, and
    /// the setup cards and Settings still show it while it is chosen or allowed, so it can be
    /// taken back.
    pub const LEGACY: [Backend; 1] = [Backend::LmStudio];

    /// The coding CLIs; each is offered only when it is found on `PATH`.
    pub const CLIS: [Backend; 3] = [Backend::ClaudeCode, Backend::Codex, Backend::Gemini];

    /// The id prefs, the keyring account (`assistant:<id>`) and keys use.
    pub fn id(self) -> &'static str {
        match self {
            Backend::OpenRouter => "openrouter",
            Backend::Ollama => "ollama",
            Backend::LmStudio => "lm-studio",
            Backend::Custom => "custom",
            Backend::ClaudeCode => "claude-code",
            Backend::Codex => "codex",
            Backend::Gemini => "gemini",
        }
    }

    pub fn from_id(id: &str) -> Option<Backend> {
        Backend::ALL
            .into_iter()
            .chain(Backend::LEGACY)
            .chain(Backend::CLIS)
            .find(|b| b.id() == id)
    }

    /// Answered by a local coding CLI over ACP, not by an HTTP endpoint.
    pub fn is_acp(self) -> bool {
        matches!(self, Backend::ClaudeCode | Backend::Codex | Backend::Gemini)
    }

    pub fn label(self) -> &'static str {
        match self {
            Backend::OpenRouter => named("OpenRouter"),
            Backend::Ollama => named("Ollama"),
            Backend::LmStudio => named("LM Studio"),
            Backend::Custom => named("Custom server"),
            Backend::ClaudeCode => named("Claude Code"),
            Backend::Codex => named("Codex"),
            Backend::Gemini => named("Gemini CLI"),
        }
    }

    pub fn default_url(self) -> &'static str {
        match self {
            Backend::OpenRouter => OPENROUTER_URL,
            Backend::Ollama => OLLAMA_URL,
            Backend::LmStudio => LM_STUDIO_URL,
            Backend::Custom | Backend::ClaudeCode | Backend::Codex | Backend::Gemini => "",
        }
    }

    /// Only OpenRouter asks for a key here; a local or custom server is used without one.
    pub fn needs_key(self) -> bool {
        matches!(self, Backend::OpenRouter)
    }

    /// Nothing leaves this PC.
    pub fn is_local(self) -> bool {
        matches!(self, Backend::Ollama | Backend::LmStudio)
    }
}

/// Where a question goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Endpoint {
    pub backend: Backend,
    /// Up to and including `/v1`; no trailing slash.
    pub base: String,
    pub model: String,
    pub key: Option<Secret>,
}

impl Endpoint {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base.trim_end_matches('/'))
    }

    /// `host:port` for a message.
    pub fn host(&self) -> String {
        let rest = self.base.split_once("://").map_or(&*self.base, |(_, r)| r);
        rest.split('/').next().unwrap_or(rest).to_owned()
    }

    /// A key may be sent: https, or a server on this PC.
    pub fn secure(&self) -> bool {
        self.base.starts_with("https://") || self.loopback()
    }

    pub fn loopback(&self) -> bool {
        is_loopback_url(&self.base)
    }
}

/// The address names this PC (`localhost`, `127.0.0.1`, `[::1]`).
pub fn is_loopback_url(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split('/').next().unwrap_or(rest);
    let name = if host.starts_with('[') {
        host.split_once(']')
            .map_or(host, |(h, _)| &host[..=h.len()])
    } else {
        host.split(':').next().unwrap_or(host)
    };
    matches!(
        name.to_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "[::1]"
    )
}

/// `scheme://host[:port]`, lowercased: what a consent is given to.
pub fn origin_of(url: &str) -> String {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host = rest.split('/').next().unwrap_or(rest);
    format!("{}://{}", scheme.to_lowercase(), host.to_lowercase())
}

/// Why a request failed, as data: the window words it in the player's language.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// 401 or 403.
    Refused,
    /// 429; `wait` is the `Retry-After` in seconds if there was one, `daily` when the answer
    /// says it is a limit per day.
    Limit {
        wait: Option<u64>,
        daily: bool,
    },
    /// A key would go over plain http to a host that isn't this PC: nothing is sent.
    Insecure,
    /// The whole question took longer than it may.
    TimedOut,
    /// No answer from the server at all.
    Unreachable,
    /// The server turned `tools` down.
    NoTools,
    Status(u16, String),
    Cancelled,
    /// An answer that can't be used (cut off, or a model that keeps sending broken calls).
    Broken(Broken),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Broken {
    CutOff,
    BadToolCalls,
    Other(String),
}

impl Failure {
    pub fn say(&self, ep: &Endpoint) -> String {
        match self {
            Failure::Refused => tr!("{} refused the key", tr(ep.backend.label())),
            Failure::Limit { wait: Some(s), .. } if *s >= 120 => tr!(
                "{} asks you to wait {} minutes. Pick another model or a backend on this PC.",
                tr(ep.backend.label()),
                s.div_ceil(60)
            ),
            Failure::Limit { wait: Some(s), .. } => {
                tr!("{} asks you to wait {} seconds.", tr(ep.backend.label()), s)
            }
            Failure::Limit {
                wait: None,
                daily: true,
            } => tr!(
                "Free limit reached for today on {}. Pick another model or a backend on this PC.",
                tr(ep.backend.label())
            ),
            Failure::Limit {
                wait: None,
                daily: false,
            } => tr!(
                "{} is limiting requests for now. Wait a little, or pick another model or a backend on this PC.",
                tr(ep.backend.label())
            ),
            Failure::Insecure => {
                tr("The address uses plain http, so the key was not sent. Use an https address.")
                    .into()
            }
            Failure::TimedOut => tr("The question took too long and was stopped").into(),
            Failure::Unreachable if ep.backend.is_local() || ep.loopback() => {
                tr!("Nothing answers at {}", ep.host())
            }
            Failure::Unreachable => tr!("Can't reach {}", ep.host()),
            Failure::NoTools => tr("This model can't use tools").into(),
            Failure::Status(404, _) => tr!(
                "{} doesn't know the model {}",
                tr(ep.backend.label()),
                ep.model
            ),
            Failure::Status(code, why) if why.is_empty() => {
                tr!("{} answered {}", tr(ep.backend.label()), code)
            }
            Failure::Status(code, why) => {
                tr!("{} answered {}: {}", tr(ep.backend.label()), code, why)
            }
            Failure::Cancelled => tr("Stopped").into(),
            Failure::Broken(Broken::CutOff) => tr("The answer was cut off").into(),
            Failure::Broken(Broken::BadToolCalls) => {
                tr("The model kept sending tool calls that couldn't be read").into()
            }
            Failure::Broken(Broken::Other(why)) => why.clone(),
        }
    }
}

fn agent(ep: &Endpoint) -> ureq::Agent {
    let mut config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        // A stream may run long; a silent server may not.
        .timeout_per_read(Some(Duration::from_secs(90)))
        .max_redirects(0)
        .http_status_as_error(false);
    // A proxy in the environment is for the internet, not for a model on this PC.
    if ep.loopback() {
        config = config.proxy(None);
    }
    config.build().into()
}

/// A body's text, cut short, with the key taken out should the server echo it.
fn short(text: &str, key: Option<&Secret>) -> String {
    let mut out: String = text.chars().take(300).collect();
    if let Some(k) = key.filter(|k| !k.is_empty()) {
        out = out.replace(k.reveal(), "***");
    }
    out
}

/// The server's own sentence from an error body (`{"error":{"message":…}}` or `{"error":"…"}`).
fn why_of(body: &str, key: Option<&Secret>) -> String {
    let said = serde_json::from_str::<Value>(body).ok().and_then(|v| {
        let e = v.get("error")?;
        e.get("message")
            .and_then(Value::as_str)
            .or_else(|| e.as_str())
            .map(str::to_owned)
    });
    short(said.as_deref().unwrap_or(""), key)
}

/// Sends a request and returns the response if the status is 2xx.
fn send(
    ep: &Endpoint,
    path: &str,
    body: Option<&Value>,
) -> Result<ureq::http::Response<ureq::Body>, Failure> {
    let agent = agent(ep);
    let url = ep.url(path);
    let key = ep.key.as_ref().filter(|k| !k.is_empty());
    // A key goes only over https, or to a server on this PC.
    if key.is_some() && !ep.secure() {
        return Err(Failure::Insecure);
    }
    let sent = match body {
        None => {
            let mut req = agent.get(&url).header("Accept", "application/json");
            if let Some(k) = key {
                req = req.header("Authorization", format!("Bearer {}", k.reveal()));
            }
            req.call()
        }
        Some(body) => {
            let mut req = agent
                .post(&url)
                .header("Content-Type", "application/json")
                .header("X-Title", crate::brand::NAME);
            if let Some(k) = key {
                req = req.header("Authorization", format!("Bearer {}", k.reveal()));
            }
            req.send(body.to_string())
        }
    };
    let mut response = sent.map_err(|_| Failure::Unreachable)?;
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(response);
    }
    let wait = response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_retry_after);
    let text = response
        .body_mut()
        .with_config()
        .limit(16 * 1024)
        .read_to_string()
        .unwrap_or_default();
    Err(match status {
        401 | 403 => Failure::Refused,
        429 => Failure::Limit {
            wait,
            daily: says_daily(&text),
        },
        400 | 404 | 422
            if body.is_some_and(|b| b.get("tools").is_some()) && mentions_tools(&text) =>
        {
            Failure::NoTools
        }
        _ => Failure::Status(status, why_of(&text, key)),
    })
}

/// `Retry-After`: a number of seconds, or an HTTP date.
pub(super) fn parse_retry_after(v: &str) -> Option<u64> {
    let v = v.trim();
    if let Ok(n) = v.parse::<u64>() {
        return Some(n);
    }
    let at = chrono::DateTime::parse_from_rfc2822(v).ok()?;
    let secs = at.signed_duration_since(chrono::Utc::now()).num_seconds();
    Some(secs.max(0) as u64)
}

/// The server says the limit is a daily one.
fn says_daily(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("per-day") || t.contains("per day") || t.contains("daily")
}

fn mentions_tools(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("tool") || t.contains("function")
}

/// One model the server offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub context: Option<u64>,
    /// Costs nothing to ask (`:free`, or a price of zero).
    pub free: bool,
    /// "$0.50/M" of input for a paid one.
    pub price: Option<String>,
}

/// The models that can use tools, free ones first. A server that doesn't say what its models
/// support (Ollama, LM Studio) has them all listed.
pub fn models(ep: &Endpoint) -> Result<Vec<Model>, Failure> {
    let mut response = send(ep, "/models", None)?;
    let text = response
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| Failure::Broken(Broken::CutOff))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| Failure::Broken(Broken::Other(tr("That isn't a model list").into())))?;
    let list = parse_models(&value);
    Ok(match ep.backend {
        Backend::OpenRouter => with_free_router(list),
        _ => list,
    })
}

/// Asking costs nothing: OpenRouter's free router, or a `:free` model.
pub fn is_free_model(id: &str) -> bool {
    id == OPENROUTER_FREE || id.ends_with(":free")
}

/// OpenRouter's list with its free router first, added when the list leaves it out, so the
/// model chosen for a new key (the list's first) is the free one.
pub fn with_free_router(mut list: Vec<Model>) -> Vec<Model> {
    let router = match list.iter().position(|m| m.id == OPENROUTER_FREE) {
        Some(i) => list.remove(i),
        None => Model {
            id: OPENROUTER_FREE.to_owned(),
            name: "Free models router".to_owned(),
            context: None,
            free: true,
            price: None,
        },
    };
    list.insert(
        0,
        Model {
            free: true,
            price: None,
            ..router
        },
    );
    list
}

/// The models the picker lists. OpenRouter's paid ones only once the player opts in (or the
/// chosen model is already a paid one); other servers say nothing of price, so all of theirs.
pub fn shown_models<'a>(
    backend: Backend,
    list: &'a [Model],
    paid: bool,
    current: &str,
) -> Vec<&'a Model> {
    let paid = paid || list.iter().any(|m| m.id == current && !m.free);
    list.iter()
        .filter(|m| backend != Backend::OpenRouter || paid || m.free)
        .collect()
}

pub fn parse_models(value: &Value) -> Vec<Model> {
    let mut out: Vec<Model> = value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.to_owned();
            if let Some(params) = m.get("supported_parameters").and_then(Value::as_array)
                && !params.iter().any(|p| p.as_str() == Some("tools"))
            {
                return None;
            }
            let per_token = |k: &str| {
                m.get("pricing")
                    .and_then(|p| p.get(k))
                    .and_then(|v| {
                        v.as_str()
                            .map(str::to_owned)
                            .or_else(|| v.as_f64().map(|f| f.to_string()))
                    })
                    .and_then(|s| s.parse::<f64>().ok())
            };
            let (input, output) = (per_token("prompt"), per_token("completion"));
            let free = is_free_model(&id) || (input == Some(0.0) && output == Some(0.0));
            let price = match (free, input) {
                (false, Some(p)) => Some(format!("${:.2}/M", p * 1_000_000.0)),
                _ => None,
            };
            Some(Model {
                name: m
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_owned(),
                context: m.get("context_length").and_then(Value::as_u64),
                id,
                free,
                price,
            })
        })
        .collect();
    out.sort_by_key(|m| (!m.free, m.id.clone()));
    out
}

/// What `GET /key` says about the account.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Usage {
    /// Credit used, in dollars.
    pub used: f64,
    pub limit: Option<f64>,
    /// On the free tier, 50 requests a day; with $10 bought, 1,000.
    pub free_tier: bool,
}

pub fn usage(ep: &Endpoint) -> Result<Usage, Failure> {
    let mut response = send(ep, "/key", None)?;
    let text = response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_string()
        .map_err(|_| Failure::Broken(Broken::CutOff))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let d = v.get("data").unwrap_or(&v);
    Ok(Usage {
        used: d.get("usage").and_then(Value::as_f64).unwrap_or(0.0),
        limit: d.get("limit").and_then(Value::as_f64),
        free_tier: d
            .get("is_free_tier")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// What a running turn tells the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// More of the answer's text.
    Delta(String),
    /// The model asked for a tool; `args` is the JSON as sent.
    Tool {
        id: String,
        name: String,
        args: String,
    },
    /// The tool finished: what the model was given back, in one line.
    ToolDone { id: String, ok: bool, note: String },
    /// A request is about to go (for the day's count of free requests).
    Request,
    /// A request is waiting out `Retry-After`.
    Waiting(u64),
    /// The step cap was reached: the model is asked to answer with what it has.
    StepCap(usize),
    /// The server can't use tools: answers only from here on.
    AnswerOnly,
}

/// One question's settings.
pub struct Turn<'a> {
    pub endpoint: &'a Endpoint,
    /// OpenAI function schemas, from [`tool_schemas`].
    pub tools: Vec<Value>,
    pub steps: usize,
    pub max_chars: usize,
    pub cancel: &'a AtomicBool,
    pub redactor: &'a Mutex<Redactor>,
    /// When the question must be over (`now + TURN_TIMEOUT`).
    pub deadline: std::time::Instant,
}

/// How a turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finish {
    /// Requests made.
    pub requests: usize,
    /// The step cap ended it.
    pub capped: bool,
}

/// The tools as the API wants them.
pub fn tool_schemas() -> Vec<Value> {
    tools::list()
        .into_iter()
        .map(|t| {
            json!({ "type": "function",
                    "function": { "name": t.name, "description": t.about, "parameters": t.schema } })
        })
        .collect()
}

struct Call {
    id: String,
    name: String,
    args: String,
}

struct Streamed {
    text: String,
    calls: Vec<Call>,
}

/// One request, streamed. Text goes out as it comes.
fn stream_once(
    t: &Turn,
    messages: &[Value],
    with_tools: bool,
    emit: &mut dyn FnMut(Event),
) -> Result<Streamed, Failure> {
    let mut body = json!({ "model": t.endpoint.model, "messages": messages, "stream": true });
    if with_tools && !t.tools.is_empty() {
        body["tools"] = Value::Array(t.tools.clone());
    }
    let response = send(t.endpoint, "/chat/completions", Some(&body))?;
    // The lines are read on a thread of their own, so Esc and the turn's time limit are noticed
    // while the server is silent. Dropping the receiver ends that thread at its next line.
    let (lines, incoming) = std::sync::mpsc::sync_channel::<std::io::Result<Option<String>>>(64);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(response.into_body().into_reader().take(MAX_STREAM));
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    let _ = lines.send(Ok(None));
                    return;
                }
                Ok(_) => {
                    if lines.send(Ok(Some(line))).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = lines.send(Err(e));
                    return;
                }
            }
        }
    });
    let mut out = Streamed {
        text: String::new(),
        calls: Vec::new(),
    };
    let mut line;
    let mut finished = false;
    loop {
        if t.cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        if std::time::Instant::now() >= t.deadline {
            return Err(Failure::TimedOut);
        }
        match incoming.recv_timeout(Duration::from_millis(100)) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Ok(Ok(Some(l))) => line = l,
            Ok(Ok(None)) => break,
            Ok(Err(_)) | Err(_) if out.text.is_empty() && out.calls.is_empty() => {
                return Err(Failure::Unreachable);
            }
            Ok(Err(_)) | Err(_) => return Err(Failure::Broken(Broken::CutOff)),
        }
        let Some(data) = line.trim().strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            finished = true;
            break;
        }
        let Ok(chunk) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if let Some(e) = chunk.get("error") {
            let code = e.get("code").and_then(Value::as_u64).unwrap_or(500) as u16;
            let why = e.get("message").and_then(Value::as_str).unwrap_or("");
            return Err(match code {
                401 | 403 => Failure::Refused,
                429 => Failure::Limit {
                    wait: None,
                    daily: says_daily(why),
                },
                _ => Failure::Status(code, short(why, t.endpoint.key.as_ref())),
            });
        }
        let Some(choice) = chunk.get("choices").and_then(|c| c.get(0)) else {
            continue;
        };
        let delta = choice.get("delta").unwrap_or(&Value::Null);
        if let Some(s) = delta.get("content").and_then(Value::as_str)
            && !s.is_empty()
        {
            out.text.push_str(s);
            emit(Event::Delta(s.to_owned()));
        }
        for tc in delta
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = tc
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let at = match tc.get("index").and_then(Value::as_u64) {
                Some(i) => i as usize,
                // No index: a new id starts a call, anything else continues the last.
                None if id.is_some() || out.calls.is_empty() => out.calls.len(),
                None => out.calls.len() - 1,
            };
            while out.calls.len() <= at.min(63) {
                out.calls.push(Call {
                    id: String::new(),
                    name: String::new(),
                    args: String::new(),
                });
            }
            let call = &mut out.calls[at.min(63)];
            if let Some(id) = id {
                call.id = id.to_owned();
            }
            if let Some(f) = tc.get("function") {
                if let Some(n) = f.get("name").and_then(Value::as_str) {
                    let room = MAX_TOOL_NAME.saturating_sub(call.name.chars().count());
                    call.name.extend(n.chars().take(room));
                }
                if let Some(a) = f.get("arguments").and_then(Value::as_str) {
                    call.args.push_str(a);
                }
            }
        }
        if choice.get("finish_reason").is_some_and(|f| !f.is_null()) {
            finished = true;
        }
    }
    // A stream that ended with neither a finish nor anything read was cut at the start.
    if !finished && out.text.is_empty() && out.calls.is_empty() {
        return Err(Failure::Broken(Broken::CutOff));
    }
    out.calls.retain(|c| !c.name.is_empty());
    for (n, c) in out.calls.iter_mut().enumerate() {
        if c.id.is_empty() {
            c.id = format!("call_{n}");
        }
    }
    Ok(out)
}

/// `stream_once`, waiting out one `429` whose `Retry-After` is short.
fn with_retry(
    t: &Turn,
    messages: &[Value],
    with_tools: bool,
    retried: &mut bool,
    emit: &mut dyn FnMut(Event),
) -> Result<Streamed, Failure> {
    loop {
        match stream_once(t, messages, with_tools, emit) {
            Err(Failure::Limit { wait: Some(s), .. }) if !*retried && s <= MAX_WAIT => {
                *retried = true;
                emit(Event::Waiting(s));
                let until = std::time::Instant::now() + Duration::from_secs(s);
                while std::time::Instant::now() < until {
                    if t.cancel.load(Ordering::Relaxed) {
                        return Err(Failure::Cancelled);
                    }
                    if std::time::Instant::now() >= t.deadline {
                        return Err(Failure::TimedOut);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            other => return other,
        }
    }
}

/// Runs the loop. `messages` starts with the system message and ends with the player's
/// question; the model's answers and the tool results are added to it, so the next question
/// continues the chat. `run_tool` runs a tool for the model and gives its raw result; it is
/// redacted here, before it joins the conversation.
pub fn run_turn(
    t: &Turn,
    messages: &mut Vec<Value>,
    run_tool: &mut dyn FnMut(&str, &Value) -> Result<Value, String>,
    emit: &mut dyn FnMut(Event),
) -> Result<Finish, Failure> {
    let (mut retried, mut bad_json, mut with_tools) = (false, false, true);
    let mut requests = 0;
    let mut step = 0;
    loop {
        let last = step >= t.steps;
        if last && with_tools {
            emit(Event::StepCap(t.steps));
            messages.push(json!({ "role": "user", "content": STEP_NOTE }));
        }
        fit(messages, t.max_chars);
        requests += 1;
        emit(Event::Request);
        let got = match with_retry(t, messages, with_tools && !last, &mut retried, emit) {
            Err(Failure::NoTools) if with_tools => {
                with_tools = false;
                emit(Event::AnswerOnly);
                continue;
            }
            other => other?,
        };
        let mut msg = json!({ "role": "assistant", "content": got.text });
        if !got.calls.is_empty() && !last {
            msg["tool_calls"] = Value::Array(
                got.calls
                    .iter()
                    .map(|c| {
                        json!({ "id": c.id, "type": "function",
                                     "function": { "name": c.name, "arguments": c.args } })
                    })
                    .collect(),
            );
        }
        messages.push(msg);
        if got.calls.is_empty() || last || !with_tools {
            return Ok(Finish {
                requests,
                capped: last && step > 0,
            });
        }
        for c in &got.calls {
            if t.cancel.load(Ordering::Relaxed) {
                return Err(Failure::Cancelled);
            }
            emit(Event::Tool {
                id: c.id.clone(),
                name: c.name.clone(),
                args: c.args.clone(),
            });
            let args = match c.args.trim() {
                "" => Ok(json!({})),
                a => serde_json::from_str::<Value>(a)
                    .map_err(|e| e.to_string())
                    .and_then(|v| match v.is_object() {
                        true => Ok(v),
                        false => Err("the arguments must be a JSON object".to_owned()),
                    }),
            };
            let result = match args {
                Ok(args) => run_tool(&c.name, &args),
                Err(why) => {
                    // The model gets one chance to resend; a second broken call ends the turn.
                    if bad_json {
                        return Err(Failure::Broken(Broken::BadToolCalls));
                    }
                    bad_json = true;
                    Err(format!(
                        "The arguments were not valid JSON ({why}). Send the call again with one JSON object."
                    ))
                }
            };
            let ok = result.is_ok();
            let given = {
                let mut r = t.redactor.lock().unwrap_or_else(|e| e.into_inner());
                tools::result_for_model(&mut r, result)
            };
            let content = given.to_string();
            emit(Event::ToolDone {
                id: c.id.clone(),
                ok,
                note: note_of(&given),
            });
            messages.push(json!({ "role": "tool", "tool_call_id": c.id, "content": content }));
        }
        step += 1;
    }
}

/// A result in a line, for the transcript and for shrinking old results.
pub fn note_of(result: &Value) -> String {
    if let Some(e) = result.get("error").and_then(Value::as_str) {
        return e.chars().take(120).collect();
    }
    let text = result.to_string();
    let n = text.chars().count();
    match n {
        0..=100 => text,
        _ => format!(
            "{}… ({n} characters)",
            text.chars().take(100).collect::<String>()
        ),
    }
}

fn size(messages: &[Value]) -> usize {
    messages
        .iter()
        .map(|m| {
            m.get("content")
                .and_then(Value::as_str)
                .map_or(0, |c| c.chars().count())
                + 60
        })
        .sum()
}

/// Holds a request under `max` characters: older tool results become one line first, then the
/// oldest whole exchanges go. The system message and the last question stay.
pub fn fit(messages: &mut Vec<Value>, max: usize) {
    if size(messages) <= max {
        return;
    }
    // The player's last question; RimHub's own step note after it doesn't count.
    let last_user = messages
        .iter()
        .rposition(|m| m["role"] == "user" && m["content"] != STEP_NOTE)
        .unwrap_or(0);
    for m in messages.iter_mut().take(last_user) {
        if m["role"] == "tool" {
            let text = m["content"].as_str().unwrap_or("");
            if text.chars().count() > 160 {
                let v = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
                m["content"] = json!(format!("(earlier result, shortened) {}", note_of(&v)));
            }
        }
    }
    // Then whole exchanges, from the oldest user message on, never the system message.
    let mut last_user = last_user;
    while size(messages) > max {
        let Some(first) = messages.iter().position(|m| m["role"] == "user") else {
            break;
        };
        let next = messages
            .iter()
            .skip(first + 1)
            .position(|m| m["role"] == "user" && m["content"] != STEP_NOTE)
            .map(|p| p + first + 1);
        match next {
            Some(n) if n <= last_user => {
                messages.drain(first..n);
                last_user -= n - first;
            }
            _ => break,
        }
    }
    // Last, this question's own tool results, oldest first, until it fits.
    for i in last_user..messages.len() {
        if size(messages) <= max {
            break;
        }
        if messages[i]["role"] == "tool" {
            let text = messages[i]["content"].as_str().unwrap_or("");
            if text.chars().count() > 400 {
                let v = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
                messages[i]["content"] = json!(format!("(shortened to fit) {}", note_of(&v)));
            }
        }
    }
}
