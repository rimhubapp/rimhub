use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use rimstack_core::base::markup;
use rimstack_core::rimworld::{id::fold, steamapi::ApiKey, workshop};
use rimstack_core::sources::{changes, downloads};
use serde::{Deserialize, Serialize};

use super::{
    Act, Item, Source, State, details, now, store,
    view::{Notice, Scope},
};
use crate::app::{Action, App};
use crate::language::tr;
use crate::model::Side;
use crate::tr;

const MOST_ASKED_PER_RUN: usize = 40;
const MOST_PAGES: usize = 2000;
pub(super) const MOST_CACHE_BYTES: usize = 512 * 1024;
const BETWEEN: Duration = Duration::from_millis(1500);
const RETRY: u64 = 300;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Fetch {
    pages: BTreeMap<String, PageCache>,
    pub checked: Option<u64>,
    last_asked: u64,
    refused_until: u64,
    problem: Option<Problem>,
    /// What releases from Git hosts have learned (`releases.rs`).
    pub(super) releases: super::releases::Cache,
    /// When RimWorld's news was last asked for (`news.rs`), so it is asked once a day.
    pub(super) news_asked: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PageCache {
    updated: u64,
    asked: u64,
    etag: Option<String>,
    modified: Option<String>,
}

impl Fetch {
    pub fn bound(&mut self) {
        while self.pages.len() > MOST_PAGES
            || serde_json::to_vec(self).is_ok_and(|bytes| bytes.len() > MOST_CACHE_BYTES)
        {
            let Some(id) = self
                .pages
                .iter()
                .min_by_key(|(_, page)| page.asked)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            self.pages.remove(&id);
        }
        self.releases.bound();
    }

    pub fn forget(&mut self) {
        self.pages.clear();
        self.releases.forget();
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Problem {
    Offline,
    SlowDown,
    Unlisted,
    Unreadable(usize),
}

impl Problem {
    fn text(self) -> String {
        match self {
            Self::Offline => tr("Can't reach Steam right now").into(),
            Self::SlowDown => tr("Steam kept asking RimHub to slow down. Try again later.").into(),
            Self::Unlisted => tr("Unlisted on the Workshop").into(),
            Self::Unreadable(n) => tr!("Couldn't read Workshop change notes ({}).", n),
        }
    }
}

#[derive(Clone)]
struct Target {
    id: String,
    package: String,
}

enum Page {
    Notes(Vec<changes::Note>, Option<String>, Option<String>),
    Unchanged,
    Gone,
    Refused(Option<u64>),
    Offline,
}

trait Ask: Send + Sync {
    fn key(&self, kept: bool) -> Option<ApiKey>;
    fn keyed(&self, ids: &[String], key: &ApiKey) -> Result<Vec<workshop::Details>, ()>;
    fn keyless(&self, ids: &[String]) -> Result<Vec<workshop::Details>, ()>;
    fn page(&self, id: &str, kept: &PageCache) -> Page;

    fn pause(&self, stop: &mpsc::Receiver<()>, delay: Duration) -> bool {
        matches!(
            stop.recv_timeout(delay),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    }
}

struct Web;

impl Ask for Web {
    fn key(&self, kept: bool) -> Option<ApiKey> {
        details::key(kept)
    }

    fn keyed(&self, ids: &[String], key: &ApiKey) -> Result<Vec<workshop::Details>, ()> {
        details::keyed(ids, key)
    }

    fn keyless(&self, ids: &[String]) -> Result<Vec<workshop::Details>, ()> {
        details::keyless(ids)
    }

    fn page(&self, id: &str, kept: &PageCache) -> Page {
        let agent = details::agent();
        let mut request = agent.get(link(id));
        if let Some(etag) = &kept.etag {
            request = request.header("if-none-match", etag);
        }
        if let Some(modified) = &kept.modified {
            request = request.header("if-modified-since", modified);
        }
        let mut answer = match request.config().http_status_as_error(false).build().call() {
            Ok(answer) => answer,
            Err(_) => return Page::Offline,
        };
        let header = |name| {
            answer
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .filter(|value| value.len() <= 128)
                .map(str::to_owned)
        };
        match answer.status().as_u16() {
            304 => Page::Unchanged,
            404 => Page::Gone,
            429 => Page::Refused(header("retry-after").and_then(|s| s.trim().parse().ok())),
            200 => {
                let (etag, modified) = (header("etag"), header("last-modified"));
                match answer
                    .body_mut()
                    .with_config()
                    .limit(2 * 1024 * 1024)
                    .read_to_string()
                {
                    Ok(page) => Page::Notes(changes::steam_notes(&page), etag, modified),
                    Err(_) => Page::Offline,
                }
            }
            _ => Page::Offline,
        }
    }
}

#[derive(Default)]
pub struct Steam {
    ask: Option<Arc<dyn Ask>>,
    pending: Option<(mpsc::Receiver<Event>, mpsc::Sender<()>)>,
    queued: Option<Upstream>,
    pub installed: HashMap<String, u64>,
    pub installed_copies: HashMap<String, u64>,
    offered: BTreeMap<String, u64>,
    keyed_fallback: bool,
}

pub(crate) struct Upstream {
    pub times: BTreeMap<String, u64>,
    pub fallback: bool,
    pub offline: bool,
}

enum Event {
    Page(String, PageCache, Vec<Item>),
    Wait(u64),
    Finished {
        times: BTreeMap<String, u64>,
        checked: Option<u64>,
        problem: Option<Problem>,
        until: u64,
        fallback: bool,
    },
}

pub fn attach(app: &mut App, headless: bool) {
    if !headless && app.game.is_some() {
        app.hub.steam.ask = Some(Arc::new(Web));
    }
}

pub fn workshop_mod(app: &App, uid: u32) -> bool {
    target(app, uid).is_some()
}

fn target(app: &App, uid: u32) -> Option<Target> {
    let m = app.mods.get(uid)?;
    let installed = app.game.as_ref()?.library.get(m.installed?)?;
    if installed.leftover
        || (!m.workshop && !downloads::is_copy(installed))
        || !workshop::is_id(&installed.folder)
        || m.id.is_empty()
    {
        return None;
    }
    Some(Target {
        id: installed.folder.clone(),
        package: fold(&m.id),
    })
}

pub(crate) fn eligible_ids(app: &App) -> HashSet<String> {
    targets(app, &Scope::Installed)
        .into_iter()
        .map(|m| m.id)
        .collect()
}

fn targets(app: &App, scope: &Scope) -> Vec<Target> {
    let mut unique = HashSet::new();
    let candidates: Vec<_> = match scope {
        Scope::Mod { name } => app.find(name).into_iter().collect(),
        Scope::Installed => [Side::Active, Side::Inactive]
            .into_iter()
            .flat_map(|side| app.mods.list(side))
            .copied()
            .collect(),
        Scope::Active => app.mods.list(Side::Active).to_vec(),
    };
    candidates
        .into_iter()
        .filter_map(|uid| target(app, uid))
        .filter(|m| !app.hub.seen.muted.contains(&m.package) && unique.insert(m.id.clone()))
        .collect()
}

pub(super) fn refresh(app: &mut App, name: Option<&str>) -> Result<String, String> {
    if app.game.is_none() {
        return Err(tr("Fetching change notes needs an installed game.").into());
    }
    if app.hub.steam.ask.is_none() {
        return Err(tr(
            "Update checks run only in the window: headless runs never use the network",
        )
        .into());
    }
    if app.hub.view.fetching {
        return Err(tr("Already fetching change notes.").into());
    }
    if app.hub.fetch.refused_until > now() {
        show_problem(app);
        return Err(app.hub.fetch.problem.unwrap_or(Problem::SlowDown).text());
    }
    let mods = if let Some(name) = name {
        let uid = app.named(name)?;
        if target(app, uid).is_none() {
            return Err(tr!(
                "{} isn't from the Steam Workshop, so it has no change notes",
                name
            ));
        }
        targets(
            app,
            &Scope::Mod {
                name: name.to_owned(),
            },
        )
    } else {
        if !app.hub.view.sources.is_empty() && !app.hub.view.sources.contains(&Source::Steam) {
            return Ok(tr("No Workshop change notes to fetch.").into());
        }
        targets(app, &app.hub.view.scope)
    };
    if mods.is_empty() {
        return Ok(tr("No Workshop change notes to fetch.").into());
    }
    start(app, mods, None);
    Ok(tr("Fetching change notes…").into())
}

pub(crate) fn after_check(app: &mut App, answer: Upstream) {
    if app.settings.prefs.mod_checks && app.hub.steam.ask.is_some() {
        app.hub.steam.queued = Some(answer);
    }
}

fn start(app: &mut App, mods: Vec<Target>, upstream: Option<Upstream>) {
    let Some(ask) = app.hub.steam.ask.clone() else {
        return;
    };
    let (send, receive) = mpsc::channel();
    let (cancel, stop) = mpsc::channel();
    let wake = app.waker.clone();
    let locale = crate::language::current_locale();
    let job = Job {
        targets: mods,
        fetch: app.hub.fetch.clone(),
        held: app.hub.seen.steam.clone(),
        installed: app
            .hub
            .steam
            .installed_copies
            .iter()
            .chain(&app.hub.steam.installed)
            .map(|(id, &time)| (id.clone(), time))
            .collect(),
        keep_key: app.settings.prefs.steam_key_kept,
    };
    app.hub.steam.pending = Some((receive, cancel));
    app.hub.view.fetching = true;
    app.hub.fetch.last_asked = now();
    let worker = move || {
        crate::language::install(Some(locale));
        job.run(ask.as_ref(), upstream, &stop, |event| {
            let sent = send.send(event).is_ok();
            if sent && let Some(wake) = &wake {
                wake();
            }
            sent
        });
    };
    if app.waker.is_some() {
        std::thread::spawn(worker);
    } else {
        // Only injected canned transports are available headless.
        worker();
        poll(app);
    }
}

struct Job {
    targets: Vec<Target>,
    fetch: Fetch,
    held: BTreeMap<String, u64>,
    installed: HashMap<String, u64>,
    keep_key: bool,
}

impl Job {
    fn run(
        self,
        ask: &dyn Ask,
        upstream: Option<Upstream>,
        stop: &mpsc::Receiver<()>,
        tell: impl Fn(Event) -> bool,
    ) {
        let ids: Vec<_> = self.targets.iter().map(|m| m.id.clone()).collect();
        let mut answer = upstream.unwrap_or_else(|| {
            let key = ask.key(self.keep_key);
            let (answer, fallback) = details::with_fallback(
                &ids,
                key.as_ref(),
                |ids, key| ask.keyed(ids, key),
                |ids| ask.keyless(ids),
            );
            Upstream {
                offline: answer.is_err(),
                fallback: fallback || self.keep_key && key.is_none(),
                times: answer
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|d| d.updated > 0 && !d.banned)
                    .map(|d| (d.id, d.updated))
                    .collect(),
            }
        });
        let mut checked = None;
        let queue: Vec<_> = self
            .targets
            .into_iter()
            .filter_map(|m| {
                let updated = answer
                    .times
                    .get(&m.id)
                    .copied()
                    .unwrap_or(0)
                    .max(self.installed.get(&m.id).copied().unwrap_or(0));
                let page = self.fetch.pages.get(&m.id).cloned().unwrap_or_default();
                let held = self.held.get(&m.id).copied().unwrap_or(0);
                (updated > held.max(page.updated)).then_some((m, updated, page))
            })
            .take(MOST_ASKED_PER_RUN)
            .collect();
        if queue.is_empty() && !answer.offline {
            checked = Some(now());
        }
        let recent_page = self
            .fetch
            .pages
            .values()
            .map(|page| page.asked)
            .max()
            .is_some_and(|last| now().saturating_sub(last) < 2);
        let mut problem = answer.offline.then_some(Problem::Offline);
        let mut until = 0;
        let mut unreadable = 0;
        for (at, (m, updated, mut kept)) in queue.into_iter().enumerate() {
            if (at > 0 || recent_page) && !ask.pause(stop, BETWEEN) {
                return;
            }
            let mut refusals = 0;
            let page = loop {
                match ask.page(&m.id, &kept) {
                    Page::Refused(wait) => {
                        refusals += 1;
                        let Some(delay) = pause_after_refusal(refusals, wait) else {
                            break Page::Refused(wait);
                        };
                        if !tell(Event::Wait(now().saturating_add(delay)))
                            || !ask.pause(stop, Duration::from_secs(delay))
                        {
                            return;
                        }
                    }
                    page => break page,
                }
            };
            kept.asked = now();
            let mut items = Vec::new();
            match page {
                Page::Refused(wait) => {
                    problem = Some(Problem::SlowDown);
                    until = now().saturating_add(wait.unwrap_or(RETRY).clamp(30, 3600));
                    break;
                }
                Page::Offline => {
                    problem = Some(Problem::Offline);
                    until = now().saturating_add(30);
                    break;
                }
                Page::Gone => {
                    problem.get_or_insert(Problem::Unlisted);
                    kept.etag = None;
                    kept.modified = None;
                }
                Page::Unchanged => {}
                Page::Notes(mut notes, etag, modified) => {
                    if notes.is_empty() {
                        unreadable += 1;
                    }
                    kept.etag = etag;
                    kept.modified = modified;
                    notes.sort_by_key(|n| std::cmp::Reverse(n.time));
                    notes.dedup_by_key(|n| n.time);
                    items.extend(
                        notes
                            .into_iter()
                            .take(store::LIMITS.notes)
                            .map(|note| item(&m.id, m.package.clone(), note)),
                    );
                }
            }
            checked = Some(now());
            kept.updated = updated;
            if !tell(Event::Page(m.id, kept, items)) {
                return;
            }
        }
        if unreadable > 0 && problem.is_none() {
            problem = Some(Problem::Unreadable(unreadable));
        }
        if answer.offline && until == 0 {
            until = now().saturating_add(30);
        }
        if answer.offline {
            answer.times.clear();
        }
        tell(Event::Finished {
            times: answer.times,
            checked,
            problem,
            until,
            fallback: answer.fallback,
        });
    }
}

pub(super) fn show_problem(app: &mut App) {
    let fetch = &app.hub.fetch;
    app.hub.view.checked = fetch.checked;
    app.hub.view.notice = match fetch.problem {
        Some(Problem::SlowDown) if app.hub.view.fetching && fetch.refused_until > now() => {
            Some(Notice::Refused {
                until: fetch.refused_until,
            })
        }
        Some(Problem::Offline) => Some(Notice::Offline),
        Some(problem) => Some(Notice::Failed(problem.text())),
        None => None,
    };
}

pub(super) fn poll(app: &mut App) -> bool {
    let mut changed = false;
    while let Some((receive, _)) = &app.hub.steam.pending {
        let event = match receive.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => Event::Finished {
                times: BTreeMap::new(),
                checked: None,
                problem: Some(Problem::Offline),
                until: 0,
                fallback: false,
            },
        };
        changed = true;
        match event {
            Event::Page(id, kept, items) => {
                app.hub.fetch.pages.insert(id, kept);
                app.hub.fetch.refused_until = 0;
                app.hub.fetch.problem = None;
                if let Some(item) = items.first()
                    && let Some((id, _)) = identity(item)
                {
                    let held = app.hub.seen.steam.entry(id.to_owned()).or_default();
                    *held = (*held).max(item.time);
                }
                app.hub.add_at(items, now(), true);
            }
            Event::Wait(until) => {
                app.hub.fetch.problem = Some(Problem::SlowDown);
                app.hub.fetch.refused_until = until;
            }
            Event::Finished {
                times,
                checked,
                problem,
                until,
                fallback,
            } => {
                app.hub.steam.pending = None;
                app.hub.steam.keyed_fallback |= fallback;
                app.hub.steam.offered.extend(times);
                app.hub.view.fetching = false;
                app.hub.fetch.checked = checked.or(app.hub.fetch.checked);
                app.hub.fetch.refused_until = until;
                app.hub.fetch.problem = problem;
                if let Some(problem) = problem {
                    app.notice = problem.text();
                }
            }
        }
        app.hub.fetch.bound();
        app.hub.save_fetch();
        show_problem(app);
    }
    if !app.settings.prefs.mod_checks {
        app.hub.steam.queued = None;
    }
    if !app.hub.waiting
        && !app.hub.view.fetching
        && app.hub.fetch.refused_until <= now()
        && let Some(upstream) = app.hub.steam.queued.take()
    {
        let mods = targets(app, &Scope::Installed);
        if !mods.is_empty() {
            start(app, mods, Some(upstream));
            changed = true;
        }
    }
    changed
}

pub fn fallback(app: &App) -> bool {
    app.hub.steam.keyed_fallback && app.settings.prefs.steam_key_kept
}

fn link(id: &str) -> String {
    format!("https://steamcommunity.com/sharedfiles/filedetails/changelog/{id}")
}

pub(crate) fn identity(item: &Item) -> Option<(&str, u64)> {
    let (id, at) = item.id.strip_prefix("steam:")?.split_once(':')?;
    Some((id, at.parse().ok()?))
}

/// None once `refusals` passes four: then asking stops. Steam's own figure stands when it is
/// longer; without one the pause doubles from half a minute. Kept here since RimStack's core
/// dropped it for its own fetch loop.
fn pause_after_refusal(refusals: u32, asked_by_steam: Option<u64>) -> Option<u64> {
    const MOST_REFUSALS: u32 = 4;
    const LONGEST: u64 = 300;
    if refusals == 0 || refusals > MOST_REFUSALS {
        return None;
    }
    let own = 30 << (refusals - 1);
    Some(own.max(asked_by_steam.unwrap_or(0)).min(LONGEST))
}

pub fn item(id: &str, package: String, note: changes::Note) -> Item {
    let mut body = markup::blocks(&note.text)
        .iter()
        .map(markup::Block::text)
        .collect::<Vec<_>>()
        .join("\n");
    body.truncate(body.floor_char_boundary(4096));
    let title = body
        .split(['\n', '.', '!', '?'])
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(160)
        .collect::<String>();
    Item {
        id: format!("steam:{id}:{}", note.time),
        source: Source::Steam,
        mod_key: Some(package),
        time: note.time,
        added: 0,
        title,
        body,
        link: Some(format!("{}#{}", link(id), note.time)),
        state: State::Info,
        acts: vec![Act::Update],
        changes: Vec::new(),
        git: None,
    }
}

pub fn state(app: &App, item: &Item) -> State {
    let Some((id, _)) = identity(item) else {
        return item.state;
    };
    match installed_time(app, id) {
        Some(have) if have >= item.time => State::Installed,
        Some(_) => State::Pending,
        None => State::Info,
    }
}

fn installed_time(app: &App, id: &str) -> Option<u64> {
    app.hub
        .steam
        .installed
        .get(id)
        .or_else(|| app.hub.steam.installed_copies.get(id))
        .copied()
        .filter(|&time| time > 0)
}

pub fn update_available(app: &App, uid: u32) -> Option<crate::mod_updates::remote::Available> {
    use crate::mod_updates::remote::{Available, Via};
    let target = target(app, uid)?;
    let have = installed_time(app, &target.id)?;
    let offered = *app.hub.steam.offered.get(&target.id)?;
    if have == 0 || offered <= have {
        return None;
    }
    let m = app.mods.get(uid)?;
    let mod_id = m.installed?;
    let installed = app.game.as_ref()?.library.get(mod_id)?;
    let via = if downloads::is_copy(installed) {
        Via::SteamCmd
    } else {
        Via::Steam
    };
    Some(Available {
        via,
        id: target.id,
        mod_id: Some(mod_id),
        name: m.name.clone(),
        active: app
            .mods
            .place(uid)
            .is_some_and(|(side, _)| side == Side::Active),
        behind: 0,
        have,
        now: offered,
    })
}

pub(super) fn update(app: &mut App, id: &str) -> Result<String, String> {
    let item = app
        .hub
        .items
        .iter()
        .find(|item| item.id == id)
        .ok_or(tr("That news item is no longer kept"))?;
    if state(app, item) != State::Pending {
        return Err(tr("This news item has no update waiting").into());
    }
    let uid = item
        .mod_key
        .as_deref()
        .and_then(|key| app.find(key))
        .ok_or(tr("This news item has no update waiting"))?;
    if app.game.is_some()
        && target(app, uid)
            .is_none_or(|target| identity(item).is_none_or(|(wid, _)| wid != target.id))
    {
        return Err(tr("This news item has no update waiting").into());
    }
    let said = app.run(&Action::ModUpdate {
        name: format!("#{uid}"),
    })?;
    super::mark_read(&mut app.hub, id);
    Ok(said)
}
#[cfg(test)]
mod tests;
