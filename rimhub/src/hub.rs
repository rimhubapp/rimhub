//! The hub (ROADMAP 10): what changed in the player's mods, as one feed with read and unread.
//!
//! This is the store and the local source: items, read state, mutes, the files under
//! `<data>/RimHub/hub/` (`store`), and About.xml changes found after each library scan (`about`).
//! No network and no screen yet; the screen and the fetching sources follow in later packages,
//! so a few names here have no caller until then.
//!
//! **Read state.** An item is unread when it is newer than the `read_before` watermark, unless
//! the player marked it read, or it is older but marked unread. Muting a mod hides its items and
//! takes them out of the count; unmuting brings them back as they were.
//!
//! **Files.** Read on a thread when the window opens and written on a thread of its own after
//! each change; nothing is written until the read has landed, so a quick first change can't
//! replace the file with less. Headless runs and made-up mods keep the feed for the run only.
pub mod about;
pub(crate) mod details;
pub(crate) mod git;
pub(crate) mod news;
pub(crate) mod releases;
pub mod steam;
pub mod store;
pub mod view;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};

use rune::Waker;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::app::{Action, App};
use crate::language::tr;
use crate::tr;

/// Where an item came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Steam,
    Commit,
    Release,
    About,
    RimWorld,
    You,
}

/// Whether an item describes an update that is not on disk yet. Recomputed on load by the
/// sources that can tell; kept here for those that can't.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Pending,
    Installed,
    #[default]
    Info,
}

/// What a row offers to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Update,
    ShowInList,
    ShowDetails,
    Open(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// "steam:<wid>:<time>", "git:<folder>:<sha>", "release:<host/o/r>:<tag>",
    /// "about:<pkgid>:<hash>", "news:<gid>", "you:<journal id>".
    pub id: String,
    pub source: Source,
    /// The package id, folded; `None` for RimWorld's news.
    #[serde(default)]
    pub mod_key: Option<String>,
    /// Seconds since 1970: when the thing happened, which is what the feed is ordered by.
    pub time: u64,
    /// When the item entered the store, which is what read and unread go by: a commit fetched
    /// late is new to the player, and one dated in the future isn't unread forever.
    #[serde(default)]
    pub added: u64,
    /// Plain text, for items whose words come from outside (a note's first sentence, a commit
    /// subject). Empty when `changes` says it.
    #[serde(default)]
    pub title: String,
    /// Plain text.
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub state: State,
    #[serde(default)]
    pub acts: Vec<Act>,
    /// What changed, as data: written as sentences when shown, so a language switch re-renders
    /// items already kept. The first is the title, the rest lead the body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<about::Change>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<git::Summary>,
}

impl Item {
    /// The title, in the language on screen.
    pub fn title(&self) -> String {
        if let Some(summary) = &self.git {
            return summary.title(self.state);
        }
        if self.source == Source::Steam && self.title.is_empty() {
            return tr("No note written").to_owned();
        }
        if self.source == Source::RimWorld && self.title.is_empty() {
            return tr("RimWorld news").to_owned();
        }
        self.changes
            .first()
            .map_or_else(|| self.title.clone(), about::Change::said)
    }

    /// The body, in the language on screen: the sentences after the first, then `body`.
    pub fn body(&self) -> String {
        if let Some(summary) = &self.git {
            return [
                (!self.body.is_empty()).then(|| self.body.clone()),
                summary.folded(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        }
        let mut lines: Vec<String> = self.changes.iter().skip(1).map(|c| c.said()).collect();
        if !self.body.is_empty() {
            lines.push(self.body.clone());
        }
        lines.join("\n")
    }

    pub fn full_body(&self) -> String {
        let mut body = self.body();
        if let Some(summary) = &self.git
            && !summary.details.is_empty()
        {
            body.push_str("\n\n");
            body.push_str(&summary.details);
        }
        body
    }
}

/// `seen.json`: where the player is up to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// Items at or before this time are read, unless listed in `unread`. 0 until first set.
    #[serde(default)]
    pub read_before: u64,
    /// Newer items the player marked read.
    #[serde(default)]
    pub read: BTreeSet<String>,
    /// Older items the player marked unread.
    #[serde(default)]
    pub unread: BTreeSet<String>,
    /// Folded package ids whose items are hidden.
    #[serde(default)]
    pub muted: BTreeSet<String>,
    /// Newest Workshop note encountered, by Workshop id.
    #[serde(default)]
    pub steam: BTreeMap<String, u64>,
    /// Newest item held from the other fetched sources, by `held_key`: a repository's releases,
    /// RimWorld's news. Something older than this that isn't in the feed was dropped (aged out,
    /// cleared by a bound), so a source that lists its history again doesn't bring it back. A
    /// release published later but dated before the newest held is skipped the same way.
    #[serde(default)]
    pub newest: BTreeMap<String, u64>,
}

/// What an item's newest-held time is kept under: its repository for a release, `news` for
/// RimWorld's. The other sources keep their own marks (`steam`, the checkouts' heads, the About
/// fingerprints).
fn held_key(item: &Item) -> Option<String> {
    match item.source {
        Source::Release => {
            let (repo, _) = item.id.strip_prefix("release:")?.rsplit_once(':')?;
            Some(format!("release:{repo}"))
        }
        Source::RimWorld => Some("news".into()),
        _ => None,
    }
}

impl Seen {
    /// Unread by the watermark and the player's marks, whether or not its mod is muted: what
    /// keeping and pruning go by.
    pub fn unread_item(&self, item: &Item) -> bool {
        if self.unread.contains(&item.id) {
            true
        } else if self.read.contains(&item.id) {
            false
        } else {
            item.added > self.read_before
        }
    }

