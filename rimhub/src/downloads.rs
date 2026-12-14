//! Downloads: one paste box that takes any mix of Workshop items, collections and Git links,
//! says what it understood before anything starts, then a queue that fetches them one at a time
//! with a state per row, and puts each finished mod among the inactive ones.
//!
//! The fetching itself is behind [`Downloader`]: [`Real`] drives `rimstack-core`'s SteamCMD,
//! Steam subscribe and Git clone; [`Fake`] makes mods up and never touches the network, and is
//! what made-up mode, tests and scenes use. Every job runs on a thread of its own and wakes the
//! window, and `App::poll` lands what it sends, as a save does. Headless (no waker) the fake
//! runs in place, so tests stay synchronous.
//!
//! Unsubscribing from Workshop mods queues here too (`unsubscribing`): one row per mod, all the
//! waiting ones asked of Steam in one go through the same [`Downloader`], then the folders Steam
//! leaves behind tidied away.

mod fake;
mod parse;
mod real;
mod store;
mod unsubscribing;
mod wiring;

use rimstack_core::base::translate::named;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use rimstack_core::mods::list::Mod;
use rune::TextEdit;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};

pub use fake::Fake;
pub use parse::{Pasted, Standing, parse};
#[cfg(test)]
pub use real::read_child;
pub use real::{Real, steamworks_request};
pub use store::{default_file, own_folder};
pub use unsubscribing::{
    Unsubscribed, hold as hold_unsubscribing, is_queued as is_unsubscribing,
    queue as queue_unsubscribe,
};
pub use wiring::{attach, describe, relink, scene};

/// What a line of the paste or the queue is.
/// The Downloads screen's parts: one shows at a time, with the whole height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    /// The paste box and the queue.
    #[default]
    Queue,
    Updates,
    Replacements,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Queue, Section::Updates, Section::Replacements];

    pub fn label(self) -> &'static str {
        match self {
            Section::Queue => named("Queue & add"),
            Section::Updates => named("Updates"),
            Section::Replacements => named("Replacements"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Section::Queue => "queue",
            Section::Updates => "updates",
            Section::Replacements => "replacements",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A Workshop id Steam hasn't been asked about yet: an item or a collection.
    Workshop,
    Item,
    Collection,
    Git,
    /// A Workshop mod to unsubscribe from: Steam is asked, and the folder it leaves is tidied.
    Unsubscribe,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Workshop => named("Workshop"),
            Kind::Item => named("Item"),
            Kind::Collection => named("Collection"),
            Kind::Git => "Git",
            Kind::Unsubscribe => named("Unsubscribe"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum State {
    Queued,
    /// Asking Steam whether it's a collection, and what's in it.
    Resolving,
    /// `progress` in 0..=1 where the source says how far it is.
    Downloading {
        progress: Option<f32>,
    },
    Installing,
    /// Steam is being asked to unsubscribe.
    Unsubscribing,
    /// Steam unsubscribed; its folder is being waited for, then tidied away.
    Tidying,
    Done,
    Failed {
        why: String,
    },
    Cancelled,
}

impl State {
    pub fn finished(&self) -> bool {
        matches!(self, State::Done | State::Failed { .. } | State::Cancelled)
    }

    pub fn running(&self) -> bool {
        matches!(
            self,
            State::Resolving
                | State::Downloading { .. }
                | State::Installing
                | State::Unsubscribing
                | State::Tidying
        )
    }

    pub fn label(&self) -> &'static str {
        match self {
            State::Queued => named("Queued"),
            State::Resolving => named("Resolving"),
            State::Downloading { .. } => named("Downloading"),
            State::Installing => named("Installing"),
            State::Unsubscribing => named("Asking Steam"),
            State::Tidying => named("Tidying"),
            State::Done => named("Done"),
            State::Failed { .. } => named("Failed"),
            State::Cancelled => named("Cancelled"),
        }
    }
}

/// One row of the queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u32,
    pub kind: Kind,
    /// Explicit subscriptions always go through Steam, even when SteamCMD is available.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub steam_subscription: bool,
    /// Brings an installed mod up to date rather than adding one: a Git checkout pulled (its
    /// folder is the source), a SteamCMD copy downloaded again, or Steam asked to download its
    /// own copy (with `steam_subscription`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub update: bool,
    /// The Workshop id, or the Git link.
    pub source: String,
    pub title: String,
    pub state: State,
    /// Bytes, where Steam said.
    #[serde(default)]
    pub size: Option<u64>,
    /// The collection it came from.
    #[serde(default)]
    pub from: Option<u32>,
    /// The finished mod's package ID, to find it again after a restart.
    #[serde(default)]
    pub package_id: String,
    /// A line under the title: "12 mods queued", "Stopping…".
    #[serde(default)]
    pub note: String,
    /// The finished mod in this run's lists.
    #[serde(skip)]
    pub uid: Option<u32>,
}

/// What Steam said of one id.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub title: String,
    pub size: Option<u64>,
    /// `Some` for a collection: the items in it, with their titles where known.
    pub children: Option<Vec<(String, String)>>,
}

