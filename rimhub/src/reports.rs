//! Telling other players which mods worked: the report, what is kept about it, and sending it.
//!
//! **The report** (`Report`, works-on.md section 4) is built from the open survey's draft: only
//! the mods answered Worked or Didn't work, ids folded, never the base game or its expansions,
//! never a name or a path. "Review what will be sent" builds it once, pretty-printed; that exact
//! text is shown, and that exact text is what is queued and posted, byte for byte. Sending
//! rebuilds it and refuses unless it is the text that was reviewed.
//!
//! **What is kept** is `<data>/RimHub/reports.json` (`Store`): the anonymous install key, what
//! was sent (bounded, oldest dropped) and the outbox of reports not yet taken by the server
//! (at most 50). It is written off the window's thread.
//!
//! **Sending** is a `Sender`: `Web` (ureq, on a thread), `Fake` (records what it is given, for
//! tests and made-up mods) or `Unavailable`. Nothing is sent with `Prefs::reports_url` empty.
//! Failures that may pass (no connection, 429, 503, 5xx) stay in the outbox and are tried again
//! on the next send and at start, honouring `Retry-After` (at most a day); 400, 413 and 415 are
//! final: the report is dropped and the server's `why` shown as given (works-on.md section 3).

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender as Channel, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::app::{Action, App};
use crate::language::tr;
use crate::session::Answer;
use crate::{tr, tr_n};

/// `schema` in every report.
pub const SCHEMA: u32 = 1;
/// Reports kept to be sent again.
pub const OUTBOX_MAX: usize = 50;
/// This run's sends the send queue lists.
pub const SENDS_MAX: usize = 8;
/// Answers remembered as sent; the oldest go first.
pub const SENT_MAX: usize = 2_000;
/// Local answers waiting to be reviewed and sent; the oldest go first.
pub const PENDING_MAX: usize = 2_000;
/// Answers in one report, and the bytes of its body: the server's limits.
pub const MAX_ANSWERS: usize = 1_000;
pub const MAX_BODY: usize = 256 * 1024;
/// The longest a `Retry-After` is believed.
pub const RETRY_CAP: u64 = 24 * 60 * 60;
/// RimHub's own file for all of this, under `brand::FOLDER`.
pub const FILE: &str = "reports.json";

// ---------------------------------------------------------------------------------------------
// The report

/// A report as the server takes it. Every field is required (the two nullable ones are `null`,
/// never left out) and unknown ones are refused, so nothing is ever added casually.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub schema: u32,
    /// `b64url(sha256(install key))`: 43 characters.
    pub install: String,
    /// Major.minor: what figures are counted by.
    pub game: String,
    pub game_build: String,
    pub rimhub: String,
    pub answers: Vec<Reported>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reported {
    /// Folded.
    pub package_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub workshop_id: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub mod_version: Option<String>,
    pub worked: bool,
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// `^[1-9][0-9]?\.[0-9]{1,2}$`
fn game_ok(game: &str) -> bool {
    let Some((major, minor)) = game.split_once('.') else {
        return false;
    };
    digits(major)
        && major.len() <= 2
        && !major.starts_with('0')
        && digits(minor)
        && minor.len() <= 2
}

/// `^[0-9]{1,3}(\.[0-9]{1,6}){1,3}$`, at most 16 characters.
fn build_ok(build: &str) -> bool {
    let mut parts = build.split('.');
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    build.len() <= 16
        && digits(first)
        && first.len() <= 3
        && (1..=3).contains(&rest.len())
        && rest.iter().all(|p| digits(p) && p.len() <= 6)
}

/// `^[a-z0-9][a-z0-9._-]{0,99}$`, and not the game's own.
fn package_ok(id: &str) -> bool {
    let mut chars = id.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.len() <= 100
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
        && !id.starts_with("ludeon.rimworld")
}

/// The server's rules for a report (works-on-server.md 4.1), checked before anything is queued
/// so that a client bug shows here rather than as a 400. The first failure wins.
pub fn check(r: &Report) -> Result<(), String> {
    let bad = |what: String| Err(tr!("RimHub can't send this report: {}", what));
    if r.schema != SCHEMA {
        return bad("schema".into());
    }
    let hash_ok = r.install.len() == 43
        && URL_SAFE_NO_PAD
            .decode(&r.install)
            .is_ok_and(|raw| raw.len() == 32);
    if !hash_ok {
        return bad("install".into());
    }
    if !game_ok(&r.game) {
        return bad("game".into());
    }
    if !build_ok(&r.game_build) {
        return bad("game_build".into());
    }
    if r.rimhub.is_empty()
        || r.rimhub.len() > 24
        || !r
            .rimhub
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c))
    {
        return bad("rimhub".into());
    }
    if r.answers.is_empty() || r.answers.len() > MAX_ANSWERS {
        return bad("answers".into());
    }
    let mut seen = std::collections::HashSet::new();
    for (at, a) in r.answers.iter().enumerate() {
        let n = at + 1;
        if !package_ok(&a.package_id) || !seen.insert(a.package_id.as_str()) {
            return bad(format!("package_id of answer {n}"));
        }
        if a.workshop_id
            .as_deref()
            .is_some_and(|w| !digits(w) || w.len() > 20)
        {
            return bad(format!("workshop_id of answer {n}"));
        }
        if a.mod_version.as_deref().is_some_and(|v| !valid_version(v)) {
            return bad(format!("mod_version of answer {n}"));
        }
    }
    Ok(())
}

pub fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.chars().count() <= 64 && !v.chars().any(char::is_control) && v == v.trim()
}

/// A mod's `modVersion` as a report carries it: trimmed, printable, at most 64 characters, and
/// `None` when nothing is left.
pub fn clean_version(v: &str) -> Option<String> {
    let v: String = v
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect::<String>()
        .trim()
        .to_owned();
    (!v.is_empty()).then_some(v)
}

/// The text of a report: two-space JSON, which is what is shown and what is posted.
pub fn render(r: &Report) -> String {
    serde_json::to_string_pretty(r).unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// What is kept

/// Reports the server took, as the player said them: what the hints are made of.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub time: u64,
    pub game: String,
    /// Folded package ID and whether it worked.
    pub answers: Vec<(String, bool)>,
    /// The folded package ID -> mod version each answer was given for; an empty string is a
    /// mod that listed none. No entry means an answer kept by an older build.
    #[serde(default)]
    pub mod_versions: HashMap<String, String>,
}

/// A local answer waiting to be reviewed and sent, or made while no game was running. Kept by
/// folded package ID and RimWorld version, with the mod version it was given for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingAnswer {
    pub package_id: String,
    pub game: String,
    pub worked: bool,
    #[serde(default)]
    pub mod_version: String,
    #[serde(default)]
    pub workshop_id: String,
    #[serde(default)]
    pub time: u64,
}

/// Where a mod's answer stands for the current RimWorld version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkState {
    /// Marked locally; not reviewed and sent yet.
    Pending { worked: bool },
    /// Reviewed and pressed Send, still in the outbox waiting for the server.
    Waiting { worked: bool },
    /// Taken by the server.
    Sent { worked: bool },
}

/// Whether the mod's menu and Details offer to mark it: it doesn't say it supports the current
/// RimWorld version, or it has a mark already, to change or take back. Core and DLC never.
pub fn markable(s: &App, uid: u32) -> bool {
    s.mods.get(uid).is_some_and(|m| {
        !crate::model::is_official(m)
            && (m.latest_game.is_empty()
                || s.mods.is_outdated(&m.latest_game)
                || mark_state(s, uid).is_some())
    })
}

impl MarkState {
    pub fn worked(self) -> bool {
        match self {
            MarkState::Pending { worked }
            | MarkState::Waiting { worked }
            | MarkState::Sent { worked } => worked,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            MarkState::Pending { worked: true } => "pending-worked",
            MarkState::Pending { worked: false } => "pending-didnt",
            MarkState::Waiting { worked: true } => "waiting-worked",
            MarkState::Waiting { worked: false } => "waiting-didnt",
            MarkState::Sent { worked: true } => "sent-worked",
            MarkState::Sent { worked: false } => "sent-didnt",
        }
    }
}

/// A report waiting to go: its exact body, and when to try next.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queued {
    pub id: u64,
    pub time: u64,
    pub game: String,
    pub answers: usize,
    pub body: String,
    /// Seconds since 1970; 0 is now.
    pub next_try: u64,
    pub tries: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    /// The install key: 32 random bytes, URL-safe base64. Empty until the first review.
    pub key: String,
    pub sent: Vec<Sent>,
    pub outbox: Vec<Queued>,
    /// Local answers marked by hand or given in a survey, not sent yet.
    #[serde(default)]
    pub pending: Vec<PendingAnswer>,
}

impl Store {
    /// The pending answer for `package_id` on `game`, if there is one.
    pub fn pending_for(&self, package_id: &str, game: &str) -> Option<&PendingAnswer> {
        self.pending
            .iter()
            .rev()
            .find(|p| p.package_id == package_id && p.game == game)
    }

    /// Sets the pending answer, replacing an older one for the same mod and game.
    pub fn set_pending(&mut self, answer: PendingAnswer) -> bool {
        let same = |p: &PendingAnswer| p.package_id == answer.package_id && p.game == answer.game;
        if let Some(at) = self.pending.iter().rposition(same) {
            if self.pending[at] == answer {
                return false;
            }
            self.pending.remove(at);
        }
        self.pending.push(answer);
        self.trim();
        true
    }

    /// Removes the pending answer for `package_id` on `game`; whether there was one.
    pub fn remove_pending(&mut self, package_id: &str, game: &str) -> bool {
        let before = self.pending.len();
        self.pending
            .retain(|p| !(p.package_id == package_id && p.game == game));
        before != self.pending.len()
    }

    /// The newest sent answer for `package_id` on `game` that was given for `version`.
    pub fn sent_answer(&self, package_id: &str, game: &str, version: &str) -> Option<bool> {
        let version = clean_version(version).unwrap_or_default();
        for sent in self.sent.iter().rev() {
            if sent.game != game {
                continue;
            }
            let Some(worked) = sent
                .answers
                .iter()
                .find(|(id, _)| id == package_id)
                .map(|(_, worked)| *worked)
            else {
                continue;
            };
            if let Some(then) = sent.mod_versions.get(package_id)
                && *then != version
            {
                continue;
            }
            return Some(worked);
        }
        None
    }

    /// Whether `package_id` on `game` was already sent with this answer and version.
    pub fn sent_exact(&self, package_id: &str, game: &str, worked: bool, version: &str) -> bool {
        self.sent_answer(package_id, game, version) == Some(worked)
    }
}

fn random_key() -> Result<String, String> {
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|_| tr("Couldn't make an install ID").to_owned())?;
    Ok(URL_SAFE_NO_PAD.encode(key))
}

impl Store {
    /// The hash reports carry: `b64url(sha256(key))`. `None` before there is a key.
    pub fn hash(&self) -> Option<String> {
        let raw = URL_SAFE_NO_PAD.decode(&self.key).ok()?;
        (raw.len() == 32).then(|| URL_SAFE_NO_PAD.encode(Sha256::digest(&raw)))
    }

