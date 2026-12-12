//! Passive error review: the assistant reads the log's new error groups in the background, after
//! a game session or while the game runs, and leaves a short summary in its transcript.
//!
//! **Off by default**, and it sends (redacted) log errors to the backend the player allowed, so
//! turning it on needs that consent. Every run goes through the same path as a question: the
//! same backend, tools and redaction. It may make proposal cards but nothing approves them.
//!
//! **What keeps it cheap.** A review costs a request, so: at most `reviews_per_day` of them, only
//! error groups not reviewed before (a fingerprint of each group's first line, kept in
//! `settings.json` in RimHub's data folder, newest 400), nothing at all when there are no new
//! groups, and never in a headless run (`Chat::net` is off there).
//!
//! **No I/O on the window's thread.** The log is stat-ed by a watcher thread (during play) and
//! read and grouped on a short thread; the window only compares what they send. Time comes from
//! `Review::clock`, which tests replace.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Endpoint, Entry, Msg, prepare, ready, spawn_turn, waker_of};
use crate::app::App;
use crate::language::tr;
use crate::logs::{Loaded, Source};
use crate::tr;

/// When the assistant looks at the log by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Off,
    /// Once when a game RimHub started exits.
    AfterSession,
    /// Whenever the log has new errors, at most about once a minute.
    DuringPlay,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Off, Mode::AfterSession, Mode::DuringPlay];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Off => "Off",
            Mode::AfterSession => "After each game session",
            Mode::DuringPlay => "During play",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::AfterSession => "after-session",
            Mode::DuringPlay => "during-play",
        }
    }
}

/// Why a review runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Session,
    Play,
    /// The player asked ("Review now"): not held to the mode or the daily cap.
    Now,
}

/// Reviews a day the player may allow.
pub const PER_DAY: std::ops::RangeInclusive<u32> = 1..=20;
pub const DEFAULT_PER_DAY: u32 = 5;
/// The log is looked at this often during play, seconds.
pub const POLL_SECS: u64 = 5;
/// A change in the log waits this long, so a burst of errors is one review.
pub const DEBOUNCE_SECS: u64 = 60;
/// Error groups one review sends, the most frequent first; the rest wait for the next one.
pub const MAX_GROUPS: usize = 8;
/// Fingerprints kept: the newest.
pub const MAX_KEPT: usize = 400;
/// A group's first line is cut here before it is sent.
const HEAD_CHARS: usize = 300;

/// What the model is told to do with them.
const INSTRUCTION: &str = "This is an automatic review, run in the background; the player did not ask a question. Summarise these new errors in a few short sentences, name the mods most likely responsible with the evidence (the log, or the mods' files through your tools), and propose at most one fix as a proposal card. If nothing needs fixing, say so. Do not repeat earlier answers.";

/// One error group read from the log.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub print: String,
    pub head: String,
    pub count: usize,
    pub mods: Vec<String>,
}

/// Size and write time of the log.
pub type Stamp = (u64, u64);

pub struct Review {
    /// Seconds since 1970; replaced in tests.
    pub clock: fn() -> u64,
    /// The log to watch; `None` is the game's `Player.log`.
    pub log: Option<PathBuf>,
    /// New findings the player hasn't looked at: the badge on the bubble.
    pub unseen: u32,
    /// What the last automatic or manual review said, for Settings.
    pub last: String,
    stamp: Option<Stamp>,
    dirty_since: Option<u64>,
    sessions_seen: u64,
    reading: bool,
    /// Error groups in the review turn under way.
    pub(super) running: Option<usize>,
    /// What the turn under way will record as reviewed if it succeeds: counted and remembered
    /// only then, so a failed or stopped review costs the player nothing and is tried again.
    pending: Vec<String>,
    /// Where the chat's history stood before the review's prompt, so it can be taken out again.
    mark: Option<usize>,
    /// A question asked while the review was being written: it goes next.
    pub queued: Option<String>,
    /// A review that found the assistant busy: it runs when the assistant is idle.
    retry: Option<Reason>,
    /// The watcher thread's stop flag and the log it watches.
    watcher: Option<(Arc<AtomicBool>, PathBuf)>,
}

pub fn real_clock() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Default for Review {
    fn default() -> Review {
        Review {
            clock: real_clock,
            log: None,
            unseen: 0,
            last: String::new(),
            stamp: None,
            dirty_since: None,
            sessions_seen: 0,
            reading: false,
            running: None,
            pending: Vec::new(),
            mark: None,
            queued: None,
            retry: None,
            watcher: None,
        }
    }
}