/// One download to run.
#[derive(Clone, Debug)]
pub struct Job {
    pub kind: Kind,
    pub steam_subscription: bool,
    /// See `Entry::update`.
    pub update: bool,
    pub source: String,
    pub title: String,
    pub size: Option<u64>,
}

/// A finished download: the mod as the lists show it.
#[derive(Clone, Debug)]
pub struct Landed {
    pub m: Mod,
    pub note: String,
    /// A Git pull: the commit the checkout was on and the one it's on now, in full.
    pub pulled: Option<Pulled>,
}

/// What a Git pull changed, for the journal and its take-back.
#[derive(Clone, Debug, PartialEq)]
pub struct Pulled {
    pub folder: PathBuf,
    pub from: String,
    pub to: String,
}

/// How far a running download is.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Progress(Option<f32>),
    Installing,
}

/// The one place network and disk work for downloads happens.
pub trait Downloader: Send + Sync {
    /// Blocks: asks Steam about Workshop ids. Ids it doesn't know are left out.
    fn look_up(&self, ids: &[String]) -> Result<Vec<Found>, String>;
    /// Blocks: downloads and installs one mod. Checks `cancel` where it can stop cleanly.
    fn fetch(
        &self,
        job: &Job,
        said: &(dyn Fn(Update) + Sync),
        cancel: &AtomicBool,
    ) -> Result<Landed, String>;
    /// Blocks: asks Steam to unsubscribe from Workshop ids, all at once. Says which it confirmed,
    /// and what went wrong with the rest.
    fn unsubscribe(&self, ids: &[String]) -> Unsubscribed;
}

enum Msg {
    LookedUp {
        asked: Vec<String>,
        /// Queue rows waiting on the answer; empty for the paste's own look-up.
        entries: Vec<u32>,
        answer: Result<Vec<Found>, String>,
    },
    Update(u32, Update),
    /// Boxed: a mod is large, and the other messages are small.
    Fetched(u32, Box<Result<Landed, String>>),
    /// Steam's answer for the unsubscribe rows asked.
    Unsubscribed {
        entries: Vec<u32>,
        answer: Unsubscribed,
    },
    /// The folders Steam left, tidied, and the library read again (an installed game only).
    Tidied(Box<unsubscribing::Tidied>),
}

