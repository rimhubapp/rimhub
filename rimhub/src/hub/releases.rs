//! Releases from Git hosts (opt-in): the changelogs many Git mods keep as releases.
//!
//! Off until the player turns on "Git releases". Then RimHub asks GitHub, GitLab.com or Codeberg
//! about the repository of each Git checkout in the Mods folder (and, with the second switch, of
//! each other mod whose About page links to one), with a generic User-Agent and no token.
//!
//! **Politeness.** At most `RELEASE_BUDGET` requests an hour across all hosts, fewer when a host
//! says it has fewer left (`X-RateLimit-*`, GitLab's `RateLimit-*`, `Retry-After`), at most two at
//! once per host, and a repository is asked again no sooner than six hours after, unless its
//! checkout's `HEAD` or upstream moved. Re-asks carry `If-None-Match` and `If-Modified-Since`;
//! a 304 keeps what is held. The answers and the budget are kept in `fetch.json`.
//!
//! **Pending or installed.** For a Git checkout the release's tag is looked up in the checkout:
//! in `HEAD` is installed; known but not in `HEAD` is pending. A tag the checkout has never
//! fetched is pending only if it is the newest release and the checkout is behind its upstream
//! (the fetch of an update check brings it in), otherwise it only informs. Mods known only by
//! their About link have no checkout, so their releases only inform. This is worked out again
//! after every library scan and pull, never kept as truth, so it can't go stale.
//!
//! **Where it runs.** All Git and network work is on one worker thread per run, landed in
//! `poll` like the other hub sources. Headless runs with a real game never ask the network.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rimstack_core::sources::{forge, git};
use serde::{Deserialize, Serialize};

use super::{Act, Item, Source, State, now};
use crate::app::{Action, App};
use crate::language::tr;
use crate::model::Side;

/// Requests to Git hosts the hub makes in an hour, across all of them.
pub const RELEASE_BUDGET: usize = 40;
const HOUR: u64 = 3600;
/// A repository is asked again no sooner than this, unless its checkout moved.
const REASK: u64 = 6 * HOUR;
/// Requests in flight to one host.
const PER_HOST: usize = 2;
/// Releases kept per repository.
const KEEP: usize = 3;
const MOST_REPOS: usize = 500;

/// Never in the first moments after the window opens.
const FIRST_WAIT: Duration = crate::mod_updates::remote::FIRST_WAIT;

/// What `fetch.json` keeps for releases.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cache {
    repos: BTreeMap<String, Kept>,
    hosts: BTreeMap<String, Window>,
    /// When each request of the last hour was made, for the budget.
    asked: Vec<u64>,
}

/// What was learned the last time a repository was asked.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Kept {
    asked: u64,
    etag: Option<String>,
    modified: Option<String>,
    /// The checkout's `HEAD` and upstream then; empty for a repository known by a link.
    tip: String,
    /// The folded package id of the mod it was asked for.
    package: String,
}

/// How much a host said it would still answer.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
struct Window {
    remaining: Option<u64>,
    reset: u64,
}

impl Cache {
    pub fn bound(&mut self) {
        self.asked.retain(|at| *at + HOUR > now());
        self.hosts.retain(|_, w| w.reset > now());
        while self.repos.len() > MOST_REPOS {
            let Some(oldest) = self
                .repos
                .iter()
                .min_by_key(|(_, kept)| kept.asked)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.repos.remove(&oldest);
        }
    }

    /// Forgets what was learned about repositories, not what the hosts said about their limits.
    pub fn forget(&mut self) {
        self.repos.clear();
    }

    /// How many requests may go to `host` at `at`: the hour's budget, or what the host said it
    /// has left while that is less.
    fn allowance(&self, host: &str, at: u64) -> usize {
        let hour = self.asked.iter().filter(|t| **t + HOUR > at).count();
        let mut left = RELEASE_BUDGET.saturating_sub(hour);
        if let Some(Window {
            remaining: Some(remaining),
            reset,
        }) = self.hosts.get(host)
            && *reset > at
        {
            left = left.min(usize::try_from(*remaining).unwrap_or(usize::MAX));
        }
        left
    }