impl Review {
    /// Forgets what the watch has seen: games finished and the log's state.
    pub fn reset_watch(&mut self, finished: u64) {
        self.sessions_seen = finished;
        self.stamp = None;
        self.dirty_since = None;
    }

    /// The review turn is over or abandoned: its prompt leaves the history (the summary entry
    /// in the transcript stays), and what it would have recorded is dropped.
    pub fn abandon(&mut self, messages: &mut Vec<Value>) {
        if let Some(mark) = self.mark.take() {
            messages.truncate(mark);
        }
        self.running = None;
        self.pending.clear();
    }

    pub fn is_busy(&self) -> bool {
        self.reading || self.running.is_some()
    }
}

/// Stands for a group across launches: its first line with the numbers taken out, as a hash.
pub fn fingerprint(head: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut digits = false;
    for c in head.chars().take(400) {
        let c = if c.is_ascii_digit() {
            if digits {
                continue;
            }
            digits = true;
            '#'
        } else {
            digits = false;
            c
        };
        for b in c.to_string().bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// Size and write time of `path`, or `None` when it can't be read. Blocks on the disk.
pub fn stat(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let time = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some((meta.len(), time))
}

fn log_path(app: &App) -> Option<PathBuf> {
    app.chat.review.log.clone().or_else(|| {
        app.game
            .as_ref()
            .map(|g| g.settings_dir().join("Player.log"))
    })
}

/// The local calendar day of `secs`, as a number that grows by one a day.
pub fn local_day(secs: u64) -> u64 {
    use chrono::{Datelike, TimeZone};
    chrono::Local
        .timestamp_opt(i64::try_from(secs).unwrap_or(0), 0)
        .single()
        .map_or(secs / 86_400, |t| {
            u64::try_from(t.date_naive().num_days_from_ce()).unwrap_or(0)
        })
}

fn day(app: &App) -> u64 {
    local_day((app.chat.review.clock)())
}

/// Reviews already made today. A day stored later than today (the clock went back) still
/// counts as today, so setting the clock back can't hand out more reviews.
pub fn made_today(app: &App) -> u32 {
    made_today_in(&app.settings.prefs.assistant, day(app))
}

pub fn made_today_in(cfg: &super::Config, today: u64) -> u32 {
    if cfg.review_day >= today {
        cfg.reviews_today
    } else {
        0
    }
}

/// Why a review can't start now.
enum Refusal {
    /// A question or another review is being answered: try again shortly.
    Busy,
    Why(String),
}

fn gate(app: &App, reason: Reason) -> Result<Endpoint, Refusal> {
    let ep = ready(app).map_err(Refusal::Why)?;
    if app.chat.is_running() || app.chat.review.is_busy() {
        return Err(Refusal::Busy);
    }
    let cfg = &app.settings.prefs.assistant;
    if reason != Reason::Now && made_today(app) >= cfg.reviews_per_day {
        return Err(Refusal::Why(tr!(
            "The day's {} automatic reviews are used",
            cfg.reviews_per_day
        )));
    }
    Ok(ep)
}

/// Whether the chat can be seen: floating, or docked on this screen.
fn looking(app: &App) -> bool {
    app.chat.float_open || super::docked_visible(app)
}

/// Sends the question that waited for a review, once nothing is being written.
pub fn send_queued(app: &mut App) {
    if app.chat.review.running.is_some() || app.chat.is_running() {
        return;
    }
    if let Some(text) = app.chat.review.queued.take()
        && let Err(why) = super::ask(app, &text)
    {
        app.notice = why;
    }
}

/// Runs each frame: starts the watcher in a window while a game runs, notices a finished
/// session, and fires a review once a change has waited out the debounce. Cheap; never touches
/// the disk.
pub fn tick(app: &mut App) -> bool {
    let mode = app.settings.prefs.assistant.review;
    let finished = app.sessions.finished;
    if looking(app) {
        app.chat.review.unseen = 0;
    }
    send_queued(app);
    if mode == Mode::Off || !app.chat.net {
        // Turning it on later doesn't review games played before.
        app.chat.review.sessions_seen = finished;
        app.chat.review.retry = None;
        stop_watcher(app, true);
        return false;
    }
    // A review that found the assistant busy runs once it is idle.
    if let Some(reason) = app.chat.review.retry
        && !app.chat.is_running()
        && !app.chat.review.is_busy()
    {
        app.chat.review.retry = None;
        match start(app, reason) {
            Err(Refusal::Busy) => app.chat.review.retry = Some(reason),
            Err(Refusal::Why(why)) => app.chat.review.last = why,
            Ok(()) => {}
        }
    }
    match mode {
        Mode::AfterSession => {
            stop_watcher(app, true);
            if finished > app.chat.review.sessions_seen {
                match start(app, Reason::Session) {
                    Err(Refusal::Busy) => {}
                    Err(Refusal::Why(why)) => {
                        app.chat.review.sessions_seen = finished;
                        app.chat.review.last = why;
                    }
                    Ok(()) => app.chat.review.sessions_seen = finished,
                }
            }
        }
        Mode::DuringPlay => {
            app.chat.review.sessions_seen = finished;
            // Only while a game runs; a change the game left unreviewed still fires.
            if app.live.running {
                start_watcher(app);
            } else {
                stop_watcher(app, false);
            }
            let now = (app.chat.review.clock)();
            if let Some(since) = app.chat.review.dirty_since
                && now >= since + DEBOUNCE_SECS
            {
                match start(app, Reason::Play) {
                    Err(Refusal::Busy) => {}
                    Err(Refusal::Why(why)) => {
                        app.chat.review.dirty_since = None;
                        app.chat.review.last = why;
                    }
                    Ok(()) => app.chat.review.dirty_since = None,
                }
            }
        }
        Mode::Off => {}
    }
    false
}

fn start_watcher(app: &mut App) {
    // Only a window with a log to watch; tests feed `on_stamp` themselves.
    if app.waker.is_none() || app.chat.review.log.is_some() {
        return;
    }
    let Some(path) = log_path(app) else { return };
    // The log moved (another game folder): watch the new one.
    if app
        .chat
        .review
        .watcher
        .as_ref()
        .is_some_and(|(_, was)| *was != path)
    {
        stop_watcher(app, true);
    }
    if app.chat.review.watcher.is_some() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    app.chat.review.watcher = Some((stop.clone(), path.clone()));
    let (tx, wake) = (app.chat.tx.clone(), waker_of(app));
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            if tx.send(Msg::ReviewStamp(stat(&path))).is_err() {
                return;
            }
            wake();
            for _ in 0..POLL_SECS * 4 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    });
}