    /// Unread and shown: what bounds keep, and what the count counts. A muted mod's items are
    /// never either.
    pub fn protected(&self, item: &Item) -> bool {
        !self.is_muted(item) && self.unread_item(item)
    }

    pub fn is_muted(&self, item: &Item) -> bool {
        item.mod_key
            .as_ref()
            .is_some_and(|k| self.muted.contains(k))
    }
}

/// On first open the last week is unread and older items arrive read (decision 3).
const FIRST_UNREAD_DAYS: u64 = 7;

#[derive(Default)]
pub struct Hub {
    /// Newest first.
    pub items: Vec<Item>,
    pub seen: Seen,
    pub steam: steam::Steam,
    git: git::Feed,
    releases: releases::Feed,
    news: news::Feed,
    fetch: steam::Fetch,
    /// The About fingerprints of the last scan, by folded package id.
    pub about: BTreeMap<String, about::Fingerprint>,
    /// `<data>/RimHub/hub/`; `None` keeps the feed for this run only.
    pub dir: Option<PathBuf>,
    reading: Option<Receiver<store::Loaded>>,
    /// From `attach` until the files are read: nothing is written or changed meanwhile.
    waiting: bool,
    /// A library scan waits for the fingerprints to be read.
    rescan: bool,
    writer: Option<store::Writer>,
    /// What the screen shows: filters and open rows. Survives `attach`.
    pub view: view::View,
    /// Bumped by every change to what the feed is made of, so it is worked out again only then.
    rev: Cell<u64>,
    feed: RefCell<Option<(view::Key, Rc<view::Feed>)>>,
}

/// `<data>/RimHub/hub/`, beside the lists folder.
pub fn default_dir() -> Option<PathBuf> {
    Some(crate::history::default_file()?.with_file_name("hub"))
}

fn now() -> u64 {
    crate::launches::now()
}

impl Hub {
    /// Keeps the hub in `dir` from now on, read again from there; what was held goes.
    pub fn attach(&mut self, dir: Option<PathBuf>) {
        *self = Hub {
            waiting: dir.is_some(),
            dir,
            rescan: true,
            view: std::mem::take(&mut self.view),
            ..Hub::default()
        };
        self.touch();
        self.start_week();
    }

    fn start_week(&mut self) {
        if self.seen.read_before == 0 {
            self.seen.read_before = now().saturating_sub(FIRST_UNREAD_DAYS * 86_400);
        }
    }