/// The paste box, what it understood, and the queue.
pub struct Downloads {
    /// The part of the screen on show.
    pub section: Section,
    pub entries: Vec<Entry>,
    pub paste: TextEdit,
    pub pasted: Vec<Pasted>,
    /// Words in the paste that are neither a Workshop link or id nor a Git link.
    pub not_understood: Vec<String>,
    /// Workshop ids and folder names already installed.
    pub installed: HashSet<String>,
    /// What Steam said of ids looked up this run.
    known: HashMap<String, Found>,
    /// Ids Steam said nothing of.
    unknown: HashSet<String>,
    /// Ids whose look-up failed (offline, Steam down): not asked again until Start.
    unanswered: HashSet<String>,
    /// Why the paste's last look-up failed.
    pub look_up_error: Option<String>,
    looking_up: bool,
    /// A running queue job: a look-up or one entry's download, and how to stop it.
    busy: Option<(Option<u32>, Arc<AtomicBool>)>,
    /// False until Start: a queue read back after a restart waits to be resumed.
    pub started: bool,
    /// Unsubscribe rows were just confirmed: they run without Start.
    armed: bool,
    /// How long Steam is given to remove an unsubscribed mod's folder before it's tidied.
    pub grace: std::time::Duration,
    /// What moves a folder Steam left to the Recycle Bin; a stand-in in tests.
    pub bin: crate::unsubscribe::Bin,
    next: u32,
    pub revision: u64,
    backend: Arc<dyn Downloader>,
    /// The window writes the queue on a thread; tests write it in place, to read it back.
    pub background_writes: bool,
    store: Option<PathBuf>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Downloads {
    pub fn new(backend: Arc<dyn Downloader>) -> Downloads {
        let (tx, rx) = channel();
        Downloads {
            section: Section::default(),
            entries: Vec::new(),
            paste: TextEdit::new(""),
            pasted: Vec::new(),
            not_understood: Vec::new(),
            installed: HashSet::new(),
            known: HashMap::new(),
            unknown: HashSet::new(),
            unanswered: HashSet::new(),
            look_up_error: None,
            looking_up: false,
            busy: None,
            started: false,
            armed: false,
            grace: unsubscribing::GRACE,
            bin: |path| trash::delete(path),
            next: 1,
            revision: 0,
            backend,
            background_writes: false,
            store: None,
            tx,
            rx,
        }
    }

    /// Keeps the queue in `file` from now on, starting from what it holds.
    pub fn keep_in(&mut self, file: PathBuf) {
        self.entries = store::read(&file);
        self.next = self.entries.iter().map(|e| e.id + 1).max().unwrap_or(1);
        self.store = Some(file);
        self.changed(true);
    }

    pub fn is_looking_up(&self) -> bool {
        self.looking_up
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn entry(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    fn entry_mut(&mut self, id: u32) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    pub fn count(&self, pick: impl Fn(&State) -> bool) -> usize {
        self.entries.iter().filter(|e| pick(&e.state)).count()
    }

    /// Bumps the revision the list rebuilds on; `structural` changes are written to the store.
    fn changed(&mut self, structural: bool) {
        self.revision += 1;
        if structural && let Some(file) = &self.store {
            if self.background_writes {
                store::write_in_background(file.clone(), &self.entries);
            } else if let Ok(json) = serde_json::to_string_pretty(&self.entries) {
                let _ = store::write_now(file, &json);
            }
        }
    }

    fn queued(&self, source: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.source == source && e.kind != Kind::Collection && !e.state.finished())
    }

    /// Waiting or running in the queue (a Workshop id or a Git link).
    pub fn is_queued(&self, source: &str) -> bool {
        self.queued(source)
    }

    /// Queues Workshop items from elsewhere (the Workshop browser), each `(id, title)` not
    /// installed or queued already, waiting for Download. A collection is queued unresolved, so
    /// Steam is asked for its items when the queue runs. Returns how many were queued.
    pub fn queue_workshop(&mut self, items: &[(String, String)], collection: bool) -> usize {
        let kind = if collection {
            Kind::Workshop
        } else {
            Kind::Item
        };
        self.queue_items(
            items
                .iter()
                .map(|(id, title)| (kind, id.as_str(), title.as_str())),
        )
    }

    /// Adds known sources to the queue without starting it. Workshop items use the same
    /// SteamCMD or Steam choice as pasted links.
    pub fn queue_items<'a>(
        &mut self,
        items: impl IntoIterator<Item = (Kind, &'a str, &'a str)>,
    ) -> usize {
        let mut n = 0;
        for (kind, source, title) in items {
            if self.installed.contains(source) || self.queued(source) {
                continue;
            }
            self.push(kind, source.into(), title.into(), None);
            n += 1;
        }
        if n > 0 {
            self.changed(true);
        }
        n
    }

    /// Queues an update of an installed mod (see `Entry::update`), waiting for the queue to run.
    /// False when it's queued already.
    pub fn queue_update(&mut self, kind: Kind, source: &str, title: &str, by_steam: bool) -> bool {
        if self.queued(source) {
            return false;
        }
        let id = self.push(kind, source.to_owned(), title.to_owned(), None);
        if let Some(e) = self.entry_mut(id) {
            e.update = true;
            e.steam_subscription = by_steam;
            e.note = crate::language::tr("Update of the installed copy").into();
        }
        self.changed(true);
        true
    }

    /// A made-up update that failed, for scenes: queued as an update, then refused with `why`.
    pub fn made_up_failed(
        &mut self,
        kind: Kind,
        source: &str,
        title: &str,
        by_steam: bool,
        why: &str,
    ) {
        if self.queue_update(kind, source, title, by_steam)
            && let Some(e) = self.entries.last_mut()
        {
            e.state = State::Failed { why: why.into() };
            e.note.clear();
        }
    }

    /// Reads the paste again and marks each line new, installed, repeated or already queued.
    pub fn set_paste(&mut self, text: &str) {
        let (mut pasted, not_understood) = parse(text);
        for p in &mut pasted {
            if p.standing != Standing::Repeated {
                p.standing = if self.queued(&p.source) {
                    Standing::Queued
                } else if self.installed.contains(&p.folder()) {
                    Standing::Installed
                } else {
                    Standing::New
                };
            }
        }
        self.pasted = pasted;
        self.not_understood = not_understood;
        self.apply_known();
    }

    /// Fills in what Steam already said of the paste's Workshop lines.
    fn apply_known(&mut self) {
        for p in &mut self.pasted {
            if p.kind == Kind::Git {
                continue;
            }
            if let Some(found) = self.known.get(&p.source) {
                p.title = Some(found.title.clone());
                p.kind = match found.children {
                    Some(_) => Kind::Collection,
                    None => Kind::Item,
                };
                p.children = found.children.as_ref().map(Vec::len);
            } else if self.unknown.contains(&p.source) && p.standing == Standing::New {
                p.standing = Standing::Unknown;
            }
        }
        self.revision += 1;
    }

    /// Ids in the paste Steam hasn't been asked about.
    fn unasked(&self) -> Vec<String> {
        self.pasted
            .iter()
            .filter(|p| p.kind == Kind::Workshop && p.standing == Standing::New)
            .map(|p| p.source.clone())
            .filter(|id| {
                !self.known.contains_key(id)
                    && !self.unknown.contains(id)
                    && !self.unanswered.contains(id)
            })
            .collect()
    }

    fn learn(&mut self, asked: &[String], answer: &[Found]) {
        for found in answer {
            if let Some(children) = &found.children {
                for (id, title) in children {
                    self.known.entry(id.clone()).or_insert_with(|| Found {
                        id: id.clone(),
                        title: title.clone(),
                        size: None,
                        children: None,
                    });
                }
            }
            self.known.insert(found.id.clone(), found.clone());
        }
        for id in asked {
            if !self.known.contains_key(id) {
                self.unknown.insert(id.clone());
            }
        }
    }

    fn push(&mut self, kind: Kind, source: String, title: String, from: Option<u32>) -> u32 {
        let id = self.next;
        self.next += 1;
        let size = self.known.get(&source).and_then(|f| f.size);
        self.entries.push(Entry {
            id,
            kind,
            steam_subscription: false,
            update: false,
            source,
            title,
            state: State::Queued,
            size,
            from,
            package_id: String::new(),
            note: String::new(),
            uid: None,
        });
        id
    }

    /// Queues a collection's items, less those installed or queued; says how many.
    fn queue_children(&mut self, collection: u32, children: &[(String, String)]) -> usize {
        let mut added = 0;
        for (id, title) in children {
            if self.installed.contains(id) || self.queued(id) {
                continue;
            }
            self.push(Kind::Item, id.clone(), title.clone(), Some(collection));
            added += 1;
        }
        added
    }

    /// Moves the paste's new lines into the queue. Returns how many rows it added.
    fn take_paste(&mut self) -> usize {
        let fresh: Vec<Pasted> = self
            .pasted
            .iter()
            .filter(|p| p.standing == Standing::New)
            .cloned()
            .collect();
        let before = self.entries.len();
        for p in fresh {
            let title = p.title.clone().unwrap_or_else(|| p.shown_source());
            let children = self.known.get(&p.source).and_then(|f| f.children.clone());
            match (p.kind, children) {
                (Kind::Collection, Some(children)) => {
                    let id = self.push(Kind::Collection, p.source.clone(), title, None);
                    let n = self.queue_children(id, &children);
                    self.settle_collection(id, children.len(), n);
                }
                (kind, _) => {
                    self.push(kind, p.source.clone(), title, None);
                }
            }
        }
        self.paste = TextEdit::new("");
        self.pasted.clear();
        self.not_understood.clear();
        self.entries.len() - before
    }

    fn settle_collection(&mut self, id: u32, all: usize, queued: usize) {
        if let Some(e) = self.entry_mut(id) {
            e.state = State::Done;
            e.kind = Kind::Collection;
            e.note = match all - queued {
                0 => crate::tr_n!(queued, "{} mod queued", "{} mods queued"),
                skipped => {
                    crate::tr!(
                        "{} of {} queued; {} installed or already queued",
                        queued,
                        all,
                        skipped
                    )
                }
            };
        }
    }
}

pub fn can_subscribe(s: &App, id: &str) -> bool {
    rimstack_core::rimworld::workshop::is_id(id)
        && !s.downloads.is_queued(id)
        && !s.game.as_ref().is_some_and(|game| {
            game.library.ids().any(|(_, m)| {
                m.source == rimstack_core::rimworld::paths::Source::Workshop && m.folder == id
            })
        })
}

/// What `uid` needs and doesn't have: those the Workshop names database can point to, as
/// `(id, title)`, and the package IDs of the rest.
pub fn missing_requirements(s: &App, uid: u32) -> (Vec<(String, String)>, Vec<String>) {
    let graph = s.deps();
    let (mut known, mut unknown) = (Vec::new(), Vec::new());
    for req in &graph.of(uid).requires {
        if req.status != crate::deps::ReqStatus::NotInstalled {
            continue;
        }
        match s.mods.workshop_name(&req.package_id) {
            Some(item) => known.push((item.workshop_id.clone(), item.name.clone())),
            None => unknown.push(req.package_id.clone()),
        }
    }
    (known, unknown)
}

/// `Action::AddRequirements`: queues them, to be fetched when the player presses Download.
fn add_requirements(s: &mut App, name: &str) -> Result<String, String> {
    use crate::language::tr;
    let uid = s
        .find(name)
        .ok_or_else(|| crate::tr!("no mod is named {}", format!("{name:?}")))?;
    let (known, unknown) = missing_requirements(s, uid);
    if known.is_empty() {
        return Err(match unknown.first() {
            Some(id) => crate::tr!(
                "RimHub doesn't know where to get {}: download the Workshop names, or search for it",
                id
            ),
            None => tr("Nothing it needs is missing").into(),
        });
    }
    let n = s.downloads.queue_workshop(&known, false);
    if n == 0 {
        return Err(tr("Already queued").into());
    }
    s.show(crate::layout::Screen::Downloads);
    s.downloads.section = Section::Queue;
    Ok(crate::tr_n!(
        n,
        "Added {} missing mod to Downloads",
        "Added {} missing mods to Downloads"
    ))
}

/// Handles the downloads actions. `App::run` hands them over.
pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::AddRequirements { name } => add_requirements(s, name),
        Action::DownloadsSection { section } => {
            s.downloads.section = *section;
            Ok(crate::language::tr(section.label()).into())
        }
        Action::ReplacementAdd { name } => {
            use crate::language::tr;
            let uid = s
                .find(name)
                .ok_or_else(|| crate::tr!("no mod is named {}", format!("{name:?}")))?;
            let new = crate::community::replacement(s, uid)
                .ok_or_else(|| crate::tr!("No replacement is suggested for {}", name))?;
            let item = (new.workshop_id.clone(), new.name.clone());
            if s.downloads
                .queue_workshop(std::slice::from_ref(&item), false)
                == 0
            {
                return Err(tr("It's installed or queued already").into());
            }
            Ok(crate::tr!("Queued {} on Downloads", item.1))
        }
        Action::ReplacementShow { name } => {
            let uid = s
                .find(name)
                .ok_or_else(|| crate::tr!("no mod is named {}", format!("{name:?}")))?;
            s.show(crate::layout::Screen::Mods);
            crate::palette::go_to(s, uid)
        }
        Action::DownloadsSubscribe { id } => {
            use crate::language::tr;
            if !rimstack_core::rimworld::workshop::is_id(id) {
                return Err(tr("Enter a Workshop item ID").into());
            }
            if s.game.as_ref().is_some_and(|game| {
                game.library.ids().any(|(_, m)| {
                    m.source == rimstack_core::rimworld::paths::Source::Workshop && m.folder == *id
                })
            }) {
                return Err(tr("Already subscribed").into());
            }
            if s.downloads.is_queued(id) {
                return Err(tr("Already queued").into());
            }
            let title = s
                .downloads
                .known
                .get(id)
                .map_or_else(|| id.clone(), |known| known.title.clone());
            s.downloads.push(Kind::Item, id.clone(), title, None);
            s.downloads.entries.last_mut().unwrap().steam_subscription = true;
            s.downloads.changed(true);
            s.show(crate::layout::Screen::Downloads);
            s.downloads.section = Section::Queue;
            Ok(tr("Queued Steam subscription").into())
        }
        Action::DownloadsPaste { text } => {
            let d = &mut s.downloads;
            // Typing in the box already changed it; replacing it would lose the caret.
            if d.paste.text != *text {
                d.paste = TextEdit::new(text.as_str());
            }
            d.set_paste(text);
            look_up_paste(s);
            let d = &s.downloads;
            let new = d.pasted.iter().filter(|p| p.standing == Standing::New);
            Ok(
                match (new.count(), d.pasted.len(), d.not_understood.len()) {
                    (_, 0, 0) => {
                        crate::language::tr("Paste Workshop links, ids, collections or Git links")
                            .into()
                    }
                    (_, 0, _) => {
                        crate::language::tr("Nothing in the paste is a Workshop or Git link").into()
                    }
                    (n, all, _) => crate::tr_count!(
                        all,
                        "{} of {} pasted link to download",
                        "{} of {} pasted links to download",
                        n,
                        all
                    ),
                },
            )
        }
        Action::DownloadsStart => {
            if s.game.is_some() && s.waker.is_none() {
                return Err(crate::language::tr(
                    "Downloads run only in the window: headless runs never use the network",
                )
                .into());
            }
            let added = s.downloads.take_paste();
            let waiting = s.downloads.count(|st| *st == State::Queued);
            if waiting == 0 && added == 0 {
                return Err(crate::language::tr("Nothing to download: paste a link first").into());
            }
            s.downloads.started = true;
            s.downloads.changed(true);
            pump(s);
            let d = &s.downloads;
            let failed = d.count(|st| matches!(st, State::Failed { .. }));
            Ok(match (d.is_busy(), added) {
                (true, 0) => crate::tr!("Downloading {} queued", waiting),
                (true, n) => crate::tr!("Queued {}; downloading", n),
                (false, _) => crate::tr!(
                    "Downloads finished: {} done, {} failed",
                    // A collection's own row isn't a download: its items are.
                    d.entries
                        .iter()
                        .filter(|e| e.state == State::Done && e.kind != Kind::Collection)
                        .count(),
                    failed
                ),
            })
        }
        Action::DownloadsRetry { id } => {
            let e = s
                .downloads
                .entry_mut(*id)
                .ok_or_else(|| crate::language::tr("That download isn't in the queue"))?;
            if !matches!(e.state, State::Failed { .. } | State::Cancelled) {
                return Err(crate::tr!("{} hasn't failed", e.title));
            }
            e.state = State::Queued;
            e.note.clear();
            let title = e.title.clone();
            s.downloads.started = true;
            s.downloads.changed(true);
            pump(s);
            Ok(crate::tr!("Trying {} again", title))
        }
        Action::DownloadsCancel { id } => cancel(s, *id),
        Action::DownloadsClearFinished => {
            let d = &mut s.downloads;
            let before = d.entries.len();
            d.entries
                .retain(|e| !matches!(e.state, State::Done | State::Cancelled));
            let n = before - d.entries.len();
            if n == 0 {
                return Err(crate::language::tr("Nothing finished to clear").into());
            }
            d.changed(true);
            Ok(crate::tr_n!(
                n,
                "Cleared {} finished download",
                "Cleared {} finished downloads"
            ))
        }
        _ => Err(crate::language::tr("Not a downloads action").into()),
    }
}