    fn due(&self, key: &str, tip: &str, at: u64) -> bool {
        self.repos
            .get(key)
            .is_none_or(|kept| at.saturating_sub(kept.asked) >= REASK || kept.tip != tip)
    }
}

/// The hub's state for this source.
#[derive(Default)]
pub(super) struct Feed {
    ask: Option<Arc<dyn Ask>>,
    /// A library scan or a pull happened: tags are looked at again.
    pub(super) scan: bool,
    /// Asked for by the player or the start: `Some(None)` is every mod, `Some(Some(set))` the
    /// mods (by folded package id) of a scope.
    request: Option<Option<BTreeSet<String>>>,
    manual: bool,
    running: Option<(Receiver<Found>, bool)>,
    pub(super) refreshing: bool,
    auto: Auto,
}

#[derive(Default)]
enum Auto {
    #[default]
    Idle,
    Waiting(Instant),
    Done,
}

impl Feed {
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.request.is_some()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Problem {
    Offline,
    Limited,
}

impl Problem {
    fn text(self) -> String {
        match self {
            Self::Offline => tr("Can't reach the Git hosts right now").into(),
            Self::Limited => tr("A Git host asked RimHub to wait. Try again later.").into(),
        }
    }
}

/// What a host answered.
pub(super) enum Answer {
    List {
        releases: Vec<forge::Release>,
        etag: Option<String>,
        modified: Option<String>,
        rate: forge::Rate,
    },
    Unchanged(forge::Rate),
    /// No such repository, or it has no releases page.
    Missing(forge::Rate),
    /// 403 or 429: slow down.
    Refused(forge::Rate),
    Offline,
}

/// The one call this source makes. A canned one stands in for tests and made-up mods.
pub(super) trait Ask: Send + Sync {
    fn releases(&self, repo: &forge::Repo, kept: &Kept) -> Answer;
}

struct Web;

impl Ask for Web {
    fn releases(&self, repo: &forge::Repo, kept: &Kept) -> Answer {
        let mut request = super::details::agent().get(repo.request());
        if repo.kind == forge::Kind::GitHub {
            request = request.header("accept", "application/vnd.github+json");
        }
        if let Some(etag) = &kept.etag {
            request = request.header("if-none-match", etag);
        }
        if let Some(modified) = &kept.modified {
            request = request.header("if-modified-since", modified);
        }
        let Ok(mut answer) = request.config().http_status_as_error(false).build().call() else {
            return Answer::Offline;
        };
        let header = |name: &str| {
            answer
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .filter(|value| value.len() <= 128)
                .map(str::to_owned)
        };
        let rate = forge::rate(repo.kind, header);
        let (etag, modified) = (header("etag"), header("last-modified"));
        match answer.status().as_u16() {
            200 => match answer
                .body_mut()
                .with_config()
                .limit(1024 * 1024)
                .read_to_string()
            {
                Ok(json) => ok_answer(repo.kind, &json, etag, modified, rate),
                Err(_) => Answer::Offline,
            },
            304 => Answer::Unchanged(rate),
            403 | 429 => Answer::Refused(rate),
            400..=499 | 301 | 302 | 307 | 308 => Answer::Missing(rate),
            _ => Answer::Offline,
        }
    }
}

/// A 200 that is a list of releases. Anything else (an HTML error page, say) is a failure, so
/// it neither empties what is held nor keeps a validator.
fn ok_answer(
    kind: forge::Kind,
    json: &str,
    etag: Option<String>,
    modified: Option<String>,
    rate: forge::Rate,
) -> Answer {
    if !json.trim_start().starts_with('[')
        || serde_json::from_str::<serde_json::Value>(json).is_err()
    {
        return Answer::Offline;
    }
    Answer::List {
        releases: forge::parse(kind, json),
        etag,
        modified,
        rate,
    }
}

/// A real window with a real game gets the network; headless runs and made-up mods don't.
pub fn attach(app: &mut App, headless: bool) {
    if !headless && app.game.is_some() {
        app.hub.releases.ask = Some(Arc::new(Web));
    }
}

/// One mod that may have releases.
#[derive(Clone)]
struct Candidate {
    /// A Git checkout: its remote says the repository.
    path: Option<PathBuf>,
    /// The link its About page gives, when there is no checkout.
    link: Option<String>,
    package: String,
}

/// Which mods are asked about, from what is in memory. About links only with their switch.
fn candidates(app: &App, only: Option<&BTreeSet<String>>) -> Vec<Candidate> {
    let Some(game) = &app.game else {
        return Vec::new();
    };
    let with_links = app.settings.prefs.git_releases_workshop;
    [Side::Active, Side::Inactive]
        .into_iter()
        .flat_map(|side| app.mods.list(side).iter().copied())
        .filter_map(|uid| {
            let installed = game.library.get(app.mods.get(uid)?.installed?)?;
            let package = installed.key()?;
            if installed.leftover
                || app.hub.seen.muted.contains(&package)
                || only.is_some_and(|set| !set.contains(&package))
            {
                return None;
            }
            if rimstack_core::kept::updates::asks_git(installed.source, installed.git, false) {
                return Some(Candidate {
                    path: Some(installed.path.clone()),
                    link: None,
                    package,
                });
            }
            let about = installed.about.as_ref().ok()?;
            // Whole words, so a GitLab group path stays whole.
            let link = (with_links
                && installed.source != rimstack_core::rimworld::paths::Source::Official)
                .then(|| {
                    about
                        .url
                        .as_deref()?
                        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '<' | '>'))
                        .find_map(forge::Repo::from_url)
                        .map(|repo| repo.page())
                })
                .flatten()?;
            Some(Candidate {
                path: None,
                link: Some(link),
                package,
            })
        })
        .collect()
}