/// Stops the watcher thread. `forget` also drops a change waiting out its debounce; without it
/// a game's last errors are still reviewed after it exits.
fn stop_watcher(app: &mut App, forget: bool) {
    if let Some((stop, _)) = app.chat.review.watcher.take() {
        stop.store(true, Ordering::Relaxed);
        app.chat.review.stamp = None;
    }
    if forget {
        app.chat.review.stamp = None;
        app.chat.review.dirty_since = None;
    }
}

/// What the watcher saw of the log. The first sight is the baseline; a later change starts the
/// debounce, and a log that keeps changing doesn't push the review back.
pub fn on_stamp(app: &mut App, stamp: Option<Stamp>) {
    if app.settings.prefs.assistant.review != Mode::DuringPlay {
        return;
    }
    let now = (app.chat.review.clock)();
    let r = &mut app.chat.review;
    let Some(stamp) = stamp else { return };
    match r.stamp.replace(stamp) {
        None => {}
        Some(was) if was != stamp => {
            r.dirty_since.get_or_insert(now);
        }
        Some(_) => {}
    }
}

/// Reads the log on a thread; `on_read` gets what it found.
fn start(app: &mut App, reason: Reason) -> Result<(), Refusal> {
    gate(app, reason)?;
    let Some(path) = log_path(app) else {
        return Err(Refusal::Why(tr("There is no game log to review").into()));
    };
    let owners = app.log_owners();
    app.chat.review.reading = true;
    let (tx, wake) = (app.chat.tx.clone(), waker_of(app));
    std::thread::spawn(move || {
        let read = Loaded::read(Source::File(path), owners).map(|log| {
            log.groups
                .iter()
                .map(|g| Found {
                    print: fingerprint(&g.head),
                    head: g.head.clone(),
                    count: g.count,
                    mods: g.mods.clone(),
                })
                .collect::<Vec<_>>()
        });
        let _ = tx.send(Msg::ReviewRead(reason, read));
        wake();
    });
    Ok(())
}

/// "Review now": the same pipeline, whatever the mode.
pub fn now(app: &mut App) -> Result<String, String> {
    match start(app, Reason::Now) {
        Ok(()) => Ok(tr("Reviewing the log's errors").into()),
        Err(Refusal::Busy) => {
            Err(tr("The assistant is busy: try again when it has finished").into())
        }
        Err(Refusal::Why(why)) => Err(why),
    }
}