/// Runs what's queued, as Download does, without taking the paste: updates queued from the
/// update check use it.
pub fn start_queue(s: &mut App) -> Result<(), String> {
    if s.game.is_some() && s.waker.is_none() {
        return Err(crate::language::tr(
            "Downloads run only in the window: headless runs never use the network",
        )
        .into());
    }
    s.downloads.started = true;
    s.downloads.changed(true);
    pump(s);
    Ok(())
}

fn cancel(s: &mut App, id: u32) -> Result<String, String> {
    let d = &mut s.downloads;
    let running = matches!(&d.busy, Some((Some(at), _)) if *at == id);
    let e = d
        .entry_mut(id)
        .ok_or_else(|| crate::language::tr("That download isn't in the queue"))?;
    let title = e.title.clone();
    if e.state.finished() {
        d.entries.retain(|e| e.id != id);
        d.changed(true);
        return Ok(crate::tr!("Removed {} from the list", title));
    }
    if e.kind == Kind::Unsubscribe && e.state.running() {
        return Err(
            crate::language::tr("Steam is already being asked; it finishes on its own").into(),
        );
    }
    if running {
        if e.kind == Kind::Git {
            return Err(crate::language::tr(
                "Git can't stop a clone halfway; it finishes on its own",
            )
            .into());
        }
        e.note = crate::language::tr("Stopping…").into();
        if let Some((_, stop)) = &d.busy {
            stop.store(true, Ordering::Relaxed);
        }
        d.changed(false);
        return Ok(crate::tr!("Stopping {}", title));
    }
    e.state = State::Cancelled;
    let shown_again = (e.kind == Kind::Unsubscribe).then_some(e.uid).flatten();
    d.changed(true);
    if let Some(uid) = shown_again {
        s.mods.unhide(&[uid]);
    }
    Ok(crate::tr!("Cancelled {}", title))
}