/// Called after a library scan: tags are looked at again.
pub(super) fn scanned(app: &mut App) {
    app.hub.releases.scan = true;
}

/// The Hub's Refresh: asks about the scope's mods (or one mod), when the switch is on.
pub(super) fn refresh(app: &mut App, name: Option<&str>) -> Result<Option<String>, String> {
    if !app.settings.prefs.git_releases || app.hub.releases.ask.is_none() {
        return Ok(None);
    }
    if name.is_none()
        && !app.hub.view.sources.is_empty()
        && !app.hub.view.sources.contains(&Source::Release)
    {
        return Ok(None);
    }
    let scope = match name {
        Some(name) => super::view::Scope::Mod {
            name: name.to_owned(),
        },
        None => app.hub.view.scope.clone(),
    };
    let uids = super::git::scope_uids(app, &scope)?;
    let packages: BTreeSet<String> = uids
        .into_iter()
        .filter_map(|uid| {
            let installed = app
                .game
                .as_ref()?
                .library
                .get(app.mods.get(uid)?.installed?)?;
            installed.key()
        })
        .collect();
    if candidates(app, Some(&packages)).is_empty() {
        return Ok(None);
    }
    request(&mut app.hub.releases, Some(packages));
    let feed = &mut app.hub.releases;
    feed.manual = true;
    feed.refreshing = true;
    if app.waker.is_none() {
        poll(app);
    }
    Ok(Some(tr("Reading Git releases…").into()))
}

fn request(feed: &mut Feed, packages: Option<BTreeSet<String>>) {
    feed.request = match (feed.request.take(), packages) {
        (None, packages) => Some(packages),
        (Some(None), _) | (_, None) => Some(None),
        (Some(Some(mut held)), Some(more)) => {
            held.extend(more);
            Some(Some(held))
        }
    };
}

/// What the Settings switches do (`Action::HubGitReleases`, `HubGitReleasesWorkshop`).
pub(super) fn set_switch(app: &mut App, workshop: bool, on: bool) -> String {
    let prefs = &mut app.settings.prefs;
    let field = if workshop {
        &mut prefs.git_releases_workshop
    } else {
        &mut prefs.git_releases
    };
    if *field != on {
        *field = on;
        app.settings.changed();
    }
    if !on && !workshop {
        app.hub.releases.request = None;
        app.hub.releases.auto = Auto::Idle;
    }
    match (workshop, on) {
        (false, true) => tr("Releases of Git mods are asked about"),
        (false, false) => tr("Releases are no longer asked about"),
        (true, true) => tr("Workshop mods that link to Git are asked about too"),
        (true, false) => tr("Only Git checkouts are asked about"),
    }
    .into()
}