    /// Makes the key if there is none. Whether one was made.
    fn ensure_key(&mut self) -> Result<bool, String> {
        if self.hash().is_some() {
            return Ok(false);
        }
        self.key = random_key()?;
        Ok(true)
    }

    /// Keeps the bounds: 2,000 answers remembered, 50 reports waiting, 2,000 marks kept.
    fn trim(&mut self) {
        let mut total: usize = self.sent.iter().map(|s| s.answers.len()).sum();
        while total > SENT_MAX && !self.sent.is_empty() {
            total -= self.sent.remove(0).answers.len();
        }
        while self.outbox.len() > OUTBOX_MAX {
            self.outbox.remove(0);
        }
        while self.pending.len() > PENDING_MAX {
            self.pending.remove(0);
        }
    }

    pub(crate) fn read(dir: &std::path::Path) -> Store {
        // Stored bodies are JSON strings, with room for escaping and the sent-answer history.
        const MAX_FILE: u64 = (OUTBOX_MAX * MAX_BODY * 2 + 1024 * 1024) as u64;
        let mut text = String::new();
        let mut store: Store = std::fs::File::open(dir.join(FILE))
            .ok()
            .and_then(|file| file.take(MAX_FILE + 1).read_to_string(&mut text).ok())
            .filter(|&bytes| bytes as u64 <= MAX_FILE)
            .and_then(|_| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        store.trim();
        store
    }
}

// ---------------------------------------------------------------------------------------------
// Senders

/// Why a request didn't go through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The status, when the server answered at all.
    pub status: Option<u16>,
    /// Said as the server said it, or as a player would understand it.
    pub why: String,
    /// Worth trying again: no connection, 429, 503, 5xx. 400, 413 and 415 are final.
    pub retry: bool,
    /// Seconds the server asked to wait (`Retry-After`), not yet capped.
    pub retry_after: Option<u64>,
}

/// Where reports go. `url` is the full address of the endpoint.
pub trait Sender: Send + Sync {
    /// `POST /v1/reports`: how many answers the server processed.
    fn post(&self, url: &str, body: &str) -> Result<u64, Failure>;
    /// `DELETE /v1/installs/me` with the raw key in `X-Install-Key`: how many answers it removed.
    fn delete(&self, url: &str, key: &str) -> Result<u64, Failure>;
    /// `GET /healthz`: whether the server answered 200. Asked when the player sets the address.
    fn health(&self, url: &str) -> bool;
}

/// The error body every non-2xx has: `{ "error", "why", "retry_after" }`.
#[derive(Deserialize, Default)]
struct ErrorBody {
    #[serde(default)]
    why: String,
    #[serde(default)]
    retry_after: Option<u64>,
}

/// What an answer means (works-on.md section 3): 200 is taken, 400, 413 and 415 are final, and
/// everything else may pass.
fn interpret(status: u16, header: Option<&str>, body: &str, count: &str) -> Result<u64, Failure> {
    if status == 200
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(body)
        && let Some(n) = value.get(count).and_then(|n| n.as_u64())
    {
        return Ok(n);
    }
    let error: ErrorBody = serde_json::from_str(body).unwrap_or_default();
    let retry = !matches!(status, 400 | 413 | 415);
    let retry_after = header
        .and_then(|h| h.trim().parse::<u64>().ok())
        .or(error.retry_after);
    let why = if error.why.trim().is_empty() {
        tr!("the server answered {}", status)
    } else {
        error.why
    };
    Err(Failure {
        status: Some(status),
        why,
        retry,
        retry_after,
    })
}

/// The real server, over HTTP.
pub struct Web;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .max_redirects(0)
        // Every status is read: the error body says why.
        .http_status_as_error(false)
        .build()
        .into()
}

fn read(
    sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    count: &str,
) -> Result<u64, Failure> {
    match sent {
        Ok(mut response) => {
            let status = response.status().as_u16();
            let header = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let body = response
                .body_mut()
                .with_config()
                .limit(64 * 1024)
                .read_to_string()
                .unwrap_or_default();
            interpret(status, header.as_deref(), &body, count)
        }
        Err(_) => Err(Failure {
            status: None,
            why: tr("no connection").into(),
            retry: true,
            retry_after: None,
        }),
    }
}

impl Sender for Web {
    fn post(&self, url: &str, body: &str) -> Result<u64, Failure> {
        read(
            agent()
                .post(url)
                .content_type("application/json")
                .send(body),
            "accepted",
        )
    }

    fn delete(&self, url: &str, key: &str) -> Result<u64, Failure> {
        read(
            agent().delete(url).header("X-Install-Key", key).call(),
            "deleted",
        )
    }

    fn health(&self, url: &str) -> bool {
        // Short: the player is looking at the field, waiting for the check.
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(5)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        agent
            .get(url)
            .call()
            .is_ok_and(|response| response.status().as_u16() == 200)
    }
}

/// Says why nothing can be sent.
pub struct Unavailable(pub String);

impl Sender for Unavailable {
    fn post(&self, _: &str, _: &str) -> Result<u64, Failure> {
        Err(self.failure())
    }

    fn delete(&self, _: &str, _: &str) -> Result<u64, Failure> {
        Err(self.failure())
    }

    fn health(&self, _: &str) -> bool {
        false
    }
}

impl Unavailable {
    fn failure(&self) -> Failure {
        Failure {
            status: None,
            why: self.0.clone(),
            retry: true,
            retry_after: None,
        }
    }
}

/// Records what it is given and answers from a script (or, with none left, as a server would:
/// every answer taken). Tests and made-up mods use it, so they never reach a network.
#[derive(Default)]
pub struct Fake {
    /// `(url, body)` of each report posted.
    pub posted: Mutex<Vec<(String, String)>>,
    /// `(url, key)` of each deletion.
    pub deleted: Mutex<Vec<(String, String)>>,
    /// What the next posts answer; empty means "taken".
    pub replies: Mutex<VecDeque<Result<u64, Failure>>>,
    pub delete_replies: Mutex<VecDeque<Result<u64, Failure>>>,
    /// Each health check's address, in the order asked.
    pub checked: Mutex<Vec<String>>,
    /// Addresses whose health check fails; every other one answers 200.
    pub down: Mutex<Vec<String>>,
}

impl Sender for Fake {
    fn post(&self, url: &str, body: &str) -> Result<u64, Failure> {
        self.posted
            .lock()
            .unwrap()
            .push((url.to_owned(), body.to_owned()));
        let taken = serde_json::from_str::<Report>(body).map_or(0, |r| r.answers.len() as u64);
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(taken))
    }

    fn delete(&self, url: &str, key: &str) -> Result<u64, Failure> {
        self.deleted
            .lock()
            .unwrap()
            .push((url.to_owned(), key.to_owned()));
        self.delete_replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(0))
    }

    fn health(&self, url: &str) -> bool {
        self.checked.lock().unwrap().push(url.to_owned());
        !self.down.lock().unwrap().iter().any(|d| d == url)
    }
}

/// `base` + `path`, whatever slashes the player typed.
pub fn endpoint(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim().trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

// ---------------------------------------------------------------------------------------------
// State

/// What "Review what will be sent" showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reviewed {
    /// The report's exact text.
    pub body: String,
    /// "Better Pawns: worked", in the order of the report.
    pub lines: Vec<(String, bool)>,
    /// Built from the answers page rather than an open game's survey, so Send rebuilds the same.
    pub page: bool,
}

/// A report sent this run, as the send queue under the top bar's indicator lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// The report's `Queued::id`.
    pub id: u64,
    /// "Better Pawns: worked", as the review showed them.
    pub lines: Vec<(String, bool)>,
    pub state: Delivery,
}

/// Where a sent report is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Going out on a thread.
    Sending,
    /// The server took it.
    Sent,
    /// Kept in the outbox to go later, and why.
    Waiting(String),
    /// The server refused it for good, as it said.
    Refused(String),
}

impl Delivery {
    pub fn key(&self) -> &'static str {
        match self {
            Delivery::Sending => "sending",
            Delivery::Sent => "sent",
            Delivery::Waiting(_) => "waiting",
            Delivery::Refused(_) => "refused",
        }
    }
}

/// What a thread found out about a batch of waiting reports.
struct Landed {
    /// By `Queued::id`, in order; a failure that may pass ends the batch.
    results: Vec<(u64, Result<u64, Failure>)>,
}

/// What the reports server said when its address was set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Checking,
    Answered,
    Failed,
}

impl Health {
    pub fn key(self) -> &'static str {
        match self {
            Health::Checking => "checking",
            Health::Answered => "answered",
            Health::Failed => "failed",
        }
    }
}

/// The check of the address the player last set. `id` tells a reply for an older setting,
/// even of the same address, from the current one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCheck {
    pub id: u64,
    pub url: String,
    pub health: Health,
}

/// A health reply: the check's id, and whether the server answered 200.
type Reply = (u64, bool);

pub struct Reports {
    /// RimHub's folder; `None` keeps everything for this run only.
    pub dir: Option<PathBuf>,
    sender: Arc<dyn Sender>,
    pub store: Store,
    /// The review on show: the survey's panel shows it instead of the list.
    pub reviewing: Option<Reviewed>,
    /// This run's sends, oldest first, for the send queue. Sent and refused ones stay until the
    /// player clears them; at most `SENDS_MAX`.
    pub sends: Vec<Receipt>,
    /// The send queue's popover under the top bar's indicator is open.
    pub queue_open: bool,
    /// Why the last send didn't go through, until one does.
    pub problem: Option<String>,
    /// The address being typed in Settings.
    pub url_edit: rune::TextEdit,
    /// The answers page's search.
    pub search: rune::TextEdit,
    /// Whether the address set last answered; `None` until one is set, and once it is cleared.
    pub check: Option<ServerCheck>,
    /// Health replies by check id, from threads.
    checks: Option<(Channel<Reply>, Receiver<Reply>)>,
    checks_made: u64,
    sending: Option<Receiver<Landed>>,
    forgetting: Option<Receiver<(String, Result<u64, Failure>)>>,
    writer: Option<Channel<(PathBuf, String)>>,
    started: bool,
}

impl Default for Reports {
    fn default() -> Self {
        Reports::with(Arc::new(Fake::default()))
    }
}

impl Reports {
    pub fn with(sender: Arc<dyn Sender>) -> Reports {
        Reports {
            dir: None,
            sender,
            store: Store::default(),
            reviewing: None,
            sends: Vec::new(),
            queue_open: false,
            problem: None,
            url_edit: rune::TextEdit::new(""),
            search: rune::TextEdit::new(""),
            check: None,
            checks: None,
            checks_made: 0,
            sending: None,
            forgetting: None,
            writer: None,
            started: false,
        }
    }

    #[cfg(test)]
    pub fn use_sender(&mut self, sender: Arc<dyn Sender>) {
        self.sender = sender;
    }

    /// The anonymised install hash Settings shows.
    pub fn hash(&self) -> Option<String> {
        self.store.hash()
    }

    pub fn busy(&self) -> bool {
        self.sending.is_some() || self.forgetting.is_some()
    }

