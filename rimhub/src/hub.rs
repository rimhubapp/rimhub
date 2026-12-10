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
#![allow(dead_code)]

pub mod about;
pub mod store;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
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
    /// Seconds since 1970.
    pub time: u64,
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
            item.time > self.read_before
        }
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
            ..Hub::default()
        };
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
        self.items = read.items;
        self.seen = read.seen;
        self.about = read.about;
        self.waiting = false;
        self.start_week();
        self.save(true, true, false);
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

    /// Writes the parts that changed, on the writer's thread.
    fn save(&mut self, feed: bool, seen: bool, about: bool) {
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
        });
    }

    /// Adds items not already kept, within bounds.
    pub fn add(&mut self, new: Vec<Item>) {
        let known: BTreeSet<String> = self.items.iter().map(|i| i.id.clone()).collect();
        let fresh: Vec<Item> = new.into_iter().filter(|i| !known.contains(&i.id)).collect();
        if fresh.is_empty() {
            return;
        }
        self.items.extend(fresh);
        self.bounded();
        self.save(true, true, false);
    }

    fn bounded(&mut self) {
        store::bound(&mut self.items, &self.seen, now(), &store::LIMITS);
        store::prune_seen(&mut self.seen, &self.items, &store::LIMITS);
    }

    /// Compares the installed mods with the last scan's fingerprints: one item per mod that
    /// changed. The first scan only records.
    pub fn scan(&mut self, mods: &[(String, &rimstack_core::rimworld::about::About)], at: u64) {
        let (fresh, items) = about::scan(&self.about, mods, at);
        let changed = fresh != self.about;
        self.about = fresh;
        if !items.is_empty() {
            self.add(items);
        }
        if changed {
            self.save(false, false, true);
        }
    }

    /// Waits for the writer to finish.
    #[cfg(test)]
    pub fn settle(&mut self) {
        if let Some(writer) = self.writer.take() {
            writer.finish();
        }
    }
}

/// A library was just read: compare it with the last scan once the fingerprints are loaded.
pub fn scanned(app: &mut App) {
    app.hub.rescan = true;
}

/// Lands a finished read, runs a waiting scan, and reports whether anything changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if let Some(rx) = &app.hub.reading
        && let Ok(read) = rx.try_recv()
    {
        app.hub.reading = None;
        app.hub.landed(read);
        changed = true;
    }
    if let Some(why) = app.hub.writer.as_ref().and_then(|w| w.failure()) {
        app.notice = tr!("The news feed wasn't kept on disk: {}", why);
    }
    if app.hub.rescan && !app.hub.waiting {
        app.hub.rescan = false;
        if let Some(game) = &app.game {
            let mods: Vec<(String, &rimstack_core::rimworld::about::About)> = game
                .library
                .installed
                .iter()
                .filter(|m| !m.leftover)
                .filter_map(|m| {
                    let folder = m.path.file_name()?.to_string_lossy().into_owned();
                    Some((folder, m.about.as_ref().ok()?))
                })
                .collect();
            let before = app.hub.items.len();
            app.hub.scan(&mods, now());
            changed |= app.hub.items.len() != before;
        }
    }
    changed
}

/// What `--describe` says.
pub fn describe(app: &App) -> serde_json::Value {
    let hub = &app.hub;
    json!({
        "items": hub.items.len(),
        "shown": hub.shown().count(),
        "unread": hub.unread(),
        "muted": hub.seen.muted,
        "read_before": hub.seen.read_before,
        "newest": hub.shown().take(20).map(|i| json!({
            "id": i.id, "source": i.source, "mod": i.mod_key, "time": i.time,
            "title": i.title, "unread": hub.is_unread(i),
        })).collect::<Vec<_>>(),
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
        Action::HubRead { id, read } => {
            let item = hub
                .items
                .iter()
                .find(|i| &i.id == id)
                .ok_or(tr("That news item is no longer kept"))?;
            // A mark that agrees with the watermark isn't needed, so the sets stay small.
            let newer = item.time > hub.seen.read_before;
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
            let count = hub.unread();
            let newest = hub.shown().map(|i| i.time).max();
            if let Some(newest) = newest {
                let shown: BTreeSet<String> = hub.shown().map(|i| i.id.clone()).collect();
                // Hidden items the watermark is about to pass keep their mark.
                let kept_unread: Vec<String> = hub
                    .items
                    .iter()
                    .filter(|i| !shown.contains(&i.id) && hub.seen.unread_item(i))
                    .filter(|i| i.time <= newest)
                    .map(|i| i.id.clone())
                    .collect();
                hub.seen.read_before = hub.seen.read_before.max(newest);
                hub.seen.read.retain(|id| !shown.contains(id));
                hub.seen.unread.retain(|id| !shown.contains(id));
                hub.seen.unread.extend(kept_unread);
                hub.bounded();
                hub.save(false, true, false);
            }
            Ok(crate::tr_n!(
                count,
                "Marked {} item as read",
                "Marked {} items as read"
            ))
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
                hub.save(false, true, false);
            }
            Ok(if *muted {
                tr("Muted; its news is hidden")
            } else {
                tr("Unmuted; its news is shown again")
            }
            .into())
        }
        Action::HubForget => {
            let count = hub.items.len();
            hub.items.clear();
            hub.save(true, false, false);
            Ok(crate::tr_n!(
                count,
                "Cleared {} kept item",
                "Cleared {} kept items"
            ))
        }
        _ => Err(tr("Not a hub action").into()),
    }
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

/// Made-up items for tests and scenes: three mods, newest first. Times count back from `now`.
pub fn made_up(now: u64) -> Vec<Item> {
    let about = |key: &str, hours: u64, title: &str, body: &str, acts: Vec<Act>| Item {
        id: format!("about:{key}:{hours:016x}"),
        source: Source::About,
        mod_key: Some(key.into()),
        time: now.saturating_sub(hours * 3600),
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
            title: "A made-up bit of news".into(),
            body: String::new(),
            link: Some("https://example.invalid/news".into()),
            state: State::Info,
            acts: vec![Act::Open("https://example.invalid/news".into())],
        },
    ]
}

#[cfg(test)]
mod tests;