struct Job {
    candidates: Vec<Candidate>,
    /// Release items already kept.
    held: Vec<Held>,
    cache: Cache,
    /// Ask the hosts (otherwise only look at tags).
    asking: bool,
    /// On a run over every mod: the package ids installed, so repositories of mods that are gone
    /// are forgotten. A mod only muted or not asked about right now keeps its wait.
    installed: Option<BTreeSet<String>>,
}

struct Held {
    id: String,
    key: String,
    tag: String,
    time: u64,
}

#[derive(Default)]
struct Found {
    cache: Cache,
    items: Vec<Item>,
    /// Repositories whose list was just read: their older items not in it go.
    fresh: BTreeMap<String, BTreeSet<String>>,
    states: BTreeMap<String, State>,
    problem: Option<Problem>,
}

struct Known {
    repo: forge::Repo,
    package: String,
    path: Option<PathBuf>,
    /// `HEAD` and upstream joined, or empty.
    tip: String,
    behind: bool,
}

impl Known {
    fn of(c: Candidate) -> Option<Self> {
        match (&c.path, &c.link) {
            (Some(path), _) => {
                let repo = forge::Repo::from_url(&git::page(path)?)?;
                let head = git::head(path).ok();
                let upstream = git::upstream(path).ok();
                Some(Self {
                    repo,
                    package: c.package,
                    tip: format!(
                        "{}:{}",
                        head.as_deref().unwrap_or_default(),
                        upstream.as_deref().unwrap_or_default()
                    ),
                    behind: git::commits_behind(path).is_ok_and(|n| n > 0),
                    path: c.path,
                })
            }
            (None, Some(link)) => Some(Self {
                repo: forge::Repo::from_url(link)?,
                package: c.package,
                path: None,
                tip: String::new(),
                behind: false,
            }),
            _ => None,
        }
    }
}

/// What a request to one repository came to.
enum Outcome {
    List(Vec<forge::Release>, Option<String>, Option<String>),
    Same,
    Missing,
}

/// The budget as the threads share it.
struct Gate {
    cache: Cache,
    offline: BTreeSet<String>,
    limited: bool,
}

impl Gate {
    fn take(&mut self, host: &str, at: u64) -> bool {
        if self.offline.contains(host) {
            return false;
        }
        if self.cache.allowance(host, at) == 0 {
            self.limited = true;
            return false;
        }
        self.cache.asked.push(at);
        if let Some(window) = self.cache.hosts.get_mut(host)
            && window.reset > at
            && let Some(remaining) = &mut window.remaining
        {
            *remaining = remaining.saturating_sub(1);
        }
        true
    }

    fn note(&mut self, host: &str, rate: forge::Rate, refused: bool, at: u64) {
        let window = self.cache.hosts.entry(host.to_owned()).or_default();
        if let Some(wait) = rate.retry_after {
            window.remaining = Some(0);
            window.reset = at + wait.clamp(30, HOUR);
        } else if rate.remaining.is_some() {
            window.remaining = rate.remaining;
            window.reset = rate.reset.unwrap_or(at + HOUR);
        } else if refused {
            window.remaining = Some(0);
            window.reset = at + 300;
        }
    }
}