    /// Writes `reports.json`: on a thread of its own when there is a window, so the disk is
    /// never waited for, and one at a time so an older write can't land after a newer one.
    fn save(&mut self, threaded: bool) {
        let Some(dir) = &self.dir else { return };
        let Ok(text) = serde_json::to_string_pretty(&self.store) else {
            return;
        };
        let job = (dir.join(FILE), text);
        let write = |(path, text): (PathBuf, String)| {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = rimstack_core::base::atomic_file::write(&path, text);
        };
        if !threaded {
            return write(job);
        }
        if self.writer.is_none() {
            let (tx, rx) = channel::<(PathBuf, String)>();
            std::thread::spawn(move || {
                while let Ok(mut latest) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        latest = newer;
                    }
                    write(latest);
                }
            });
            self.writer = Some(tx);
        }
        if let Some(tx) = &self.writer {
            let _ = tx.send(job);
        }
    }

    /// Replaces the key, which also ends everything made with the old one.
    fn replace_key(&mut self, key: String) {
        self.store.key = key;
        self.store.outbox.clear();
        self.reviewing = None;
        self.sends.clear();
        self.problem = None;
    }
}

/// Sets reports up for this run, as downloads are set up.
///
/// - Made-up mods: a `Fake`, nothing kept.
/// - An installed game in the window: the real server, kept in RimHub's folder.
/// - An installed game headless: nothing sent, nothing read.
pub fn attach(s: &mut App, headless: bool) {
    if s.game.is_none() {
        return;
    }
    if headless {
        s.reports = Reports::with(Arc::new(Unavailable(
            tr("Reports are sent only from the window: headless runs never use the network").into(),
        )));
        return;
    }
    let (own, _) = crate::community::default_dirs();
    s.reports = Reports::with(Arc::new(Web));
    if let Some(dir) = own {
        s.reports.store = Store::read(&dir);
        s.reports.dir = Some(dir);
    }
    remember(s);
}

/// The answers sent, or waiting in the outbox, for `session`'s game since it was launched, by
/// folded package ID: whether each worked, the latest winning. `reports.json` keeps them, so a
/// survey opened again after RimHub restarts during the same game still knows them.
pub fn sent_for(s: &App, session: &crate::session::Session) -> HashMap<String, bool> {
    let mut found = HashMap::new();
    if session.game.is_empty() {
        return found;
    }
    let ours = |time: u64, game: &str| time >= session.time && game == session.game;
    for sent in s
        .reports
        .store
        .sent
        .iter()
        .filter(|x| ours(x.time, &x.game))
    {
        found.extend(sent.answers.iter().cloned());
    }
    for queued in s
        .reports
        .store
        .outbox
        .iter()
        .filter(|q| ours(q.time, &q.game))
    {
        if let Ok(report) = serde_json::from_str::<Report>(&queued.body) {
            found.extend(
                report
                    .answers
                    .iter()
                    .map(|a| (a.package_id.clone(), a.worked)),
            );
        }
    }
    found
}

/// What a queued report still waiting for the server says worked for `package_id` on `game`
/// at `version`, the newest winning.
pub fn outbox_answer(store: &Store, package_id: &str, game: &str, version: &str) -> Option<bool> {
    let version = clean_version(version).unwrap_or_default();
    for queued in store.outbox.iter().rev() {
        let Ok(report) = serde_json::from_str::<Report>(&queued.body) else {
            continue;
        };
        if report.game != game {
            continue;
        }
        if let Some(answer) = report.answers.iter().rev().find(|a| {
            a.package_id == package_id
                && clean_version(a.mod_version.as_deref().unwrap_or("")).unwrap_or_default()
                    == version
        }) {
            return Some(answer.worked);
        }
    }
    None
}

/// Whether a queued report carries this exact answer already.
pub fn outbox_has(
    store: &Store,
    package_id: &str,
    game: &str,
    worked: bool,
    version: &str,
) -> bool {
    outbox_answer(store, package_id, game, version) == Some(worked)
}

/// Where `uid`'s answer stands for the current RimWorld version: pending, waiting to send, sent,
/// or nothing. An answer for another mod version doesn't count for this one.
pub fn mark_state(s: &App, uid: u32) -> Option<MarkState> {
    let m = s.mods.get(uid)?;
    let key = crate::model::rule_key(m);
    let game = s.mods.current_game();
    let version = clean_version(&m.version).unwrap_or_default();
    if let Some(pending) = s.reports.store.pending_for(&key, &game)
        && clean_version(&pending.mod_version).unwrap_or_default() == version
    {
        return Some(MarkState::Pending {
            worked: pending.worked,
        });
    }
    if let Some(worked) = outbox_answer(&s.reports.store, &key, &game, &version) {
        return Some(MarkState::Waiting { worked });
    }
    s.reports
        .store
        .sent_answer(&key, &game, &version)
        .map(|worked| MarkState::Sent { worked })
}

/// How many local answers for the current RimWorld version are waiting to be reviewed and sent:
/// what the top bar's indicator counts.
pub fn pending_count(s: &App) -> usize {
    pending_mods(s).len()
}

/// The local answers `pending_count` counts, as the mod each is for and whether it worked, in
/// the order they were given.
pub fn pending_mods(s: &App) -> Vec<(u32, bool)> {
    let game = s.mods.current_game();
    s.reports
        .store
        .pending
        .iter()
        .filter(|p| p.game == game)
        .filter_map(|p| {
            let version = clean_version(&p.mod_version).unwrap_or_default();
            [crate::model::Side::Active, crate::model::Side::Inactive]
                .into_iter()
                .flat_map(|side| s.mods.list(side).iter().copied())
                .find(|&uid| {
                    s.mods.get(uid).is_some_and(|m| {
                        crate::model::rule_key(m) == p.package_id
                            && clean_version(&m.version).unwrap_or_default() == version
                    })
                })
                .map(|uid| (uid, p.worked))
        })
        .collect()
}

/// Answers in reports still waiting in the outbox: kept from a send that couldn't go yet, this
/// run or an earlier one.
pub fn waiting_count(s: &App) -> usize {
    s.reports.store.outbox.iter().map(|q| q.answers).sum()
}

/// Writes `reports.json` after a local change (a mark or a survey answer).
pub(crate) fn save_now(s: &mut App) {
    let threaded = s.waker.is_some();
    s.reports.save(threaded);
}