/// Asks Steam about the paste's Workshop ids, so it can say what each one is before Start.
fn look_up_paste(s: &mut App) {
    let d = &mut s.downloads;
    if d.looking_up {
        return;
    }
    let ids = d.unasked();
    if ids.is_empty() {
        return;
    }
    d.looking_up = true;
    spawn_look_up(s, ids, Vec::new());
}

fn spawn_look_up(s: &mut App, asked: Vec<String>, entries: Vec<u32>) {
    let backend = s.downloads.backend.clone();
    let tx = s.downloads.tx.clone();
    run_job(s, move || {
        let answer = backend.look_up(&asked);
        let _ = tx.send(Msg::LookedUp {
            asked,
            entries,
            answer,
        });
    });
}

/// On a thread that wakes the window, or in place headless, landed at once.
fn run_job(s: &mut App, job: impl FnOnce() + Send + 'static) {
    match s.waker.clone() {
        Some(waker) => {
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                job();
                waker();
            });
        }
        None => {
            job();
            drain(s);
        }
    }
}

/// Starts the queue's next job when nothing runs. Headless, runs the whole queue in place.
fn pump(s: &mut App) {
    while start_next(s) && s.waker.is_none() {}
}

/// True when a job started.
fn start_next(s: &mut App) -> bool {
    let d = &mut s.downloads;
    if d.busy.is_some() {
        return false;
    }
    if (d.started || d.armed) && unsubscribing::start(s) {
        return true;
    }
    let d = &mut s.downloads;
    d.armed = false;
    if !d.started {
        return false;
    }
    // Every unresolved Workshop id goes to Steam in one question.
    let unresolved: Vec<u32> = d
        .entries
        .iter()
        .filter(|e| e.kind == Kind::Workshop && e.state == State::Queued)
        .map(|e| e.id)
        .collect();
    if !unresolved.is_empty() {
        let mut asked = Vec::new();
        for &id in &unresolved {
            if let Some(e) = d.entry_mut(id) {
                e.state = State::Resolving;
                asked.push(e.source.clone());
            }
        }
        d.busy = Some((None, Arc::new(AtomicBool::new(false))));
        d.changed(false);
        spawn_look_up(s, asked, unresolved);
        return true;
    }
    let Some(e) = d
        .entries
        .iter_mut()
        .find(|e| e.state == State::Queued && e.kind != Kind::Unsubscribe)
    else {
        d.started = false;
        return false;
    };
    e.state = State::Downloading { progress: None };
    let id = e.id;
    let job = Job {
        kind: e.kind,
        steam_subscription: e.steam_subscription,
        update: e.update,
        source: e.source.clone(),
        title: e.title.clone(),
        size: e.size,
    };
    let stop = Arc::new(AtomicBool::new(false));
    d.busy = Some((Some(id), stop.clone()));
    d.changed(false);
    let backend = d.backend.clone();
    let tx = d.tx.clone();
    run_job(s, move || {
        let said = |u: Update| {
            let _ = tx.send(Msg::Update(id, u));
        };
        let got = backend.fetch(&job, &said, &stop);
        let _ = tx.send(Msg::Fetched(id, Box::new(got)));
    });
    true
}