fn run(job: Job, ask: Option<&dyn Ask>, at: u64) -> Found {
    let Job {
        mut candidates,
        held,
        cache,
        asking,
        installed,
    } = job;
    // A checkout says more than a link does, so it names the repository first.
    candidates.sort_by_key(|c| c.path.is_none());
    let mut known: Vec<Known> = Vec::new();
    for known_one in candidates.into_iter().filter_map(Known::of) {
        if !known.iter().any(|k| k.repo.key() == known_one.repo.key()) {
            known.push(known_one);
        }
    }
    let mut found = Found::default();
    let gate = Mutex::new(Gate {
        cache,
        offline: BTreeSet::new(),
        limited: false,
    });
    let mut done: Vec<(usize, Outcome)> = Vec::new();
    if let (Some(ask), true) = (ask, asking) {
        let due: Vec<usize> = {
            let gate = gate.lock().unwrap();
            (0..known.len())
                .filter(|&i| gate.cache.due(&known[i].repo.key(), &known[i].tip, at))
                .collect()
        };
        done = ask_all(ask, &known, due, &gate, at);
    }
    let gate = gate.into_inner().unwrap();
    found.cache = gate.cache;
    found.problem = if !gate.offline.is_empty() {
        Some(Problem::Offline)
    } else {
        gate.limited.then_some(Problem::Limited)
    };
    let mut lists: BTreeMap<usize, Vec<forge::Release>> = BTreeMap::new();
    for (i, outcome) in done {
        let key = known[i].repo.key();
        let kept = found.cache.repos.entry(key.clone()).or_default();
        kept.asked = at;
        kept.tip = known[i].tip.clone();
        kept.package = known[i].package.clone();
        match outcome {
            Outcome::List(mut list, etag, modified) => {
                kept.etag = etag;
                kept.modified = modified;
                list.sort_by_key(|r| std::cmp::Reverse(r.time));
                list.dedup_by(|a, b| a.tag == b.tag);
                list.truncate(KEEP);
                found.fresh.insert(
                    key,
                    list.iter().map(|r| id_of(&known[i].repo, &r.tag)).collect(),
                );
                lists.insert(i, list);
            }
            Outcome::Same => {}
            Outcome::Missing => {
                kept.etag = None;
                kept.modified = None;
            }
        }
    }
    if let Some(installed) = &installed {
        found
            .cache
            .repos
            .retain(|_, kept| kept.package.is_empty() || installed.contains(&kept.package));
    }
    found.cache.bound();
    for (i, k) in known.iter().enumerate() {
        let key = k.repo.key();
        // The release items of this repository, newest first, as they will stand.
        let mut tags: Vec<(String, String, u64)> = match lists.get(&i) {
            Some(list) => list
                .iter()
                .map(|r| (id_of(&k.repo, &r.tag), r.tag.clone(), r.time))
                .collect(),
            None => held
                .iter()
                .filter(|h| h.key == key)
                .map(|h| (h.id.clone(), h.tag.clone(), h.time))
                .collect(),
        };
        tags.sort_by_key(|t| std::cmp::Reverse(t.2));
        for (n, (id, tag, _)) in tags.iter().enumerate() {
            let state = match &k.path {
                None => State::Info,
                Some(path) => match git::tag_in_head(path, tag) {
                    Some(true) => State::Installed,
                    // Pending only if an update would bring it in: it is in the upstream.
                    Some(false) if git::tag_reaches(path, tag, "@{upstream}") == Some(true) => {
                        State::Pending
                    }
                    Some(false) => State::Info,
                    None if n == 0 && k.behind => State::Pending,
                    None => State::Info,
                },
            };
            found.states.insert(id.clone(), state);
        }
        if let Some(list) = lists.get(&i) {
            for release in list {
                let id = id_of(&k.repo, &release.tag);
                let state = found.states.get(&id).copied().unwrap_or(State::Info);
                found
                    .items
                    .push(item(&k.repo, &k.package, release, state, k.path.is_some()));
            }
        }
    }
    found
}

fn id_of(repo: &forge::Repo, tag: &str) -> String {
    format!("release:{}:{tag}", repo.key())
}