    /// Reads the files: on a thread with a window, in place without.
    pub fn read(&mut self, waker: Option<&Waker>) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(store::load(&dir, now()));
                    waker();
                });
                self.reading = Some(rx);
            }
            None => self.landed(store::load(&dir, now())),
        }
    }

    fn landed(&mut self, read: store::Loaded) {
        // What was added before the files arrived (an update applied in the first moments) is
        // kept beside what was read, with its read marks.
        let early = std::mem::take(&mut self.items);
        let early_read = std::mem::take(&mut self.seen.read);
        self.items = read.items;
        let held: BTreeSet<String> = self.items.iter().map(|i| i.id.clone()).collect();
        self.items
            .extend(early.into_iter().filter(|i| !held.contains(&i.id)));
        self.seen = read.seen;
        self.seen.read.extend(early_read);
        self.about = read.about;
        self.git.heads = read.git;
        self.fetch = read.fetch;
        self.view.checked = self.fetch.checked;
        self.waiting = false;
        self.start_week();
        self.bounded();
        self.save(true, true, false);
    }

    /// Which version of the items and read state this is.
    pub fn revision(&self) -> u64 {
        self.rev.get()
    }

    /// Tells the screen and the rail that the items or the read state changed.
    pub fn touch(&self) {
        self.rev.set(self.rev.get() + 1);
    }

    pub fn is_unread(&self, item: &Item) -> bool {
        !self.seen.is_muted(item) && self.seen.unread_item(item)
    }

    /// The items the player can see: all but the muted mods'.
    pub fn shown(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| !self.seen.is_muted(i))
    }

    pub fn unread(&self) -> usize {
        self.shown().filter(|i| self.is_unread(i)).count()
    }

    pub fn fetching(&self) -> bool {
        self.view.fetching
            || self.git.refreshing
            || self.releases.refreshing
            || self.news.refreshing
    }

    /// Writes the parts that changed, on the writer's thread.
    fn save(&mut self, feed: bool, seen: bool, about: bool) {
        self.touch();
        let Some(dir) = self.dir.clone() else {
            return;
        };
        if self.waiting {
            return;
        }
        let writer = self.writer.get_or_insert_with(|| store::Writer::spawn(dir));
        writer.send(store::Snapshot {
            feed: feed.then(|| self.items.clone()),
            seen: seen.then(|| self.seen.clone()),
            about: about.then(|| self.about.clone()),
            ..store::Snapshot::default()
        });
    }

    fn save_fetch(&mut self) {
        self.bounded();
        self.save(false, false, false);
        if let Some(writer) = &self.writer {
            writer.send(store::Snapshot {
                seen: Some(self.seen.clone()),
                fetch: Some(self.fetch.clone()),
                ..store::Snapshot::default()
            });
        }
    }

    /// Adds items the player did themselves: already read, so they never count as news.
    pub fn add_read(&mut self, new: Vec<Item>) {
        let ids: Vec<String> = new.iter().map(|i| i.id.clone()).collect();
        self.add(new);
        for id in ids {
            mark_read(self, &id);
        }
    }

    /// Adds items not already kept, within bounds.
    pub fn add(&mut self, new: Vec<Item>) {
        self.add_at(new, now(), false);
    }

    /// Adds items as they enter the store at `at`: unread unless muted. With `backfill`, items
    /// older than the first-open window arrive read (decision 3), for a source that fetches
    /// history it has never shown.
    pub fn add_at(&mut self, new: Vec<Item>, at: u64, backfill: bool) {
        let known: BTreeSet<&str> = self.items.iter().map(|i| i.id.as_str()).collect();
        let window = at.saturating_sub(FIRST_UNREAD_DAYS * 86_400);
        let newest = &self.seen.newest;
        let fresh: Vec<Item> = new
            .into_iter()
            .filter(|i| !known.contains(i.id.as_str()))
            .filter(|i| {
                held_key(i).is_none_or(|key| newest.get(&key).is_none_or(|held| i.time >= *held))
            })
            .map(|mut i| {
                i.added = if backfill && i.time < window {
                    i.time
                } else {
                    at
                };
                i
            })
            .collect();
        if fresh.is_empty() {
            return;
        }
        for item in &fresh {
            if let Some(key) = held_key(item) {
                let held = self.seen.newest.entry(key).or_default();
                *held = (*held).max(item.time);
            }
        }
        if backfill {
            self.seen.read.extend(
                fresh
                    .iter()
                    .filter(|item| item.time < window && item.added > self.seen.read_before)
                    .map(|item| item.id.clone()),
            );
        }
        self.items.extend(fresh);
        self.bounded();
        self.save(true, true, false);
    }

    /// Marks read the unread items `shown` accepts (muted mods' items never count), by moving
    /// the watermark to the newest of them. Unread items it doesn't accept, and the watermark
    /// would pass, are marked unread one by one; a muted mod's are left to the watermark, since
    /// nothing shows them. Returns how many were unread.
    pub fn read_all(&mut self, shown: &dyn Fn(&Item) -> bool) -> usize {
        let targets: BTreeSet<String> = self
            .shown()
            .filter(|i| shown(i))
            .map(|i| i.id.clone())
            .collect();
        let count = self
            .items
            .iter()
            .filter(|i| targets.contains(&i.id) && self.seen.unread_item(i))
            .count();
        let Some(newest) = self
            .items
            .iter()
            .filter(|i| targets.contains(&i.id))
            .map(|i| i.added)
            .max()
        else {
            return 0;
        };
        let spared: Vec<String> = self
            .items
            .iter()
            .filter(|i| !targets.contains(&i.id) && i.added <= newest)
            .filter(|i| self.seen.protected(i))
            .map(|i| i.id.clone())
            .collect();
        self.seen.read_before = self.seen.read_before.max(newest);
        self.seen.read.retain(|id| !targets.contains(id));
        self.seen.unread.retain(|id| !targets.contains(id));
        self.seen.unread.extend(spared);
        self.bounded();
        self.save(false, true, false);
        count
    }

    fn bounded(&mut self) {
        store::bound(&mut self.items, &self.seen, now(), &store::LIMITS);
        store::prune_seen(&mut self.seen, &self.items, &store::LIMITS);
    }

    /// Compares the installed mods with the last scan's fingerprints: one item per mod that
    /// changed. The first scan only records.
    pub fn scan(
        &mut self,
        mods: &[(String, &rimstack_core::rimworld::about::About)],
        unreadable: &[String],
        at: u64,
    ) {
        let (fresh, items) = about::scan(&self.about, mods, unreadable, at);
        let changed = fresh != self.about;
        self.about = fresh;
        if !items.is_empty() {
            self.add_at(items, at, false);
        }
        if changed {
            self.save(false, false, true);
        }
    }

    /// Waits for the writer to finish (dropping it does).
    #[cfg(test)]
    pub fn settle(&mut self) {
        drop(self.writer.take());
    }
}