/// Lands what the jobs sent. True when anything changed on screen.
fn drain(s: &mut App) -> bool {
    let mut any = false;
    while let Ok(msg) = s.downloads.rx.try_recv() {
        land(s, msg);
        any = true;
    }
    any
}

/// Called from `App::poll`: lands finished work and starts the next job.
pub fn poll(s: &mut App) -> bool {
    if !drain(s) {
        return false;
    }
    look_up_paste(s);
    pump(s);
    true
}

fn land(s: &mut App, msg: Msg) {
    match msg {
        Msg::Unsubscribed { entries, answer } => unsubscribing::answered(s, &entries, answer),
        Msg::Tidied(tidied) => unsubscribing::tidied(s, *tidied),
        Msg::LookedUp {
            asked,
            entries,
            answer,
        } => {
            let d = &mut s.downloads;
            if entries.is_empty() {
                d.looking_up = false;
                match &answer {
                    Ok(found) => {
                        d.learn(&asked, found);
                        d.look_up_error = None;
                    }
                    // Not asked again this run: offline, every edit would ask once more. Start
                    // still asks, and says why on the row when it fails.
                    Err(why) => {
                        d.unanswered.extend(asked);
                        d.look_up_error = Some(why.clone());
                    }
                }
                d.apply_known();
                return;
            }
            d.busy = None;
            match answer {
                Ok(found) => {
                    d.learn(&asked, &found);
                    for id in entries {
                        if d.entry(id).is_some_and(|e| e.state == State::Resolving) {
                            resolved(d, id);
                        }
                    }
                }
                Err(why) => {
                    for id in entries {
                        if let Some(e) = d.entry_mut(id).filter(|e| e.state == State::Resolving) {
                            e.state = State::Failed { why: why.clone() };
                        }
                    }
                }
            }
            d.changed(true);
        }
        Msg::Update(id, update) => {
            let d = &mut s.downloads;
            if let Some(e) = d.entry_mut(id).filter(|e| e.state.running()) {
                e.state = match update {
                    Update::Progress(progress) => State::Downloading { progress },
                    Update::Installing => State::Installing,
                };
                d.changed(false);
            }
        }
        Msg::Fetched(id, got) => {
            let stopped =
                matches!(&s.downloads.busy, Some((_, stop)) if stop.load(Ordering::Relaxed));
            s.downloads.busy = None;
            if s.downloads.entry(id).is_some_and(|e| e.update) {
                updated(s, id, *got, stopped);
                return;
            }
            let landed = match *got {
                Ok(landed) => {
                    let uid = s.mods.add_installed(landed.m.clone());
                    s.downloads.installed.insert(folder_of(&s.downloads, id));
                    Ok((uid, landed))
                }
                Err(why) => Err(why),
            };
            let source = s
                .downloads
                .entry(id)
                .map(|e| e.source.clone())
                .unwrap_or_default();
            let finished = {
                let d = &mut s.downloads;
                let Some(e) = d.entry_mut(id) else { return };
                let finished = match landed {
                    Ok((uid, landed)) => {
                        e.state = State::Done;
                        e.uid = Some(uid);
                        e.package_id = landed.m.id.clone();
                        e.note = landed.note;
                        Some((uid, e.title.clone()))
                    }
                    Err(_) if stopped => {
                        e.state = State::Cancelled;
                        e.note.clear();
                        None
                    }
                    Err(why) => {
                        e.state = State::Failed { why };
                        e.note.clear();
                        None
                    }
                };
                d.changed(true);
                finished
            };
            if let Some((uid, title)) = finished {
                let added = crate::lists::landed(s, uid, &source);
                s.notice = match added {
                    true => crate::tr!("Downloaded {}: added to the load order", title),
                    false => {
                        crate::tr!("Downloaded {}: it's among the inactive mods", title)
                    }
                };
            }
        }
    }
}