/// At most `PER_HOST` threads per host, each taking the next repository of its host while the
/// budget and the host's own limits allow.
fn ask_all(
    ask: &dyn Ask,
    known: &[Known],
    due: Vec<usize>,
    gate: &Mutex<Gate>,
    at: u64,
) -> Vec<(usize, Outcome)> {
    let mut queues: BTreeMap<String, Mutex<VecDeque<usize>>> = BTreeMap::new();
    for i in due {
        queues
            .entry(known[i].repo.host.clone())
            .or_default()
            .get_mut()
            .unwrap()
            .push_back(i);
    }
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for (host, queue) in &queues {
            for _ in 0..PER_HOST.min(queue.lock().unwrap().len()) {
                scope.spawn(|| {
                    loop {
                        let Some(i) = queue.lock().unwrap().pop_front() else {
                            return;
                        };
                        // Taking a request and noting its answer are separate: a host's numbers
                        // are those of the last answer, so two in flight may overshoot by one.
                        if !gate.lock().unwrap().take(host, at) {
                            return;
                        }
                        let repo = &known[i].repo;
                        let kept = gate
                            .lock()
                            .unwrap()
                            .cache
                            .repos
                            .get(&repo.key())
                            .cloned()
                            .unwrap_or_default();
                        let outcome = match ask.releases(repo, &kept) {
                            Answer::List {
                                releases,
                                etag,
                                modified,
                                rate,
                            } => {
                                gate.lock().unwrap().note(host, rate, false, at);
                                Outcome::List(releases, etag, modified)
                            }
                            Answer::Unchanged(rate) => {
                                gate.lock().unwrap().note(host, rate, false, at);
                                Outcome::Same
                            }
                            Answer::Missing(rate) => {
                                gate.lock().unwrap().note(host, rate, false, at);
                                Outcome::Missing
                            }
                            Answer::Refused(rate) => {
                                let mut gate = gate.lock().unwrap();
                                gate.note(host, rate, true, at);
                                gate.limited = true;
                                return;
                            }
                            Answer::Offline => {
                                gate.lock().unwrap().offline.insert(host.clone());
                                return;
                            }
                        };
                        done.lock().unwrap().push((i, outcome));
                    }
                });
            }
        }
    });
    done.into_inner().unwrap()
}

fn item(
    repo: &forge::Repo,
    package: &str,
    release: &forge::Release,
    state: State,
    checkout: bool,
) -> Item {
    let title = if release.name.is_empty() {
        release.tag.clone()
    } else if release.name.contains(&release.tag) {
        release.name.clone()
    } else {
        format!("{}: {}", release.tag, release.name)
    };
    let link = repo.release_page(&release.tag);
    let mut acts = vec![Act::ShowDetails];
    if checkout {
        acts.push(Act::Update);
    }
    acts.push(Act::Open(link.clone()));
    Item {
        id: id_of(repo, &release.tag),
        source: Source::Release,
        mod_key: Some(package.to_owned()),
        time: release.time,
        added: 0,
        title: title.chars().take(160).collect(),
        body: release.body.clone(),
        link: Some(link),
        state,
        acts,
        changes: Vec::new(),
        git: None,
    }
}