/// A library was just read: compare it with the last scan once the fingerprints are loaded.
pub fn scanned(app: &mut App) {
    app.hub.rescan = true;
    if let Some(wake) = &app.waker {
        wake();
    }
}

/// Lands a finished read, runs a waiting scan, and reports whether anything changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if let Some(rx) = &app.hub.reading {
        match rx.try_recv() {
            Ok(read) => {
                app.hub.reading = None;
                app.hub.landed(read);
                steam::show_problem(app);
                changed = true;
            }
            // The reading thread died: carry on for this run without the files, and without
            // writing over them.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                app.hub.reading = None;
                app.hub.waiting = false;
                app.hub.dir = None;
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    if let Some(why) = app.hub.writer.as_ref().and_then(|w| w.failure()) {
        app.notice = tr!("The news feed wasn't kept on disk: {}", why);
        changed = true;
    }
    if app.hub.rescan && !app.hub.waiting {
        app.hub.rescan = false;
        git::scanned(app);
        releases::scanned(app);
        if let Some(game) = &app.game {
            let mut mods: Vec<(String, &rimstack_core::rimworld::about::About)> = Vec::new();
            let mut unreadable = Vec::new();
            for m in game.library.installed.iter().filter(|m| !m.leftover) {
                let Some(folder) = m.path.file_name() else {
                    continue;
                };
                let folder = folder.to_string_lossy().into_owned();
                match &m.about {
                    Ok(about) => mods.push((folder, about)),
                    Err(_) => unreadable.push(folder),
                }
            }
            let before = app.hub.items.len();
            app.hub.scan(&mods, &unreadable, now());
            changed |= app.hub.items.len() != before;
        }
    }
    changed | steam::poll(app) | git::poll(app) | releases::poll(app) | news::poll(app)
}

pub fn state(app: &App, item: &Item) -> State {
    if item.source == Source::Commit {
        git::state(app, item)
    } else {
        steam::state(app, item)
    }
}

/// Exact counts over some items, for the Hub's summary line and `--describe`: never rounded
/// or capped (the rail's "99+" is the only shortened count, and its spoken label is exact).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Items counted.
    pub items: usize,
    /// Of them, unread.
    pub unread: usize,
    /// Of them, updates that are not on disk yet.
    pub pending: usize,
    /// Of them, about how many distinct mods (news that isn't about a mod is left out).
    pub mods: usize,
}

/// Counts `items` exactly, with their read state and whether they're on disk as `app` sees them.
pub fn tally<'a>(app: &App, items: impl IntoIterator<Item = &'a Item>) -> Counts {
    let mut counts = Counts::default();
    let mut mods = BTreeSet::new();
    for item in items {
        counts.items += 1;
        if app.hub.is_unread(item) {
            counts.unread += 1;
        }
        if state(app, item) == State::Pending {
            counts.pending += 1;
        }
        if let Some(key) = &item.mod_key {
            mods.insert(key.as_str());
        }
    }
    counts.mods = mods.len();
    counts
}