/// An update finished: the mod is already in the lists, so nothing is added; the update check
/// is told, so its row goes.
fn updated(s: &mut App, id: u32, got: Result<Landed, String>, stopped: bool) {
    let Some((kind, source, title)) = s
        .downloads
        .entry(id)
        .map(|e| (e.kind, e.source.clone(), e.title.clone()))
    else {
        return;
    };
    let uid = got.as_ref().ok().and_then(|landed| s.find(&landed.m.id));
    let succeeded = got.is_ok();
    let (by_steam, pulled) = (
        s.downloads.entry(id).is_some_and(|e| e.steam_subscription),
        got.as_ref().ok().and_then(|landed| landed.pulled.clone()),
    );
    if let Some(e) = s.downloads.entry_mut(id) {
        match got {
            Ok(landed) => {
                e.state = State::Done;
                e.package_id = landed.m.id;
                e.note = landed.note;
                e.uid = uid;
            }
            Err(_) if stopped => {
                e.state = State::Cancelled;
                e.note.clear();
            }
            Err(why) => {
                e.state = State::Failed { why };
                e.note.clear();
            }
        }
    }
    s.downloads.changed(true);
    if succeeded {
        s.notice = crate::tr!("Updated {}", title);
        crate::mod_updates::remote::updated(s, kind, &source, &title, by_steam, pulled);
    } else if kind == Kind::Git
        && let Some(State::Failed { why }) = s.downloads.entry(id).map(|e| e.state.clone())
    {
        crate::mod_updates::remote::pull_refused(s, &source, &why);
    }
}