/// The log has been read: send what is new, if anything is.
pub fn on_read(app: &mut App, reason: Reason, read: Result<Vec<Found>, String>) {
    app.chat.review.reading = false;
    let found = match read {
        Ok(found) => found,
        Err(why) => {
            say(app, reason, why);
            return;
        }
    };
    let new: Vec<Found> = {
        let seen = &app.settings.prefs.assistant.reviewed;
        found
            .into_iter()
            .filter(|f| !seen.contains(&f.print))
            .collect()
    };
    if new.is_empty() {
        say(
            app,
            reason,
            tr("No new errors since the last review").into(),
        );
        return;
    }
    // Things may have changed while the log was read: consent, a question under way, the cap.
    let ep = match gate(app, reason) {
        Ok(ep) => ep,
        Err(Refusal::Busy) => {
            // Not lost: it runs when the assistant is idle (a manual one just says so).
            if reason != Reason::Now {
                app.chat.review.retry = Some(reason);
            }
            say(
                app,
                reason,
                tr("The assistant was busy: reviewing later").into(),
            );
            return;
        }
        Err(Refusal::Why(why)) => {
            say(app, reason, why);
            return;
        }
    };
    let sent: Vec<Found> = new.into_iter().take(MAX_GROUPS).collect();
    ask(app, ep, &sent);
}

fn say(app: &mut App, reason: Reason, said: String) {
    app.chat.review.last = said.clone();
    if reason == Reason::Now {
        app.notice = said;
    }
}

/// The review turn: the instruction and the groups, through the same redaction as a question.
fn ask(app: &mut App, ep: Endpoint, sent: &[Found]) {
    let mut text = format!("{INSTRUCTION}\n\nNew error groups in Player.log:\n");
    for (i, f) in sent.iter().enumerate() {
        let head: String = f.head.chars().take(HEAD_CHARS).collect();
        text.push_str(&format!("{}. [{}x] {head}", i + 1, f.count));
        if !f.mods.is_empty() {
            text.push_str(&format!(" (points at: {})", f.mods.join(", ")));
        }
        text.push('\n');
    }
    // What "Ask about this" attached to the player's next question isn't part of a review.
    let attached = std::mem::take(&mut app.chat.attached);
    let from_logs = std::mem::take(&mut app.chat.from_logs);
    app.chat.review.mark = Some(app.chat.messages.len());
    let prepared = prepare(app, &text);
    app.chat.attached = attached;
    app.chat.from_logs = from_logs;
    app.chat.messages.extend(prepared.add);
    app.chat.error = None;
    app.chat.preview = None;
    let n = sent.len();
    app.chat.push(Entry::Review(crate::tr_n!(
        n,
        "{} new error group",
        "{} new error groups"
    )));
    app.chat.review.running = Some(n);
    app.chat.review.pending = sent.iter().map(|f| f.print.clone()).collect();
    app.chat.review.last = tr!("Reviewing {} new error groups", n);
    spawn_turn(app, ep);
}

/// A review turn finished. Its prompt and answer leave the model's history (the summary
/// entry stays in the transcript). Only a review that succeeded is counted against the day and
/// remembered, so one that failed or was stopped is tried again. Then the badge and a line in
/// the status bar.
pub fn finished(app: &mut App, ok: bool) {
    let Some(n) = app.chat.review.running else {
        return;
    };
    let mut messages = std::mem::take(&mut app.chat.messages);
    let pending = std::mem::take(&mut app.chat.review.pending);
    app.chat.review.abandon(&mut messages);
    app.chat.messages = messages;
    if !ok {
        app.chat.review.last = tr("The review didn't finish").into();
        return;
    }
    let today = day(app);
    let cfg = &mut app.settings.prefs.assistant;
    if today > cfg.review_day {
        cfg.review_day = today;
        cfg.reviews_today = 0;
    }
    cfg.reviews_today += 1;
    cfg.reviewed.extend(pending);
    let over = cfg.reviewed.len().saturating_sub(MAX_KEPT);
    cfg.reviewed.drain(..over);
    app.settings.changed();
    if !looking(app) {
        app.chat.review.unseen += 1;
    }
    let said = crate::tr_n!(
        n,
        "Assistant reviewed {} new error group",
        "Assistant reviewed {} new error groups"
    );
    app.chat.review.last = said.clone();
    app.notice = said;
}