/// What `--describe` says.
pub fn describe(app: &App) -> serde_json::Value {
    let hub = &app.hub;
    let counts = tally(app, hub.shown());
    json!({
        "pending": counts.pending,
        "mods": counts.mods,
        "items": hub.items.len(),
        "shown": hub.shown().count(),
        "unread": hub.unread(),
        "muted": hub.seen.muted,
        "read_before": hub.seen.read_before,
        "fetching": hub.fetching(),
        "checked": hub.view.checked,
        "newest": hub.shown().take(20).map(|i| json!({
            "id": i.id, "source": i.source, "mod": i.mod_key, "time": i.time,
            "title": i.title(), "unread": hub.is_unread(i), "state": state(app, i),
        })).collect::<Vec<_>>(),
        "releases": releases::describe(app),
        "news": news::describe(app),
        "kept_in": hub.dir,
    })
}

/// Handles the hub's actions for `App::run`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    if app.hub.waiting {
        return Err(tr("The news feed is still being read").into());
    }
    let hub = &mut app.hub;
    match action {
        Action::HubWorkshop { visible, first } => {
            app.settings.prefs.hide_hub_workshop = !*visible;
            app.settings.prefs.hub_workshop_first = *first;
            app.settings.changed();
            if *visible {
                crate::workshop::discover(app);
            }
            Ok(String::new())
        }
        Action::HubRefresh { name } => {
            if app.hub.fetching() {
                return Err(tr("Already fetching change notes.").into());
            }
            let git = git::refresh(app, name.as_deref())?;
            let releases = releases::refresh(app, name.as_deref())?;
            let news = news::refresh(app, name.as_deref())?;
            let git = git.or(releases).or(news);
            if let Some(said) = &git
                && (name.is_some()
                    || (!app.hub.view.sources.is_empty()
                        && !app.hub.view.sources.contains(&Source::Steam)))
            {
                return Ok(said.clone());
            }
            let steam = steam::refresh(app, name.as_deref());
            if app.hub.view.fetching {
                steam
            } else {
                git.map_or(steam, Ok)
            }
        }
        Action::HubUpdate { id } => {
            let item = hub
                .items
                .iter()
                .find(|i| &i.id == id && matches!(i.source, Source::Commit | Source::Release))
                .cloned();
            if let Some(item) = item {
                if item.source == Source::Release {
                    releases::update(app, id, &item)
                } else {
                    git::update(app, id, &item)
                }
            } else {
                steam::update(app, id)
            }
        }
        Action::HubRead { id, read } => {
            let item = hub
                .items
                .iter()
                .find(|i| &i.id == id)
                .ok_or(tr("That news item is no longer kept"))?;
            // A mark that agrees with the watermark isn't needed, so the sets stay small.
            let newer = item.added > hub.seen.read_before;
            hub.seen.read.remove(id);
            hub.seen.unread.remove(id);
            if *read && newer {
                hub.seen.read.insert(id.clone());
            } else if !*read && !newer {
                hub.seen.unread.insert(id.clone());
            }
            hub.save(false, true, false);
            Ok(if *read {
                tr("Marked as read")
            } else {
                tr("Marked as unread")
            }
            .into())
        }
        Action::HubReadAll => {
            // What the filters show, not what they hide.
            let pass = view::pass(app);
            let count = app.hub.read_all(&|i| pass.shows(i));
            Ok(crate::tr_n!(
                count,
                "Marked {} item as read",
                "Marked {} items as read"
            ))
        }
        Action::HubScope { scope } => {
            hub.view.scope = scope.clone();
            hub.touch();
            let said = match scope {
                view::Scope::Active => tr("Showing news of the load order").into(),
                view::Scope::Installed => tr("Showing news of every installed mod").into(),
                view::Scope::Mod { name } => tr!("Showing news of {}", name),
            };
            app.layout_changed();
            Ok(said)
        }
        Action::HubSources { only } => {
            // A set in effect: the same kinds in any order, once each.
            let mut kinds: Vec<Source> = Vec::new();
            for source in only {
                if !kinds.contains(source) {
                    kinds.push(*source);
                }
            }
            hub.view.sources = kinds;
            hub.touch();
            let said = match only.is_empty() {
                true => tr("Showing every kind of news").into(),
                false => tr("Showing only the kinds you picked").into(),
            };
            app.layout_changed();
            Ok(said)
        }
        Action::HubUnreadOnly { on } => {
            hub.view.unread_only = *on;
            hub.touch();
            let said = match on {
                true => tr("Showing only what's unread").into(),
                false => tr("Showing read news too").into(),
            };
            app.layout_changed();
            Ok(said)
        }
        Action::HubSince { since } => {
            hub.view.since = *since;
            hub.touch();
            app.layout_changed();
            Ok(tr("Changed how far back the news goes").into())
        }
        Action::HubMore { id, open } => {
            if !hub.items.iter().any(|i| &i.id == id) {
                return Err(tr("That news item is no longer kept").into());
            }
            if *open {
                hub.view.open.insert(id.clone());
                // Reading it in full is reading it.
                mark_read(hub, id);
            } else {
                hub.view.open.remove(id);
            }
            hub.touch();
            Ok(match open {
                true => tr("Showing the whole note").into(),
                false => tr("Folded the note").into(),
            })
        }
        Action::HubOpen { id } => {
            let item = hub
                .items
                .iter()
                .find(|i| &i.id == id)
                .ok_or(tr("That news item is no longer kept"))?;
            let link = item
                .link
                .clone()
                .or_else(|| {
                    item.acts.iter().find_map(|a| match a {
                        Act::Open(l) => Some(l.clone()),
                        _ => None,
                    })
                })
                .filter(|l| l.starts_with("https://") || l.starts_with("http://"))
                .ok_or(tr("That news item has no page to open"))?;
            mark_read(hub, id);
            // A Workshop item's page opens as the player asked (in Steam or the browser).
            let link = match workshop_item(&link) {
                Some(item) => app.workshop_url(item),
                None => link,
            };
            app.opening.push(crate::info::Opening::Page(link));
            Ok(tr("Opened the page").into())
        }
        Action::HubMute { name, muted } => {
            let key = key_of(app, name)?;
            let hub = &mut app.hub;
            let changed = if *muted {
                hub.seen.muted.insert(key)
            } else {
                hub.seen.muted.remove(&key)
            };
            if changed {
                if hub.seen.muted.is_empty() {
                    hub.view.muted_open = false;
                }
                hub.save(false, true, false);
                hub.touch();
            }
            Ok(if *muted {
                tr("Muted; its news is hidden")
            } else {
                tr("Unmuted; its news is shown again")
            }
            .into())
        }
        Action::HubMutedList { open } => {
            hub.view.muted_open = *open && !hub.seen.muted.is_empty();
            hub.touch();
            Ok(match hub.view.muted_open {
                true => tr("Showing the muted mods"),
                false => tr("Muted mods folded"),
            }
            .into())
        }
        Action::HubSuggestions { open } => {
            hub.view.suggestions = *open;
            hub.touch();
            Ok(String::new())
        }
        Action::HubSourcesMenu { open } => {
            hub.view.sources_open = *open;
            hub.touch();
            Ok(match open {
                true => tr("Showing the sources of news"),
                false => tr("Sources of news closed"),
            }
            .into())
        }
        Action::HubGitReleases { on } => Ok(releases::set_switch(app, false, *on)),
        Action::HubGitReleasesWorkshop { on } => Ok(releases::set_switch(app, true, *on)),
        Action::HubNews { on } => Ok(news::set_switch(app, *on)),
        Action::HubCopy { id } => {
            let item = hub
                .items
                .iter()
                .find(|i| &i.id == id)
                .ok_or(tr("That news item is no longer kept"))?;
            let body = item.full_body();
            let text = if body.is_empty() {
                item.title()
            } else {
                format!("{}\n\n{body}", item.title())
            };
            app.clipboard = Some(text);
            Ok(tr("Copied the text").into())
        }
        Action::HubForget => {
            let count = hub.items.len();
            if hub.fetching() || hub.git.busy() || hub.releases.busy() || hub.news.busy() {
                return Err(tr("Already fetching change notes.").into());
            }
            hub.items.clear();
            hub.seen.steam.clear();
            hub.seen.newest.clear();
            hub.fetch.forget();
            hub.save(true, true, false);
            if let Some(writer) = &hub.writer {
                writer.send(store::Snapshot {
                    fetch: Some(hub.fetch.clone()),
                    ..store::Snapshot::default()
                });
            }
            Ok(crate::tr_n!(
                count,
                "Cleared {} kept item",
                "Cleared {} kept items"
            ))
        }
        _ => Err(tr("Not a hub action").into()),
    }
}