/// An update that ran and failed with `why`, landed as the worker's would be.
#[cfg(test)]
pub(crate) fn fail_update(s: &mut App, kind: Kind, source: &str, why: &str) {
    assert!(s.downloads.queue_update(kind, source, "Made-up", false));
    let entry = s.downloads.entries.last_mut().unwrap();
    entry.state = State::Resolving;
    let id = entry.id;
    land(s, Msg::Fetched(id, Box::new(Err(why.into()))));
}

fn folder_of(d: &Downloads, id: u32) -> String {
    d.entry(id).map_or_else(String::new, |e| match e.kind {
        Kind::Git => parse::git_folder(&e.source),
        _ => e.source.clone(),
    })
}

/// A Workshop row Steam answered for: an item to download, a collection to open, or unknown.
fn resolved(d: &mut Downloads, id: u32) {
    let Some(source) = d.entry(id).map(|e| e.source.clone()) else {
        return;
    };
    let Some(found) = d.known.get(&source).cloned() else {
        if let Some(e) = d.entry_mut(id) {
            e.state = State::Failed {
                why: crate::language::tr(
                    "Steam doesn't know this item: removed, private, or not a RimWorld mod",
                )
                .into(),
            };
        }
        return;
    };
    match &found.children {
        Some(children) => {
            let n = d.queue_children(id, children);
            if let Some(e) = d.entry_mut(id) {
                e.title = found.title.clone();
            }
            d.settle_collection(id, children.len(), n);
        }
        None => {
            if let Some(e) = d.entry_mut(id) {
                e.kind = Kind::Item;
                e.title = found.title.clone();
                e.size = found.size;
                e.state = State::Queued;
            }
        }
    }
}

#[cfg(test)]
mod tests;