pub(super) fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if let Some((rx, manual)) = &app.hub.releases.running {
        let manual = *manual;
        match rx.try_recv() {
            Ok(found) => {
                app.hub.releases.running = None;
                land(app, found, manual);
                changed = true;
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                app.hub.releases.running = None;
                app.hub.releases.refreshing = false;
                changed = true;
            }
        }
    }
    if app.hub.waiting || app.game.is_none() {
        return changed;
    }
    let on = app.settings.prefs.git_releases && app.hub.releases.ask.is_some();
    if !on {
        app.hub.releases.request = None;
        app.hub.releases.refreshing = false;
        app.hub.releases.auto = Auto::Idle;
    } else {
        match app.hub.releases.auto {
            Auto::Idle => app.hub.releases.auto = Auto::Waiting(Instant::now() + FIRST_WAIT),
            Auto::Waiting(at) if Instant::now() >= at => {
                app.hub.releases.auto = Auto::Done;
                request(&mut app.hub.releases, None);
            }
            _ => {}
        }
    }
    let has_items = app.hub.items.iter().any(|i| i.source == Source::Release);
    let scan = std::mem::take(&mut app.hub.releases.scan) && has_items;
    let wanted = app.hub.releases.request.take();
    let manual = std::mem::take(&mut app.hub.releases.manual);
    if !scan && wanted.is_none() {
        app.hub.releases.refreshing &= wanted.is_some();
        return changed;
    }
    let asking = wanted.is_some();
    let only = wanted.clone().flatten();
    let job = Job {
        candidates: candidates(app, only.as_ref()),
        held: app
            .hub
            .items
            .iter()
            .filter(|i| i.source == Source::Release)
            .filter_map(|i| {
                let (head, tag) = i.id.rsplit_once(':')?;
                Some(Held {
                    id: i.id.clone(),
                    key: head.strip_prefix("release:")?.to_owned(),
                    tag: tag.to_owned(),
                    time: i.time,
                })
            })
            .collect(),
        cache: app.hub.fetch.releases.clone(),
        asking,
        installed: only.is_none().then(|| {
            app.game
                .iter()
                .flat_map(|g| g.library.installed.iter())
                .filter(|m| !m.leftover)
                .filter_map(|m| m.key())
                .collect()
        }),
    };
    let ask = app.hub.releases.ask.clone().filter(|_| asking);
    let (tx, rx) = channel();
    app.hub.releases.running = Some((rx, manual));
    let wake = app.waker.clone();
    let locale = crate::language::current_locale();
    let worker = move || {
        crate::language::install(Some(locale));
        let _ = tx.send(run(job, ask.as_deref(), now()));
        if let Some(wake) = wake {
            wake();
        }
    };
    // The network never runs on the calling thread: inline only for local work or in tests.
    if app.waker.is_some() || (app.hub.releases.ask.is_some() && asking && !cfg!(test)) {
        std::thread::spawn(worker);
    } else {
        worker();
        poll(app);
    }
    true
}

fn land(app: &mut App, found: Found, manual: bool) {
    let hub = &mut app.hub;
    hub.releases.refreshing = false;
    let mut updated = false;
    if hub.fetch.releases.asked != found.cache.asked
        || hub.fetch.releases.repos.len() != found.cache.repos.len()
    {
        updated = true;
    }
    hub.fetch.releases = found.cache;
    let before = hub.items.len();
    hub.items.retain(|i| {
        if i.source != Source::Release {
            return true;
        }
        let Some(key) =
            i.id.strip_prefix("release:")
                .and_then(|rest| rest.rsplit_once(':'))
                .map(|(key, _)| key)
        else {
            return true;
        };
        found.fresh.get(key).is_none_or(|ids| ids.contains(&i.id))
    });
    let mut changed = hub.items.len() != before;
    for item in &mut hub.items {
        if item.source == Source::Release
            && let Some(state) = found.states.get(&item.id)
            && item.state != *state
        {
            item.state = *state;
            changed = true;
        }
    }
    let count = hub.items.len();
    hub.add_at(found.items, now(), true);
    changed |= hub.items.len() != count;
    if changed {
        hub.bounded();
        hub.save(true, true, false);
    }
    hub.touch();
    if updated || changed {
        hub.save_fetch();
    }
    if manual && let Some(problem) = found.problem {
        app.notice = problem.text();
    }
}

/// The row's Update: pulls the checkout, as the Git commits row does.
pub(super) fn update(app: &mut App, id: &str, item: &Item) -> Result<String, String> {
    let uid = item.mod_key.as_deref().and_then(|key| app.find(key));
    let uid = uid
        .filter(|uid| {
            super::state(app, item) == State::Pending && super::git::available(app, *uid).is_some()
        })
        .ok_or(tr("This news item has no update waiting"))?;
    let said = app.run(&Action::ModUpdate {
        name: format!("#{uid}"),
    })?;
    super::mark_read(&mut app.hub, id);
    Ok(said)
}

/// The Settings switches, for `--describe`.
pub fn describe(app: &App) -> serde_json::Value {
    let prefs = &app.settings.prefs;
    let cache = &app.hub.fetch.releases;
    serde_json::json!({
        "on": prefs.git_releases,
        "workshop_links": prefs.git_releases_workshop,
        "budget": RELEASE_BUDGET,
        "asked_this_hour": cache.asked.iter().filter(|t| **t + HOUR > now()).count(),
        "repositories": cache.repos.len(),
    })
}

#[cfg(test)]
mod tests;