/// The Workshop id of a plain item page link (not a changelog or other page).
fn workshop_item(link: &str) -> Option<&str> {
    let id = link.strip_prefix("https://steamcommunity.com/sharedfiles/filedetails/?id=")?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// Marks one item read, as `HubRead` does.
fn mark_read(hub: &mut Hub, id: &str) {
    let Some(item) = hub.items.iter().find(|i| i.id == id) else {
        return;
    };
    let newer = item.added > hub.seen.read_before;
    hub.seen.read.remove(id);
    hub.seen.unread.remove(id);
    if newer {
        hub.seen.read.insert(id.to_owned());
    }
    hub.save(false, true, false);
}

/// The folded package id of the mod `name` names; a mod that's gone still counts if the hub
/// holds its items or its mute.
fn key_of(app: &App, name: &str) -> Result<String, String> {
    let folded = rimstack_core::rimworld::id::fold(name);
    match app.find(name).and_then(|uid| app.mods.get(uid)) {
        Some(m) if !m.id.is_empty() => Ok(rimstack_core::rimworld::id::fold(&m.id)),
        Some(_) => Err(tr!("{} has no package ID to mute by", name)),
        None if app.hub.seen.muted.contains(&folded)
            || app
                .hub
                .items
                .iter()
                .any(|i| i.mod_key.as_deref() == Some(&folded)) =>
        {
            Ok(folded)
        }
        None => app.named(name).map(|_| folded),
    }
}

/// Made-up items for tests: three mods, newest first. Times count back from `now`.
#[cfg(test)]
pub fn made_up(now: u64) -> Vec<Item> {
    let about = |key: &str, hours: u64, title: &str, body: &str, acts: Vec<Act>| Item {
        id: format!("about:{key}:{hours:016x}"),
        source: Source::About,
        mod_key: Some(key.into()),
        time: now.saturating_sub(hours * 3600),
        added: now.saturating_sub(hours * 3600),
        changes: Vec::new(),
        git: None,
        title: title.into(),
        body: body.into(),
        link: None,
        state: State::Installed,
        acts,
    };
    vec![
        about(
            "example.tools",
            1,
            "Now requires Example Core",
            "Version 1.1 → 1.2",
            vec![Act::ShowInList, Act::ShowDetails],
        ),
        about(
            "example.garden",
            30,
            "Now supports 1.6",
            "",
            vec![Act::ShowInList, Act::ShowDetails],
        ),
        Item {
            id: "news:made-up".into(),
            source: Source::RimWorld,
            mod_key: None,
            time: now.saturating_sub(24 * 40 * 3600),
            added: now.saturating_sub(24 * 40 * 3600),
            changes: Vec::new(),
            git: None,
            title: "A made-up bit of news".into(),
            body: String::new(),
            link: Some("https://example.invalid/news".into()),
            state: State::Info,
            acts: vec![Act::Open("https://example.invalid/news".into())],
        },
    ]
}

/// Gives the made-up mods package ids (the demo's have none) and fills the hub with news about
/// them: some unread, one read, old news. For the Hub scenes and the screen's tests.
pub fn made_up_feed(app: &mut App, now: u64) {
    use crate::model::Side;
    let pick =
        |app: &App, side| -> Vec<u32> { app.mods.list(side).iter().take(5).copied().collect() };
    let (active, inactive) = (pick(app, Side::Active), pick(app, Side::Inactive));
    app.mods.learn(|uid, m| {
        let ours = active.contains(&uid) || inactive.contains(&uid);
        if ours && m.id.is_empty() {
            m.id = format!("example.hub{uid}");
        }
        ours
    });
    let ids = |list: &[u32]| -> Vec<String> {
        list.iter()
            .filter_map(|&u| app.mods.get(u))
            .map(|m| m.id.clone())
            .collect()
    };
    app.hub.items = made_up_for(now, &ids(&active), &ids(&inactive));
    app.hub.seen.read_before = now.saturating_sub(40 * 3600);
    app.hub.seen.read.insert("about:made:1".into());
    app.hub.seen.read.insert("you:made:1".into());
    app.hub.touch();
}

/// Made-up items about the made-up mods `active` and `inactive` (folded package ids), for the
/// Hub scenes and the screen's tests: every kind of row, a long note, a read one, and old news.
/// Newest first; times count back from `now`.
pub fn made_up_for(now: u64, active: &[String], inactive: &[String]) -> Vec<Item> {
    let at = |list: &[String], n: usize| list.get(n).map(|k| rimstack_core::rimworld::id::fold(k));
    let hours = |h: u64| now.saturating_sub(h * 3600);
    let item =
        |id: &str, source, key: Option<String>, h: u64, title: &str, body: &str, acts: Vec<Act>| {
            Item {
                id: id.into(),
                source,
                mod_key: key,
                time: hours(h),
                added: hours(h),
                changes: Vec::new(),
                git: None,
                title: title.into(),
                body: body.into(),
                link: acts.iter().find_map(|a| match a {
                    Act::Open(l) => Some(l.clone()),
                    _ => None,
                }),
                state: State::Info,
                acts,
            }
        };
    let page = || vec![Act::Open("https://example.invalid/notes".into())];
    let mut items = vec![
        item(
            "steam:1:1",
            Source::Steam,
            at(active, 0),
            1,
            "Fixed a crash when drafting animals",
            "Fixed a crash when drafting animals. Added Korean. The settings page keeps its values after a restart, and the new tab remembers where it was left. Thanks to everyone who sent in logs, and to the translators who worked through the night to bring the new texts to eight languages. Several smaller things were tidied along the way: a tooltip that sat too far from its button, a list that forgot its scroll position, and a sound that played twice.
Known issue: the tooltip on the new gizmo is cut off at small text sizes.",
            page(),
        ),
        item(
            "about:made:1",
            Source::About,
            at(active, 1),
            3,
            "Now requires Example Core",
            "Version 1.1 → 1.2",
            vec![Act::ShowInList, Act::ShowDetails],
        ),
        item(
            "about:made:2",
            Source::About,
            at(inactive, 0),
            4,
            "Now supports 1.6",
            "",
            vec![Act::ShowInList, Act::ShowDetails],
        ),
        item(
            "you:made:1",
            Source::You,
            at(active, 4),
            6,
            "You updated this mod",
            "Version 1.8 → 1.9",
            vec![Act::ShowInList, Act::ShowDetails],
        ),
        item(
            "git:made:1",
            Source::Commit,
            at(active, 2),
            30,
            "",
            "Fix tooltip width · Update Polish",
            vec![Act::ShowDetails],
        ),
        item(
            "release:made:1",
            Source::Release,
            at(active, 3),
            24 * 3,
            "v2.3: \"Winter update\"",
            "Snow now settles on the roofs of the winter barn.
- Fixed the tooltip width
- Added Korean",
            page(),
        ),
        item(
            "release:made:2",
            Source::Release,
            at(active, 1),
            48,
            "v1.9",
            "Added a signpost for the north road.
- Updated the Polish texts",
            vec![
                Act::ShowDetails,
                Act::Update,
                Act::Open("https://example.invalid/releases".into()),
            ],
        ),
        item(
            "news:made:1",
            Source::RimWorld,
            None,
            24 * 5,
            "Patch 1.6.4520 released",
            "",
            page(),
        ),
        item(
            "steam:2:2",
            Source::Steam,
            at(active, 4),
            24 * 40,
            "Balance pass",
            "Lowered the cost of the early research projects.",
            page(),
        ),
    ];
    if let Some(commit) = items.iter_mut().find(|i| i.source == Source::Commit) {
        commit.state = State::Installed;
        commit.git = Some(git::Summary {
            checkout: "made".into(),
            count: 3,
            smaller: 1,
            details: String::new(),
        });
    }
    if let Some(release) = items.iter_mut().find(|i| i.id == "release:made:2") {
        release.state = State::Pending;
    }
    items.retain(|i| i.mod_key.is_some() || i.source == Source::RimWorld);
    // The list above groups by kind; the store keeps newest first.
    items.sort_by_key(|i| std::cmp::Reverse(i.time));
    items
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod count_tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn app() -> App {
        App::with(
            crate::model::Mods::new(rimstack_core::mods::demo::generate(4), Vec::new()),
            "test",
        )
    }

    #[test]
    fn tally_counts_items_unread_pending_and_distinct_mods_exactly() {
        let mut a = app();
        let mut items = made_up(NOW);
        items[1].state = State::Pending;
        // A second item about the same mod is one mod, two items.
        let mut again = items[0].clone();
        again.id = "about:example.tools:again".into();
        again.added = NOW - 50 * 3600;
        items.push(again);
        a.hub.seen.read_before = NOW - 2 * 3600;
        a.hub.items = items;
        let counts = tally(&a, a.hub.items.iter());
        assert_eq!(
            counts,
            Counts {
                items: 4,
                unread: 1,
                pending: 1,
                mods: 2,
            }
        );
        assert_eq!(counts.unread, a.hub.unread());
    }

    #[test]
    fn tally_of_many_items_is_never_capped() {
        let mut a = app();
        let base = made_up(NOW).remove(0);
        a.hub.seen.read_before = 0;
        a.hub.items = (0..150)
            .map(|i| Item {
                id: format!("about:example.tools:{i}"),
                ..base.clone()
            })
            .collect();
        let counts = tally(&a, a.hub.items.iter());
        assert_eq!((counts.items, counts.mods), (150, 1));
        let said = describe(&a);
        assert_eq!(said["shown"], 150);
        assert_eq!(said["pending"], 0);
        assert_eq!(said["mods"], 1);
    }

    #[test]
    fn muted_items_leave_the_described_counts() {
        let mut a = app();
        a.hub.items = made_up(NOW);
        a.hub.seen.muted.insert("example.tools".into());
        let said = describe(&a);
        assert_eq!(said["shown"], 2);
        assert_eq!(said["mods"], 1);
    }
}