/// The hints: what was sent before, by mod and game.
fn remember(s: &mut App) {
    s.sessions.said.clear();
    for sent in &s.reports.store.sent {
        for (id, worked) in &sent.answers {
            s.sessions
                .said
                .insert((id.clone(), sent.game.clone()), *worked);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Building and reviewing

/// "1.6.4871 rev598" in Version.txt: the first word. Made-up mods have a made-up build.
fn game_build(s: &App, game: &str) -> String {
    match &s.game {
        None => format!("{game}.4633"),
        Some(g) => g
            .paths
            .full_game_version
            .as_deref()
            .and_then(|v| v.split_whitespace().next())
            .filter(|v| build_ok(v) && v.starts_with(&format!("{game}.")))
            .map_or_else(|| game.to_owned(), str::to_owned),
    }
}

/// The report for the open survey's draft or for the answers page's pending marks, and the
/// plain-language list of it. Makes the install key if there is none.
fn build(s: &mut App, page: bool) -> Result<(Report, Reviewed), String> {
    let (game, answers, lines) = if page {
        let game = s.mods.current_game();
        let mut names: HashMap<String, (String, String)> = HashMap::new();
        for side in [crate::model::Side::Active, crate::model::Side::Inactive] {
            for &uid in s.mods.list(side) {
                if let Some(m) = s.mods.get(uid)
                    && !m.id.trim().is_empty()
                {
                    names.insert(
                        crate::model::rule_key(m),
                        (
                            m.name.clone(),
                            clean_version(&m.version).unwrap_or_default(),
                        ),
                    );
                }
            }
        }
        let mut pending: Vec<PendingAnswer> = s
            .reports
            .store
            .pending
            .iter()
            .filter(|p| p.game == game)
            .cloned()
            .collect();
        pending.sort_by(|a, b| a.package_id.cmp(&b.package_id));
        let mut answers = Vec::new();
        let mut lines = Vec::new();
        let mut repeated = 0;
        for p in pending {
            // One report's worth; the rest stay pending for the next Send.
            if answers.len() == MAX_ANSWERS {
                break;
            }
            let Some((name, version)) = names.get(&p.package_id) else {
                continue;
            };
            if clean_version(&p.mod_version).unwrap_or_default() != *version {
                continue;
            }
            if !package_ok(&p.package_id) {
                continue;
            }
            if s.reports
                .store
                .sent_exact(&p.package_id, &game, p.worked, version)
                || outbox_has(&s.reports.store, &p.package_id, &game, p.worked, version)
            {
                repeated += 1;
                continue;
            }
            answers.push(Reported {
                package_id: p.package_id.clone(),
                workshop_id: Some(p.workshop_id.clone()).filter(|w| !w.is_empty()),
                mod_version: clean_version(&p.mod_version),
                worked: p.worked,
            });
            lines.push((name.clone(), p.worked));
        }
        if answers.is_empty() && repeated > 0 {
            return Err(tr("Nothing new to send: those answers were sent already").into());
        }
        if answers.is_empty() {
            return Err(tr("Nothing to send: mark at least one mod first").into());
        }
        (game, answers, lines)
    } else {
        let session = s
            .sessions
            .survey
            .as_ref()
            .ok_or_else(|| tr("There is no survey open").to_owned())?;
        if s.sessions.draft.answered() == 0 {
            return Err(tr("Nothing to send: every mod is set to don't know").into());
        }
        if session.game.is_empty() {
            return Err(tr("RimHub doesn't know which RimWorld version that game ran on").into());
        }
        let game = session.game.clone();
        let names: HashMap<String, String> = crate::session::rows(s)
            .iter()
            .filter(|r| s.mods.get(r.uid).is_some_and(|m| !m.id.trim().is_empty()))
            .map(|r| (r.key.clone(), r.name.clone()))
            .collect();
        let mut given: Vec<_> = s.sessions.draft.answers.iter().collect();
        given.sort_by(|a, b| a.0.cmp(b.0));
        let mut answers = Vec::new();
        let mut lines = Vec::new();
        let mut repeated = 0;
        for (key, g) in given {
            // Sent before for this game just as it is: the server already has it.
            if s.sessions.already_sent(key, g) {
                repeated += 1;
                continue;
            }
            let worked = match g.answer {
                Answer::Worked => true,
                Answer::Didnt => false,
                Answer::Unknown => continue,
            };
            // Survey row keys can fall back to a mod name, even when it looks like a package ID.
            let Some(name) = names.get(key).filter(|_| package_ok(key)) else {
                continue;
            };
            answers.push(Reported {
                package_id: key.clone(),
                workshop_id: Some(g.workshop_id.clone()).filter(|w| !w.is_empty()),
                mod_version: clean_version(&g.mod_version),
                worked,
            });
            lines.push((name.clone(), worked));
        }
        if answers.is_empty() && repeated > 0 {
            return Err(tr("Nothing new to send: those answers were sent already").into());
        }
        if answers.is_empty() {
            return Err(
                tr("Nothing to send: none of those mods has an ID the server takes").into(),
            );
        }
        (game, answers, lines)
    };
    // Daily limits are the server's to keep: a "later" from it leaves the report in the outbox.
    if answers.len() > MAX_ANSWERS {
        return Err(tr("That's too many answers for one report: at most 1,000").into());
    }
    let threaded = s.waker.is_some();
    if s.reports.store.ensure_key()? {
        s.reports.save(threaded);
    }
    let report = Report {
        schema: SCHEMA,
        install: s.reports.store.hash().unwrap_or_default(),
        game: game.clone(),
        game_build: game_build(s, &game),
        rimhub: env!("CARGO_PKG_VERSION").to_owned(),
        answers,
    };
    check(&report)?;
    let body = render(&report);
    if body.len() > MAX_BODY {
        return Err(tr("That report is too big to send: the server takes at most 256 KiB").into());
    }
    Ok((report, Reviewed { body, lines, page }))
}

fn server(s: &App) -> Option<String> {
    let url = s.settings.prefs.reports_url.trim();
    (!url.is_empty()).then(|| url.to_owned())
}

/// The check to show by the address field: only for the saved address, and only while the field
/// still says it, so an edit in progress isn't marked by an old answer.
pub fn shown_health(s: &App) -> Option<Health> {
    let saved = s.settings.prefs.reports_url.as_str();
    let typed = s.reports.url_edit.text.trim().trim_end_matches('/');
    s.reports
        .check
        .as_ref()
        .filter(|c| !saved.is_empty() && c.url == saved && typed == saved)
        .map(|c| c.health)
}

/// Asks the server at `url` for `/healthz`: on a thread when there is a window, whose answer
/// `poll` lands; headless, in place.
fn check_server(s: &mut App, url: &str) {
    // Counted apart from `check`, which clearing empties, so an id is never used twice.
    s.reports.checks_made += 1;
    let id = s.reports.checks_made;
    s.reports.check = Some(ServerCheck {
        id,
        url: url.to_owned(),
        health: Health::Checking,
    });
    let sender = s.reports.sender.clone();
    let target = endpoint(url, "healthz");
    let Some(waker) = s.waker.clone() else {
        let ok = sender.health(&target);
        checked(s, id, ok);
        return;
    };
    let tx = s.reports.checks.get_or_insert_with(channel).0.clone();
    std::thread::spawn(move || {
        let _ = tx.send((id, sender.health(&target)));
        waker();
    });
}

/// Lands a health reply. One for an older check (a newer address, or the field cleared since)
/// changes nothing. Whether it did.
fn checked(s: &mut App, id: u64, ok: bool) -> bool {
    let Some(check) = s.reports.check.as_mut().filter(|c| c.id == id) else {
        return false;
    };
    check.health = if ok { Health::Answered } else { Health::Failed };
    true
}

fn no_server() -> String {
    tr("No reports server is set. Add its address in Settings, Community data").into()
}

/// What was just sent, said once.
fn said_sent(n: usize) -> String {
    tr_n!(n, "Sent {} answer. Thank you", "Sent {} answers. Thank you")
}

// ---------------------------------------------------------------------------------------------
// Sending

/// Posts each waiting report in order, stopping at the first failure that may pass: the server
/// that said "later" to one will say it to the next.
fn post_all(sender: &dyn Sender, url: &str, items: Vec<Queued>) -> Landed {
    let mut results = Vec::new();
    for item in items {
        let result = sender.post(url, &item.body).and_then(|accepted| {
            if accepted == item.answers as u64 {
                Ok(accepted)
            } else {
                Err(Failure {
                    status: Some(200),
                    why: tr!("the server answered {}", 200),
                    retry: true,
                    retry_after: None,
                })
            }
        });
        let stop = result.as_ref().is_err_and(|f| f.retry);
        results.push((item.id, result));
        if stop {
            break;
        }
    }
    Landed { results }
}

/// How long to wait after a failure that may pass: what the server asked, or a minute that
/// doubles each time up to an hour; never more than a day.
fn wait(failure: &Failure, tries: u32) -> u64 {
    let own = 60u64 << tries.saturating_sub(1).min(6);
    failure.retry_after.unwrap_or(own.min(3_600)).min(RETRY_CAP)
}

/// Takes what a batch found out: kept, dropped, or tried again later. What to tell the player.
fn land(s: &mut App, landed: Landed) -> String {
    let now = crate::launches::now();
    let (mut taken, mut dropped, mut later): (usize, Vec<String>, Option<String>) =
        (0, Vec::new(), None);
    for (id, result) in landed.results {
        let Some(at) = s.reports.store.outbox.iter().position(|q| q.id == id) else {
            continue;
        };
        delivered(s, id, &result);
        match result {
            Ok(_) => {
                let queued = s.reports.store.outbox.remove(at);
                if let Ok(report) = serde_json::from_str::<Report>(&queued.body) {
                    let answers: Vec<(String, bool)> = report
                        .answers
                        .iter()
                        .map(|a| (a.package_id.clone(), a.worked))
                        .collect();
                    let mod_versions: HashMap<String, String> = report
                        .answers
                        .iter()
                        .map(|a| {
                            (
                                a.package_id.clone(),
                                clean_version(a.mod_version.as_deref().unwrap_or(""))
                                    .unwrap_or_default(),
                            )
                        })
                        .collect();
                    taken += answers.len();
                    s.reports.store.sent.push(Sent {
                        time: now,
                        game: report.game,
                        answers,
                        mod_versions,
                    });
                }
            }
            Err(failure) if !failure.retry => {
                let queued = s.reports.store.outbox.remove(at);
                // Not on the server, so not sent: those answers can be sent again.
                if let Ok(report) = serde_json::from_str::<Report>(&queued.body) {
                    let refused: Vec<(String, bool)> = report
                        .answers
                        .iter()
                        .map(|a| (a.package_id.clone(), a.worked))
                        .collect();
                    s.sessions.unmark_sent(&refused);
                    // Refused answers can be changed and sent again: put them back as pending
                    // unless an answer given since is already waiting.
                    for a in report.answers {
                        let key = (a.package_id.clone(), report.game.clone());
                        let existing = s.reports.store.pending_for(&key.0, &key.1).is_some();
                        if !existing {
                            s.reports.store.set_pending(PendingAnswer {
                                package_id: a.package_id,
                                game: report.game.clone(),
                                worked: a.worked,
                                mod_version: a.mod_version.unwrap_or_default(),
                                workshop_id: a.workshop_id.unwrap_or_default(),
                                time: now,
                            });
                        }
                    }
                }
                dropped.push(failure.why);
            }
            Err(failure) => {
                let queued = &mut s.reports.store.outbox[at];
                queued.tries += 1;
                queued.next_try = now + wait(&failure, queued.tries);
                later = Some(failure.why);
            }
        }
    }
    // Not reached in this batch: a report before it was told to wait, so it waits too.
    let outbox = &s.reports.store.outbox;
    for receipt in s
        .reports
        .sends
        .iter_mut()
        .filter(|r| r.state == Delivery::Sending && outbox.iter().any(|q| q.id == r.id))
    {
        receipt.state = Delivery::Waiting(match &later {
            Some(why) => tr!("Couldn't send them: {}. RimHub tries again later", why),
            None => tr("They go after the reports waiting before them").into(),
        });
    }
    s.reports.store.trim();
    remember(s);
    let threaded = s.waker.is_some();
    s.reports.save(threaded);
    s.reports.problem = later.clone();
    // The sentences, most important last: what the player must act on is read last.
    let mut said = Vec::new();
    if taken > 0 {
        said.push(said_sent(taken));
    }
    for why in dropped {
        said.push(tr!("The server didn't take your answers: {}", why));
    }
    if let Some(why) = later {
        said.push(tr!(
            "Couldn't send your answers: {}. They'll go next time",
            why
        ));
    }
    said.join(". ")
}

/// Notes in the send queue what became of report `id`.
fn delivered(s: &mut App, id: u64, result: &Result<u64, Failure>) {
    let Some(receipt) = s.reports.sends.iter_mut().find(|r| r.id == id) else {
        return;
    };
    receipt.state = match result {
        Ok(_) => Delivery::Sent,
        Err(failure) if !failure.retry => Delivery::Refused(failure.why.clone()),
        Err(failure) => Delivery::Waiting(tr!(
            "Couldn't send them: {}. RimHub tries again later",
            failure.why
        )),
    };
}

/// Starts sending whatever in the outbox is due, if an address is set and nothing is going out.
/// In a window it happens on a thread and `poll` lands it; headless, in place. Whether it began.
fn flush(s: &mut App) -> Option<String> {
    if s.reports.busy() {
        return None;
    }
    let base = server(s)?;
    let now = crate::launches::now();
    let due: Vec<Queued> = s
        .reports
        .store
        .outbox
        .iter()
        // The server keeps the latest answer, so a newer report must wait its turn.
        .take_while(|q| q.next_try <= now)
        .cloned()
        .collect();
    if due.is_empty() {
        return None;
    }
    let sender = s.reports.sender.clone();
    let url = endpoint(&base, "v1/reports");
    match &s.waker {
        Some(waker) => {
            let (tx, rx) = channel();
            let waker = waker.clone();
            std::thread::spawn(move || {
                let _ = tx.send(post_all(sender.as_ref(), &url, due));
                waker();
            });
            s.reports.sending = Some(rx);
            Some(tr("Sending your answers…").into())
        }
        None => {
            let landed = post_all(sender.as_ref(), &url, due);
            Some(land(s, landed))
        }
    }
}

pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    if !s.reports.started && s.waker.is_some() {
        // Reports a last run couldn't send go again now.
        s.reports.started = true;
        s.reports.url_edit = rune::TextEdit::new(s.settings.prefs.reports_url.as_str());
        if let Some(notice) = flush(s) {
            s.notice = notice;
            changed = true;
        } else if server(s).is_none() && !s.reports.store.outbox.is_empty() {
            s.notice = no_server();
            changed = true;
        }
    }
    while let Some((id, ok)) = s
        .reports
        .checks
        .as_ref()
        .and_then(|(_, rx)| rx.try_recv().ok())
    {
        changed |= checked(s, id, ok);
    }
    if let Some(landed) = s.reports.sending.as_ref().and_then(|rx| rx.try_recv().ok()) {
        s.reports.sending = None;
        s.notice = land(s, landed);
        changed = true;
    }
    if let Some((new_key, result)) = s
        .reports
        .forgetting
        .as_ref()
        .and_then(|rx| rx.try_recv().ok())
    {
        s.reports.forgetting = None;
        s.notice = match forgotten(s, new_key, result) {
            Ok(said) | Err(said) => said,
        };
        changed = true;
    }
    changed
}

/// The server's answer to "delete my answers": on success the key is replaced.
fn forgotten(s: &mut App, new_key: String, result: Result<u64, Failure>) -> Result<String, String> {
    match result {
        Ok(n) => {
            s.reports.replace_key(new_key);
            // Nothing is on the server to have said any more.
            s.reports.store.sent.clear();
            remember(s);
            let threaded = s.waker.is_some();
            s.reports.save(threaded);
            Ok(tr_n!(
                n as usize,
                "Deleted {} answer from the server and made a new install ID",
                "Deleted {} answers from the server and made a new install ID"
            ))
        }
        Err(failure) => Err(tr!(
            "Couldn't delete your answers: {}. Your install ID is unchanged; \"Forget without deleting\" replaces it anyway, and the old answers stay on the server",
            failure.why
        )),
    }
}

// ---------------------------------------------------------------------------------------------
// Actions

/// The privacy note (works-on.md section 6), as the paragraphs the confirmation shows.
pub fn privacy_note() -> Vec<String> {
    let mut lines = vec![
        tr("RimHub lets you say whether a mod worked on your RimWorld version: after a game you started from it when Ask after games is on, from a mod's menu or its About tab at any time, or on the answers page. Your answers are kept on this PC until you send or remove them. You choose an answer per mod, see exactly what will be sent, and nothing is sent until you press Send. Mods you leave unmarked aren't sent.").to_owned(),
        tr("What's sent: each answered mod's package ID and Workshop ID, its version number if it has one, your RimWorld version, and your answer. It also carries a random ID made by this copy of RimHub, so your answer counts once per mod.").to_owned(),
        tr("Never sent: your mod list, file paths, saves, logs, Steam name or ID. The server doesn't store your IP address. Answers are only shown added up with other players', and are kept for 4 years.").to_owned(),
        tr("Settings shows your anonymous install ID (a short code), so you can ask for your answers to be deleted: \"Forget my install ID\" can delete them straight away.").to_owned(),
    ];
    if !crate::brand::PRIVACY_NOTE_URL.is_empty() {
        lines.push(tr!(
            "How to ask for deletion or a takedown: {}",
            crate::brand::PRIVACY_NOTE_URL
        ));
    }
    lines
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::ReportsNote => {
            s.confirm = Some(crate::confirm::Ask {
                setting: None,
                title: tr("Telling other players which mods worked").into(),
                lines: privacy_note(),
                go_label: rimstack_core::base::translate::named("Turn on"),
                danger: false,
                go: Action::ReportsAsk { on: true },
                cancel: Action::ConfirmNo,
                dont_ask: false,
            });
            Ok(tr("Read this before turning on Ask after games").into())
        }
        Action::ReportsUrl { url } => {
            let url = url.trim().trim_end_matches('/');
            if url.is_empty() {
                s.settings.prefs.reports_url.clear();
                s.reports.url_edit = rune::TextEdit::new("");
                s.reports.check = None;
                s.settings.changed();
                return Ok(tr("Reports server cleared: nothing will be sent").into());
            }
            url::Url::parse(url)
                .ok()
                .filter(|u| {
                    matches!(u.scheme(), "http" | "https")
                        && u.has_host()
                        && u.query().is_none()
                        && u.fragment().is_none()
                        && u.username().is_empty()
                        && u.password().is_none()
                })
                .ok_or_else(|| {
                    tr!(
                        "{} isn't a web address (it should start with https://)",
                        url
                    )
                })?;
            s.settings.prefs.reports_url = url.to_owned();
            s.reports.url_edit = rune::TextEdit::new(url);
            s.settings.changed();
            let url = url.to_owned();
            check_server(s, &url);
            Ok(tr!("Reports go to {}", url))
        }
        Action::SurveyPreview => {
            let page = s.screen == crate::layout::Screen::Answers;
            let (_, reviewed) = build(s, page)?;
            let n = reviewed.lines.len();
            s.reports.reviewing = Some(reviewed);
            Ok(tr_n!(
                n,
                "This is exactly what will be sent: {} answer",
                "This is exactly what will be sent: {} answers"
            ))
        }
        Action::SurveyBack => {
            if s.reports.reviewing.take().is_none() {
                return Err(tr("Nothing is being reviewed").into());
            }
            Ok(tr("Back to the questions").into())
        }
        Action::SurveySend => send(s),
        Action::AnswersQueue { open } => {
            s.reports.queue_open = *open;
            Ok(String::new())
        }
        Action::AnswersQueueClear => {
            let before = s.reports.sends.len();
            s.reports
                .sends
                .retain(|r| matches!(r.state, Delivery::Sending | Delivery::Waiting(_)));
            if s.reports.sends.len() == before {
                return Err(tr("No finished sends to clear").into());
            }
            Ok(tr("Cleared the finished sends").into())
        }
        Action::ReportsForgetInstall { delete_first } => forget(s, *delete_first),
        Action::ReportsInstallHash { copy } => {
            let hash = s.reports.hash().ok_or_else(|| {
                tr("This copy of RimHub has no install ID yet: it makes one when you first review answers")
                    .to_owned()
            })?;
            if *copy {
                s.clipboard = Some(hash.clone());
            }
            Ok(hash)
        }
        _ => unreachable!("only report actions reach here"),
    }
}

fn send(s: &mut App) -> Result<String, String> {
    let Some(shown) = s.reports.reviewing.clone() else {
        return Err(tr("See what will be sent before sending").into());
    };
    // What is sent is what was shown: a draft changed since then has to be reviewed again.
    let (report, now) = build(s, shown.page)?;
    if now.body != shown.body {
        s.reports.reviewing = None;
        return Err(tr("See what will be sent before sending").into());
    }
    if s.reports.busy() {
        return Err(tr("Already sending").into());
    }
    // New to the outbox and to this run's sends, so the queue's line follows only this report.
    let id = s
        .reports
        .store
        .outbox
        .iter()
        .map(|q| q.id)
        .chain(s.reports.sends.iter().map(|r| r.id))
        .max()
        .map_or(1, |m| m + 1);
    s.reports.store.outbox.push(Queued {
        id,
        time: crate::launches::now(),
        game: report.game.clone(),
        answers: report.answers.len(),
        body: shown.body,
        next_try: 0,
        tries: 0,
    });
    let dropped = s.reports.store.outbox.len() > OUTBOX_MAX;
    s.reports.store.trim();
    // These answers are queued now: they are no longer local pending marks. A refusal puts
    // them back; a server failure keeps them in the outbox.
    for answer in &report.answers {
        let version = answer.mod_version.clone().unwrap_or_default();
        let matches = |p: &PendingAnswer| {
            p.package_id == answer.package_id
                && p.game == report.game
                && p.worked == answer.worked
                && clean_version(&p.mod_version).unwrap_or_default()
                    == clean_version(&version).unwrap_or_default()
        };
        if let Some(at) = s.reports.store.pending.iter().rposition(matches) {
            s.reports.store.pending.remove(at);
        }
    }
    let threaded = s.waker.is_some();
    s.reports.save(threaded);
    s.reports.reviewing = None;
    // Kept as sent for this game, so the same answers aren't sent again if the survey is opened
    // after the game ends.
    s.sessions
        .mark_sent(report.answers.iter().map(|a| a.package_id.as_str()));
    // The player stays where they pressed Send, back on the list or the questions; the send
    // queue under the top bar's indicator follows the report from here.
    s.reports.sends.push(Receipt {
        id,
        lines: shown.lines,
        state: Delivery::Sending,
    });
    // The oldest finished sends go first; ones still on their way are kept if they can be.
    while s.reports.sends.len() > SENDS_MAX {
        let at = s
            .reports
            .sends
            .iter()
            .position(|r| matches!(r.state, Delivery::Sent | Delivery::Refused(_)))
            .unwrap_or(0);
        s.reports.sends.remove(at);
    }
    s.sessions.draft.revision += 1;
    s.answers.revision += 1;
    let said = if server(s).is_none() {
        let why = no_server();
        if let Some(receipt) = s.reports.sends.last_mut() {
            receipt.state = Delivery::Waiting(why.clone());
        }
        format!("{}. {}", why, tr("Your answers will go next time"))
    } else {
        flush(s).unwrap_or_else(|| {
            if let Some(receipt) = s.reports.sends.last_mut() {
                receipt.state =
                    Delivery::Waiting(tr("They go after the reports waiting before them").into());
            }
            tr("Your answers will go next time").into()
        })
    };
    Ok(match dropped {
        true => tr!("{}. The oldest waiting report was dropped", said),
        false => said,
    })
}

fn forget(s: &mut App, delete_first: bool) -> Result<String, String> {
    let Some(key) = Some(s.reports.store.key.clone()).filter(|k| !k.is_empty()) else {
        return Ok(tr("This copy of RimHub has no install ID yet").into());
    };
    if s.reports.busy() {
        return Err(tr("Already sending").into());
    }
    let new_key = random_key()?;
    if !delete_first {
        s.reports.replace_key(new_key);
        s.reports.store.sent.clear();
        remember(s);
        let threaded = s.waker.is_some();
        s.reports.save(threaded);
        return Ok(tr(
            "Made a new install ID. Answers sent before stay on the server until they age out",
        )
        .into());
    }
    let base = server(s).ok_or_else(no_server)?;
    let sender = s.reports.sender.clone();
    let url = endpoint(&base, "v1/installs/me");
    match &s.waker {
        Some(waker) => {
            let (tx, rx) = channel();
            let waker = waker.clone();
            std::thread::spawn(move || {
                let _ = tx.send((new_key, sender.delete(&url, &key)));
                waker();
            });
            s.reports.forgetting = Some(rx);
            Ok(tr("Deleting your answers from the server…").into())
        }
        None => {
            let result = sender.delete(&url, &key);
            forgotten(s, new_key, result)
        }
    }
}

/// Reports in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    serde_json::json!({
        "reports_url": s.settings.prefs.reports_url,
        // What the field shows: null when nothing is, as for an edit not yet saved.
        "server_check": shown_health(s).map(Health::key),
        "install_hash": s.reports.hash(),
        "reviewing": s.reports.reviewing.as_ref().map(|r| serde_json::json!({
            "answers": r.lines.len(), "bytes": r.body.len(),
        })),
        "queue_open": s.reports.queue_open,
        "sends": s.reports.sends.iter().map(|r| serde_json::json!({
            "answers": r.lines.len(),
            "state": r.state.key(),
            "why": match &r.state {
                Delivery::Waiting(why) | Delivery::Refused(why) => Some(why.as_str()),
                Delivery::Sending | Delivery::Sent => None,
            },
        })).collect::<Vec<_>>(),
        "outbox": s.reports.store.outbox.iter().map(|q| serde_json::json!({
            "answers": q.answers, "game": q.game, "tries": q.tries, "next_try": q.next_try,
        })).collect::<Vec<_>>(),
        "sent_answers": s.reports.store.sent.iter().map(|x| x.answers.len()).sum::<usize>(),
        "pending_answers": pending_count(s),
        "problem": s.reports.problem,
        "busy": s.reports.busy(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Side, rule_key};
    use crate::session::{Given, Session};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const VALID: &str = include_str!("../tests/fixtures/reports/report-valid.json");
    const KEY: [u8; 32] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, 27, 28, 29, 30, 31,
    ];
    const BASE: &str = "https://reports.example";

    /// The files may be checked out with CRLF line ends.
    fn lf(text: &str) -> String {
        text.replace("\r\n", "\n")
    }

    fn fail(status: u16, why: &str, retry: bool, after: Option<u64>) -> Failure {
        Failure {
            status: Some(status),
            why: why.into(),
            retry,
            retry_after: after,
        }
    }

    /// A made-up game that just ended, a `Fake` server at `BASE`, and the survey open.
    fn surveyed() -> (App, Arc<Fake>, Vec<u32>) {
        let mut app = App::demo();
        let fake = Arc::new(Fake::default());
        app.reports.use_sender(fake.clone());
        app.apply(&Action::ReportsUrl { url: BASE.into() }).unwrap();
        app.apply(&Action::ReportsAsk { on: true }).unwrap();
        let uids: Vec<u32> = app.mods.list(Side::Active)[..6].to_vec();
        // The made-up mods have no package IDs of their own, which a report needs.
        let chosen = uids.clone();
        app.mods.learn(|uid, m| {
            let Some(at) = chosen.iter().position(|&u| u == uid) else {
                return false;
            };
            m.id = format!("madeup.mod{at}");
            true
        });
        open(&mut app, &uids);
        (app, fake, uids)
    }

    fn open(app: &mut App, uids: &[u32]) {
        let ids = uids
            .iter()
            .map(|&u| rule_key(app.mods.get(u).unwrap()))
            .collect();
        // Each its own game: answers sent unchanged for one game aren't sent again. Launched
        // after anything these tests send, as a new game is, so no earlier answer counts for it.
        static GAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1_000);
        app.sessions.prompt = Some(Session {
            time: crate::launches::now()
                + 100_000
                + GAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            ids,
            ended: 2_000,
            game: "1.6".into(),
            ..Session::default()
        });
        app.apply(&Action::SurveyOpen).unwrap();
    }

    fn answer(app: &mut App, uid: u32, answer: Answer) {
        app.apply(&Action::SurveyAnswer {
            target: format!("#{uid}"),
            answer,
        })
        .unwrap();
    }

    fn given(answer: Answer, version: &str, workshop: &str) -> Given {
        Given {
            answer,
            mod_version: version.into(),
            workshop_id: workshop.into(),
        }
    }

    /// Answers a mod, reviews and sends: one report through the outbox.
    fn send_one(app: &mut App, uid: u32) -> Result<String, String> {
        open(app, &[uid]);
        answer(app, uid, Answer::Worked);
        app.apply(&Action::SurveyPreview)?;
        app.apply(&Action::SurveySend)?;
        Ok(app.notice.clone())
    }

    #[test]
    fn the_report_for_canned_answers_is_the_golden_fixture() {
        let (mut app, fake, uids) = surveyed();
        app.mods.learn(|uid, m| {
            if uid == uids[0] {
                m.id = "MadeUp.Roads".into();
            } else if uid == uids[1] {
                m.id = "madeup.lights".into();
            } else if uid == uids[2] {
                m.id.clear();
                m.name = "madeup.nopackage".into();
            } else {
                return false;
            }
            true
        });
        open(&mut app, &uids);
        app.reports.store.key = URL_SAFE_NO_PAD.encode(KEY);
        let answers = &mut app.sessions.draft.answers;
        answers.insert(
            "madeup.roads".into(),
            given(Answer::Worked, "2.3.1", "2100000007"),
        );
        answers.insert("madeup.lights".into(), given(Answer::Didnt, "", ""));
        // Never sent: the game's own, and a row left on "don't know".
        answers.insert(
            "ludeon.rimworld.royalty".into(),
            given(Answer::Worked, "", ""),
        );
        answers.insert("madeup.unsure".into(), given(Answer::Unknown, "9", ""));
        answer(&mut app, uids[2], Answer::Worked);
        app.apply(&Action::SurveyPreview).unwrap();
        let body = app.reports.reviewing.as_ref().unwrap().body.clone();
        // The fixture is shared with the server, so it keeps the version it was written with.
        let this_version = format!("\"rimhub\": \"{}\"", env!("CARGO_PKG_VERSION"));
        assert_eq!(
            body,
            VALID.replace("\"rimhub\": \"0.1.1\"", &this_version),
            "the golden fixture is what a report looks like"
        );
        assert!(!body.contains("royalty") && !body.contains("unsure"));
        assert!(!body.contains("nopackage"));
        // Every field is there, the nullable ones as null.
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        for a in value["answers"].as_array().unwrap() {
            let keys: Vec<&String> = a.as_object().unwrap().keys().collect();
            assert_eq!(keys.len(), 4, "{keys:?}");
        }
        assert!(value["answers"][0]["workshop_id"].is_null());
        app.apply(&Action::SurveySend).unwrap();
        assert_eq!(fake.posted.lock().unwrap()[0].1, body, "byte for byte");
    }

    #[test]
    fn nothing_goes_unreviewed_or_unanswered() {
        let (mut app, fake, uids) = surveyed();
        let nothing = app.apply(&Action::SurveyPreview).unwrap_err();
        assert!(nothing.contains("Nothing to send"), "{nothing}");
        answer(&mut app, uids[0], Answer::Worked);
        let unreviewed = app.apply(&Action::SurveySend).unwrap_err();
        assert!(unreviewed.contains("See what will be sent"), "{unreviewed}");
        // Back to nothing answered.
        answer(&mut app, uids[0], Answer::Unknown);
        assert!(app.apply(&Action::SurveyPreview).is_err());
        assert!(fake.posted.lock().unwrap().is_empty());
        // The survey needs to be open at all.
        app.apply(&Action::SurveyCancel).unwrap();
        assert!(app.apply(&Action::SurveyPreview).is_err());
        assert!(app.apply(&Action::SurveySend).is_err());
    }

    #[test]
    fn a_changed_draft_has_to_be_reviewed_again() {
        let (mut app, fake, uids) = surveyed();
        answer(&mut app, uids[0], Answer::Worked);
        app.apply(&Action::SurveyPreview).unwrap();
        // Changed behind the review's back, not through an action.
        let key = rule_key(app.mods.get(uids[1]).unwrap());
        app.sessions
            .draft
            .answers
            .insert(key, given(Answer::Didnt, "", ""));
        let why = app.apply(&Action::SurveySend).unwrap_err();
        assert!(why.contains("See what will be sent"), "{why}");
        assert!(app.reports.reviewing.is_none());
        // Through an action it also drops the review.
        app.apply(&Action::SurveyPreview).unwrap();
        answer(&mut app, uids[2], Answer::Worked);
        assert!(app.reports.reviewing.is_none());
        assert!(fake.posted.lock().unwrap().is_empty());
    }

    #[test]
    fn what_fake_received_is_what_the_review_showed() {
        let (mut app, fake, uids) = surveyed();
        answer(&mut app, uids[0], Answer::Worked);
        answer(&mut app, uids[3], Answer::Didnt);
        app.apply(&Action::SurveyPreview).unwrap();
        let shown = app.reports.reviewing.as_ref().unwrap().body.clone();
        app.apply(&Action::SurveySend).unwrap();
        let said = &app.notice;
        assert!(said.contains("Sent 2 answers"), "{said}");
        let posted = fake.posted.lock().unwrap().clone();
        assert_eq!(posted.len(), 1);
        assert_eq!(posted[0].0, "https://reports.example/v1/reports");
        assert_eq!(posted[0].1, shown, "byte for byte");
        // The survey stays open on what became of the report.
        assert!(app.sessions.survey.is_some());
        let receipt = app.reports.sends.last().unwrap();
        assert_eq!(receipt.state, Delivery::Sent);
        assert_eq!(receipt.lines.len(), 2);
        assert!(app.reports.store.outbox.is_empty());
        // What was said is remembered, and shows as the hint of the next survey about the game.
        let key = rule_key(app.mods.get(uids[0]).unwrap());
        assert_eq!(app.sessions.said.get(&(key, "1.6".into())), Some(&true));
        assert_eq!(app.reports.store.sent[0].answers.len(), 2);
    }

    #[test]
    fn answers_sent_during_the_game_are_not_sent_again_unchanged() {
        let (mut app, fake, uids) = surveyed();
        app.apply(&Action::SurveyCancel).unwrap();
        app.sessions.prompt = None;
        let ids: Vec<String> = uids
            .iter()
            .map(|&u| rule_key(app.mods.get(u).unwrap()))
            .collect();
        app.live.running = true;
        let session = Session {
            time: 5_000,
            ids,
            ..Session::default()
        };
        app.sessions
            .observe_at(true, Some(session), true, 5_000, "");
        app.apply(&Action::SurveyNow).unwrap();
        answer(&mut app, uids[0], Answer::Worked);
        app.apply(&Action::SurveyPreview).unwrap();
        let first = app.reports.reviewing.as_ref().unwrap().body.clone();
        let game = app.mods.current_game();
        assert!(first.contains(&format!("\"game\": \"{game}\"")), "{first}");
        app.apply(&Action::SurveySend).unwrap();
        assert_eq!(fake.posted.lock().unwrap().len(), 1);
        app.apply(&Action::SurveyCancel).unwrap();
        // The game ends: the banner, with the answer already given.
        app.live.running = false;
        app.sessions.observe_at(false, None, true, 6_000, &game);
        app.apply(&Action::SurveyOpen).unwrap();
        assert_eq!(app.sessions.draft.answered(), 1);
        let why = app.apply(&Action::SurveyPreview).unwrap_err();
        assert!(why.contains("Nothing new to send"), "{why}");
        // A changed answer and a new one go; the unchanged one doesn't.
        answer(&mut app, uids[1], Answer::Didnt);
        app.apply(&Action::SurveyPreview).unwrap();
        app.apply(&Action::SurveySend).unwrap();
        let posted = fake.posted.lock().unwrap().clone();
        assert_eq!(posted.len(), 2);
        let second: Report = serde_json::from_str(&posted[1].1).unwrap();
        let sent: Vec<&str> = second
            .answers
            .iter()
            .map(|a| a.package_id.as_str())
            .collect();
        assert_eq!(sent, [rule_key(app.mods.get(uids[1]).unwrap())]);
    }

    #[test]
    fn no_mod_list_name_or_path_is_in_any_payload() {
        let (mut app, fake, uids) = surveyed();
        answer(&mut app, uids[0], Answer::Worked);
        answer(&mut app, uids[1], Answer::Didnt);
        app.apply(&Action::SurveyPreview).unwrap();
        app.apply(&Action::SurveySend).unwrap();
        let body = fake.posted.lock().unwrap()[0].1.clone();
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        let mut top: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(|k| k.as_str())
            .collect();
        top.sort();
        assert_eq!(
            top,
            [
                "answers",
                "game",
                "game_build",
                "install",
                "rimhub",
                "schema"
            ]
        );
        assert_eq!(value["answers"].as_array().unwrap().len(), 2);
        // Not the other mods of the game: only the two answered ids, and no names at all.
        for &uid in &uids[2..] {
            let m = app.mods.get(uid).unwrap();
            assert!(!body.contains(&rule_key(m)), "{}", m.id);
            assert!(!body.contains(&m.name), "{}", m.name);
        }
        for uid in [uids[0], uids[1]] {
            assert!(!body.contains(&app.mods.get(uid).unwrap().name));
        }
        assert!(!body.contains('\\') && !body.contains(":/") && !body.contains("C:"));
    }

    #[test]
    fn with_no_server_set_nothing_is_sent() {
        let (mut app, fake, uids) = surveyed();
        app.apply(&Action::ReportsUrl { url: String::new() })
            .unwrap();
        answer(&mut app, uids[0], Answer::Worked);
        app.apply(&Action::SurveyPreview).unwrap();
        app.apply(&Action::SurveySend).unwrap();
        assert!(
            app.notice.contains("No reports server is set"),
            "{}",
            app.notice
        );
        assert!(fake.posted.lock().unwrap().is_empty());
        assert_eq!(app.reports.store.outbox.len(), 1);
        assert!(matches!(
            app.reports.sends.last().unwrap().state,
            Delivery::Waiting(ref why) if why.contains("No reports server is set")
        ));
        assert!(
            app.apply(&Action::ReportsForgetInstall { delete_first: true })
                .is_err()
        );
        assert!(fake.deleted.lock().unwrap().is_empty());
        // Only a web address is taken.
        assert!(
            app.apply(&Action::ReportsUrl {
                url: "reports".into()
            })
            .is_err()
        );
        assert!(
            app.apply(&Action::ReportsUrl {
                url: "ftp://x.example".into()
            })
            .is_err()
        );
        app.apply(&Action::ReportsUrl {
            url: " http://localhost:8080/ ".into(),
        })
        .unwrap();
        assert_eq!(app.settings.prefs.reports_url, "http://localhost:8080");
        assert!(fake.posted.lock().unwrap().is_empty());
        send_one(&mut app, uids[1]).unwrap();
        assert_eq!(fake.posted.lock().unwrap().len(), 2);
        assert!(app.reports.store.outbox.is_empty());
    }

    #[test]
    fn failures_that_may_pass_stay_and_the_server_is_asked_to_wait() {
        let (mut app, fake, uids) = surveyed();
        fake.replies
            .lock()
            .unwrap()
            .push_back(Err(fail(429, "Slow down.", true, Some(7_200))));
        let said = send_one(&mut app, uids[0]).unwrap();
        assert!(
            said.contains("Couldn't send your answers: Slow down."),
            "{said}"
        );
        assert!(said.contains("They'll go next time"), "{said}");
        let waiting = app.reports.store.outbox[0].clone();
        let now = crate::launches::now();
        assert!(waiting.next_try >= now + 7_190 && waiting.next_try <= now + 7_210);
        assert_eq!(waiting.tries, 1);
        assert_eq!(app.reports.problem.as_deref(), Some("Slow down."));
        // Keep the original order so the server sees the most recent answer last.
        send_one(&mut app, uids[1]).unwrap();
        assert_eq!(fake.posted.lock().unwrap().len(), 1);
        assert_eq!(app.reports.store.outbox.len(), 2);
        assert_eq!(app.reports.store.outbox[0].id, waiting.id);
        // Once it is due, the next send takes all three, oldest first.
        app.reports.store.outbox[0].next_try = 0;
        send_one(&mut app, uids[2]).unwrap();
        let posted = fake.posted.lock().unwrap().clone();
        assert_eq!(posted.len(), 4);
        assert_eq!(posted[1].1, waiting.body, "the old one first");
        assert!(app.reports.store.outbox.is_empty());
        assert!(app.reports.problem.is_none());
    }

    #[test]
    fn backoff_grows_and_retry_after_is_honoured_and_capped() {
        assert_eq!(wait(&fail(503, "", true, None), 1), 60);
        assert_eq!(wait(&fail(503, "", true, None), 2), 120);
        assert_eq!(wait(&fail(503, "", true, None), 50), 3_600);
        assert_eq!(wait(&fail(429, "", true, Some(30)), 9), 30);
        assert_eq!(wait(&fail(429, "", true, Some(30 * 86_400)), 1), RETRY_CAP);
        assert_eq!(RETRY_CAP, 86_400);
    }

    #[test]
    fn a_server_error_is_kept_and_a_failure_ends_the_batch() {
        let (mut app, fake, uids) = surveyed();
        for status in [500u16, 502, 503] {
            fake.replies
                .lock()
                .unwrap()
                .push_back(Err(fail(status, "Try later.", true, None)));
            if let Some(first) = app.reports.store.outbox.first_mut() {
                first.next_try = 0;
            }
            send_one(&mut app, uids[0]).unwrap();
        }
        assert_eq!(app.reports.store.outbox.len(), 3, "kept, none dropped");
        // Everything due goes next time, stopping at the first that fails.
        for q in &mut app.reports.store.outbox {
            q.next_try = 0;
        }
        let before = fake.posted.lock().unwrap().len();
        fake.replies
            .lock()
            .unwrap()
            .push_back(Err(fail(503, "Busy.", true, Some(60))));
        send_one(&mut app, uids[1]).unwrap();
        assert_eq!(
            fake.posted.lock().unwrap().len(),
            before + 1,
            "one try, then it stops"
        );
        assert_eq!(app.reports.store.outbox.len(), 4);
    }

    #[test]
    fn permanent_failures_are_dropped_and_say_why() {
        let (mut app, fake, uids) = surveyed();
        for status in [400u16, 413, 415] {
            fake.replies.lock().unwrap().push_back(Err(fail(
                status,
                "Answer 3: package_id must be lower case.",
                false,
                None,
            )));
            let said = send_one(&mut app, uids[0]).unwrap();
            assert!(
                said.contains(
                    "The server didn't take your answers: Answer 3: package_id must be lower case."
                ),
                "{said}"
            );
            assert!(app.reports.store.outbox.is_empty(), "{status} is final");
            // The survey says so, and the answer can be sent again.
            assert!(matches!(
                app.reports.sends.last().unwrap().state,
                Delivery::Refused(ref why) if why.contains("lower case")
            ));
            assert_eq!(app.sessions.sent_count(), 0);
        }
        assert!(
            app.sessions.said.is_empty(),
            "nothing was said that was taken"
        );
    }

    #[test]
    fn the_outbox_is_bounded() {
        let (mut app, fake, uids) = surveyed();
        app.apply(&Action::ReportsUrl { url: String::new() })
            .unwrap();
        for _ in 0..(OUTBOX_MAX + 4) {
            send_one(&mut app, uids[0]).unwrap();
        }
        assert_eq!(app.reports.store.outbox.len(), OUTBOX_MAX);
        assert!(fake.posted.lock().unwrap().is_empty());
        let ids: Vec<u64> = app.reports.store.outbox.iter().map(|q| q.id).collect();
        assert!(
            ids.windows(2).all(|w| w[0] < w[1]) && ids[0] > 4,
            "the oldest went: {ids:?}"
        );
        // The answers kept as sent are bounded too.
        let mut store = Store::default();
        for i in 0..30 {
            store.sent.push(Sent {
                time: i,
                game: "1.6".into(),
                answers: (0..100).map(|n| (format!("a.m{i}x{n}"), true)).collect(),
                ..Default::default()
            });
        }
        store.trim();
        let kept: usize = store.sent.iter().map(|s| s.answers.len()).sum();
        assert!(kept <= SENT_MAX && kept > SENT_MAX - 100);
        assert_eq!(store.sent[0].time, 10, "the oldest went first");
    }

    #[test]
    fn the_install_hash_is_the_hash_of_the_key_and_forgetting_deletes_with_the_raw_key() {
        let (mut app, fake, uids) = surveyed();
        assert!(
            app.apply(&Action::ReportsInstallHash { copy: false })
                .is_err()
        );
        app.apply(&Action::ReportsForgetInstall { delete_first: true })
            .unwrap();
        assert!(app.notice.contains("no install ID"));
        answer(&mut app, uids[0], Answer::Worked);
        app.apply(&Action::SurveyPreview).unwrap();
        let old = app.reports.store.key.clone();
        let raw = URL_SAFE_NO_PAD.decode(&old).unwrap();
        assert_eq!(raw.len(), 32);
        app.apply(&Action::ReportsInstallHash { copy: true })
            .unwrap();
        let hash = app.notice.clone();
        assert_eq!(hash, URL_SAFE_NO_PAD.encode(Sha256::digest(&raw)));
        assert_eq!(hash.len(), 43);
        assert_eq!(app.clipboard.as_deref(), Some(hash.as_str()));
        assert!(app.reports.reviewing.as_ref().unwrap().body.contains(&hash));
        app.apply(&Action::SurveySend).unwrap();
        assert!(!app.sessions.said.is_empty());

        // The server can't be reached: the key stays.
        fake.delete_replies
            .lock()
            .unwrap()
            .push_back(Err(fail(503, "Busy.", true, None)));
        let why = app
            .apply(&Action::ReportsForgetInstall { delete_first: true })
            .unwrap_err();
        assert!(why.contains("Couldn't delete your answers: Busy."), "{why}");
        assert_eq!(app.reports.store.key, old);
        assert!(!app.sessions.said.is_empty());
        // Now it can: the raw key (not its hash) is what is sent, then the key is replaced.
        fake.delete_replies.lock().unwrap().push_back(Ok(3));
        app.apply(&Action::ReportsForgetInstall { delete_first: true })
            .unwrap();
        let said = &app.notice;
        assert!(said.contains("Deleted 3 answers"), "{said}");
        let deleted = fake.deleted.lock().unwrap().clone();
        assert_eq!(
            deleted[1],
            ("https://reports.example/v1/installs/me".into(), old.clone())
        );
        assert_ne!(deleted[1].1, hash);
        assert_ne!(app.reports.store.key, old);
        assert!(app.sessions.said.is_empty() && app.reports.store.sent.is_empty());
        // Forgetting without deleting only replaces.
        let again = app.reports.store.key.clone();
        app.apply(&Action::ReportsForgetInstall {
            delete_first: false,
        })
        .unwrap();
        assert_ne!(app.reports.store.key, again);
        assert_eq!(fake.deleted.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_privacy_note_comes_before_turning_asking_on() {
        let mut app = App::demo();
        app.apply(&Action::ReportsNote).unwrap();
        assert!(!app.settings.prefs.ask_after_games, "not yet");
        let ask = app.confirm.clone().expect("the note is shown");
        assert!(ask.lines.iter().any(|l| l.contains("Never sent")));
        assert_eq!(ask.go, Action::ReportsAsk { on: true });
        app.apply(&Action::ConfirmYes).unwrap();
        assert!(app.settings.prefs.ask_after_games);
    }

    #[test]
    fn reports_json_keeps_the_key_the_outbox_and_what_was_sent() {
        let dir = tempfile::tempdir().unwrap();
        let mut reports = Reports {
            dir: Some(dir.path().to_path_buf()),
            ..Reports::default()
        };
        reports.store.ensure_key().unwrap();
        reports.store.sent.push(Sent {
            time: 5,
            game: "1.6".into(),
            answers: vec![("madeup.roads".into(), true)],
            ..Default::default()
        });
        for id in 0..(OUTBOX_MAX as u64 + 5) {
            reports.store.outbox.push(Queued {
                id,
                body: "{}".into(),
                ..Queued::default()
            });
        }
        reports.save(false);
        let read = Store::read(dir.path());
        assert_eq!(read.key, reports.store.key);
        assert_eq!(read.sent, reports.store.sent);
        assert_eq!(read.outbox.len(), OUTBOX_MAX, "bounded when read too");
        assert_eq!(read.outbox[0].id, 5);
        // A damaged file reads as empty, never as a crash.
        std::fs::write(dir.path().join(FILE), "{ not json").unwrap();
        assert_eq!(Store::read(dir.path()), Store::default());
    }

    #[test]
    fn the_fixtures_are_what_the_checks_say_they_are() {
        let report: Report = serde_json::from_str(VALID).unwrap();
        assert_eq!(check(&report), Ok(()));
        assert_eq!(lf(&render(&report)), lf(VALID), "pretty-printing is stable");
        for (name, text, field) in [
            (
                "bad_package_id",
                include_str!("../tests/fixtures/reports/report-invalid-bad_package_id.json"),
                "package_id",
            ),
            (
                "bad_install",
                include_str!("../tests/fixtures/reports/report-invalid-bad_install.json"),
                "install",
            ),
            (
                "bad_answers",
                include_str!("../tests/fixtures/reports/report-invalid-bad_answers.json"),
                "package_id",
            ),
        ] {
            let report: Report = serde_json::from_str(text).unwrap();
            let why = check(&report).unwrap_err();
            assert!(why.contains(field), "{name}: {why}");
        }
        // An unknown field is refused outright, as the server does.
        let extra = include_str!("../tests/fixtures/reports/report-invalid-bad_json.json");
        assert!(serde_json::from_str::<Report>(extra).is_err());
        let mut missing: serde_json::Value = serde_json::from_str(VALID).unwrap();
        missing["answers"][0]
            .as_object_mut()
            .unwrap()
            .remove("workshop_id");
        assert!(serde_json::from_value::<Report>(missing).is_err());
        // The server's other rules.
        let mut r = report.clone();
        r.game = "1.600".into();
        assert!(check(&r).is_err());
        r = report.clone();
        r.answers[0].mod_version = Some("x".repeat(65));
        assert!(check(&r).is_err());
        r = report.clone();
        r.answers[0].workshop_id = Some("12a".into());
        assert!(check(&r).is_err());
        r = report.clone();
        r.answers[0].package_id = "ludeon.rimworld.royalty".into();
        assert!(check(&r).is_err());
        r = report.clone();
        r.answers.clear();
        assert!(check(&r).is_err());
        r = report.clone();
        r.game_build = "1.6.4633.1.1".into();
        assert!(check(&r).is_err());
        assert_eq!(clean_version("  2.3\u{7}.1 "), Some("2.3.1".into()));
        assert_eq!(clean_version("   "), None);
        assert_eq!(clean_version(&"v".repeat(80)).unwrap().len(), 64);
    }

    /// Answers one request on a local port with `status`, `headers` and `body`; the request it
    /// got comes back when the thread is joined.
    fn stub(status: &str, headers: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let response = format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                got.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                if let Some(at) = text.find("\r\n\r\n") {
                    let length = text[..at]
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if got.len() >= at + 4 + length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let _ = stream.write_all(response.as_bytes());
            String::from_utf8_lossy(&got).into_owned()
        });
        (url, thread)
    }

    #[test]
    fn the_web_sender_speaks_to_a_server_on_a_local_port() {
        let report = VALID;
        // 200: the answers processed, and the report went as JSON, as given.
        let (url, request) = stub("200 OK", "", r#"{ "accepted": 2 }"#);
        let taken = Web.post(&endpoint(&url, "v1/reports"), report);
        assert_eq!(taken, Ok(2));
        let request = request.join().unwrap();
        assert!(
            request.starts_with("POST /v1/reports HTTP/1.1"),
            "{request}"
        );
        assert!(
            request
                .to_lowercase()
                .contains("content-type: application/json")
        );
        assert!(
            request.ends_with(report),
            "the body is the report, untouched"
        );
        let (url, _) = stub("200 OK", "", "{}");
        let failure = Web.post(&endpoint(&url, "v1/reports"), report).unwrap_err();
        assert!(failure.retry);

        // 400: final, with the server's sentence as given.
        let body = include_str!("../tests/fixtures/reports/error-bad_request.json");
        let (url, _) = stub("400 Bad Request", "", body);
        let failure = Web.post(&endpoint(&url, "v1/reports"), report).unwrap_err();
        assert_eq!(failure.why, "Answer 3: package_id must be lower case.");
        assert!(!failure.retry && failure.status == Some(400));
        for (status, body) in [
            (
                "413 Payload Too Large",
                include_str!("../tests/fixtures/reports/error-too_large.json"),
            ),
            (
                "415 Unsupported Media Type",
                include_str!("../tests/fixtures/reports/error-unsupported_media_type.json"),
            ),
        ] {
            let (url, _) = stub(status, "", body);
            let failure = Web.post(&endpoint(&url, "v1/reports"), report).unwrap_err();
            assert!(!failure.retry, "{status}");
            assert!(!failure.why.is_empty());
        }

        // 429 and 503: retried, after the header's seconds.
        let body = include_str!("../tests/fixtures/reports/error-rate_limited.json");
        let (url, _) = stub("429 Too Many Requests", "Retry-After: 3600\r\n", body);
        let failure = Web.post(&endpoint(&url, "v1/reports"), report).unwrap_err();
        assert!(failure.retry && failure.status == Some(429));
        assert_eq!(failure.retry_after, Some(3_600));
        assert_eq!(
            failure.why,
            "You have sent enough reports for today. Try again later."
        );
        let body = include_str!("../tests/fixtures/reports/error-busy.json");
        let (url, _) = stub("503 Service Unavailable", "Retry-After: 90\r\n", body);
        let failure = Web.post(&endpoint(&url, "v1/reports"), report).unwrap_err();
        assert!(failure.retry && failure.status == Some(503));
        assert_eq!(
            failure.retry_after,
            Some(90),
            "the header wins over the body's 60"
        );
        // A 500 without the error body still says something.
        let (url, _) = stub("500 Internal Server Error", "", "oops");
        let failure = Web.post(&endpoint(&url, "v1/reports"), report).unwrap_err();
        assert!(failure.retry && !failure.why.is_empty());

        // DELETE carries the raw key in X-Install-Key.
        let (url, request) = stub("200 OK", "", r#"{ "deleted": 4 }"#);
        let key = URL_SAFE_NO_PAD.encode(KEY);
        assert_eq!(Web.delete(&endpoint(&url, "v1/installs/me"), &key), Ok(4));
        let request = request.join().unwrap();
        assert!(
            request.starts_with("DELETE /v1/installs/me HTTP/1.1"),
            "{request}"
        );
        assert!(request.lines().any(|line| {
            line.split_once(':').is_some_and(|(name, value)| {
                name.eq_ignore_ascii_case("x-install-key") && value.trim() == key
            })
        }));

        // Nobody listening: no connection, which may pass.
        let gone = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let failure = Web
            .post(&endpoint(&gone, "v1/reports"), report)
            .unwrap_err();
        assert!(failure.retry && failure.status.is_none());
    }

    /// A window's app (replies land through `poll`) with a `Fake` server.
    fn windowed() -> (App, Arc<Fake>) {
        let mut app = App::demo();
        let fake = Arc::new(Fake::default());
        app.reports.use_sender(fake.clone());
        app.waker = Some(Arc::new(|| {}));
        app.poll();
        (app, fake)
    }

    /// Polls until no check is waiting, or a few seconds pass.
    fn settle(app: &mut App) {
        for _ in 0..500 {
            app.poll();
            if shown_health(app) != Some(Health::Checking) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn setting_the_address_checks_the_server_off_the_window_thread() {
        let (mut app, fake) = windowed();
        assert!(
            fake.checked.lock().unwrap().is_empty(),
            "never at start or on opening Settings"
        );
        assert_eq!(shown_health(&app), None);
        app.apply(&Action::ReportsUrl {
            url: "http://up.example/".into(),
        })
        .unwrap();
        settle(&mut app);
        assert_eq!(shown_health(&app), Some(Health::Answered));
        assert_eq!(
            *fake.checked.lock().unwrap(),
            ["http://up.example/healthz".to_owned()]
        );
        assert_eq!(
            crate::reports::describe(&app)["server_check"],
            serde_json::json!("answered")
        );
        // Typing a different address hides it until that one is saved.
        app.reports.url_edit = rune::TextEdit::new("http://up.example/v2");
        assert_eq!(shown_health(&app), None);
        assert!(describe(&app)["server_check"].is_null());
        // Cleared: nothing to show, and no request.
        app.apply(&Action::ReportsUrl { url: String::new() })
            .unwrap();
        assert_eq!(shown_health(&app), None);
        assert_eq!(fake.checked.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_server_that_does_not_answer_is_saved_with_a_warning() {
        let (mut app, fake) = windowed();
        fake.down
            .lock()
            .unwrap()
            .push("http://down.example/healthz".into());
        app.apply(&Action::ReportsUrl {
            url: "http://down.example".into(),
        })
        .unwrap();
        settle(&mut app);
        assert_eq!(shown_health(&app), Some(Health::Failed));
        assert_eq!(app.settings.prefs.reports_url, "http://down.example");
        // Headless checks in place, through the same sender.
        app.waker = None;
        app.apply(&Action::ReportsUrl {
            url: "http://up.example".into(),
        })
        .unwrap();
        assert_eq!(shown_health(&app), Some(Health::Answered));
    }

    #[test]
    fn a_stale_reply_does_not_mark_a_newer_address() {
        let (mut app, _) = windowed();
        app.apply(&Action::ReportsUrl {
            url: "http://old.example".into(),
        })
        .unwrap();
        let old = app.reports.check.as_ref().unwrap().id;
        app.apply(&Action::ReportsUrl {
            url: "http://new.example".into(),
        })
        .unwrap();
        // The old address's reply arrives late, and says it failed: nothing changes.
        assert!(!checked(&mut app, old, false));
        assert_ne!(shown_health(&app), Some(Health::Failed));
        settle(&mut app);
        assert_eq!(shown_health(&app), Some(Health::Answered));
        // Not even after clearing and setting it again: ids aren't reused.
        app.apply(&Action::ReportsUrl { url: String::new() })
            .unwrap();
        assert!(!checked(&mut app, old, true));
        assert!(app.reports.check.is_none());
        app.apply(&Action::ReportsUrl {
            url: "http://old.example".into(),
        })
        .unwrap();
        assert_ne!(app.reports.check.as_ref().unwrap().id, old);
    }

    #[test]
    fn the_web_health_check_wants_a_200() {
        let (url, request) = stub("200 OK", "", "ok");
        assert!(Web.health(&endpoint(&url, "healthz")));
        assert!(request.join().unwrap().starts_with("GET /healthz HTTP/1.1"));
        let (url, _) = stub("503 Service Unavailable", "", "{}");
        assert!(!Web.health(&endpoint(&url, "healthz")));
        let gone = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        assert!(!Web.health(&endpoint(&gone, "healthz")));
    }

    #[test]
    fn an_unavailable_sender_says_why_and_keeps_the_report() {
        let (mut app, _, uids) = surveyed();
        app.reports
            .use_sender(Arc::new(Unavailable("No network in tests".into())));
        let said = send_one(&mut app, uids[0]).unwrap();
        assert!(said.contains("No network in tests"), "{said}");
        assert_eq!(app.reports.store.outbox.len(), 1);
    }
}
