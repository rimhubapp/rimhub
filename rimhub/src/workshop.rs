//! The Workshop browser: search the Steam Workshop, look at an item, and hand it (with what it
//! requires, if asked) to the Downloads queue. RimStack's Browse screen
//! (`crates/app/src/workspace/browse*`, `ui/workshop/`) is the behaviour it follows.
//!
//! Results come from one of `rimstack-core`'s browse sources:
//!
//! - **The Workshop database** (`Cache`): RimSort's Steam Workshop Database, downloaded only when
//!   the player asks, kept as RimStack keeps it (`workshopIndex`, `workshopNames.tsv`) in RimHub's
//!   folder. RimStack's copy is read, never written, until RimHub has its own.
//! - **Steam itself** (`Steam`), with the player's Steam Web API key: live sorts (trending, most
//!   subscribed), collections, votes and screenshots. The key is kept in the system's credential
//!   store ([`key`]); a refused or unreachable key falls back to the database and says so.
//! - **Made-up items** (`Fixture`, or `Steam::fixture` with a made-up key) for made-up mods, so
//!   the screen can be seen, snapped and tested without a network.
//!
//! The network is used when the player asks (a search and the pictures of its results, an item
//! opened, the database downloaded, a key checked) and, in a window, for two quiet jobs: the
//! downloaded database refreshed when its sweep is due, and watched items checked for updates.
//! Every one of those runs on a thread that wakes the window, landed by `App::poll`; headless
//! runs do them in place (made-up only: an installed game headless gets no source at all, and the
//! quiet jobs need a window, so a test or `--snap` never reaches Steam).

mod description;
mod facets;
pub(crate) mod key;
mod shown;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use rimstack_core::base::translate::named;
use rimstack_core::kept::download_list::{DownloadList, Row as ListRow, Why};
use rimstack_core::rimworld::workshopindex::{self, Index};
use rimstack_core::rimworld::workshopsearch::Query;
use rimstack_core::rimworld::{id as ids, workshopdb, workshopsweep};
use rimstack_core::sources::browse::{
    Browse, Cache, Fixture, KeyCheck, Request, Sort, Steam, Transport, Web, add_with_requirements,
    check_key,
};
use rimstack_core::sources::previews;
use rimstack_core::sources::sweep;
use rune::{Pixels, TextEdit};
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::Side;

pub use facets::{Facet, Picked, Sidebar, SortOffer};
pub use key::{Memory, System, Vault};
pub use shown::{Row, Shown};

/// Results asked for at a time; Show more asks for the next.
pub const PAGE: usize = 24;
/// Screenshots fetched for an opened item.
const SCREENSHOTS: usize = 8;
/// Card pictures kept in memory before the oldest search's are let go.
const MOST_PICTURES: usize = 600;

/// A related list shown in place of the search's results.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Related {
    Requires,
    NeededBy,
    SameAuthor,
    Collection,
}

impl Related {
    pub fn said(self, name: &str) -> String {
        match self {
            Related::Requires => crate::tr!("Requirements of {}", name),
            Related::NeededBy => crate::tr!("Mods that need {}", name),
            Related::SameAuthor => crate::tr!("More by the author of {}", name),
            Related::Collection => crate::tr!("In the collection {}", name),
        }
    }
}

/// The switches at the side and in the results' bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    /// Hides mods that need an expansion the player doesn't own.
    HideUnowned,
    /// Shows items Steam has banned or removed.
    ShowIncompatible,
    /// Searches collections rather than items (Steam with the key only).
    Collections,
    /// Lets Steam answer with adult content (with the key only); off as in RimStack.
    Mature,
    /// Hides installed items from the rows already loaded.
    HideInstalled,
    /// Results as a dense list rather than cards (this session only).
    Dense,
}

/// A key typed in: never printed, not even by `{:?}` of the action that carries it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

/// Where the results come from now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    MadeUp,
    Database,
    Steam,
    /// Nothing to search yet: the database isn't downloaded and no key is kept.
    Nothing,
    /// Headless on an installed game: never the network.
    Off,
}

/// What this run may do.
#[derive(Clone, Debug)]
pub enum Mode {
    MadeUp,
    /// A window on an installed game: RimHub's folder and RimStack's (read only).
    Window {
        own: Option<PathBuf>,
        rimstack: Option<PathBuf>,
    },
    Off(String),
}

/// A result's picture: a file decoded by `Images`, or made up in memory.
#[derive(Clone)]
pub enum Picture {
    File(PathBuf),
    Painted(Pixels),
}

/// The Workshop database as read.
#[derive(Clone)]
pub struct Database {
    pub index: Arc<Index>,
    pub items: usize,
    /// Seconds since 1970.
    pub at: u64,
    pub from_rimstack: bool,
    /// The expansions installed, as Steam app ids: "only expansions I own" needs it.
    pub owned: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    #[default]
    Unread,
    Busy,
    Missing,
    Ready,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bookmark {
    pub text: String,
    picked: Picked,
    sort: String,
    collections: bool,
    hide_installed: bool,
}

/// What the search asks.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub text: String,
    pub picked: Picked,
    pub sort: Sort,
    pub collections: bool,
}

impl Default for Asked {
    fn default() -> Self {
        Asked {
            text: String::new(),
            picked: Picked::default(),
            sort: Sort::MostRecent,
            collections: false,
        }
    }
}

/// A search's (or a related list's) answer.
struct Found {
    rows: Vec<Row>,
    total: usize,
    sidebar: Option<Sidebar>,
    notice: Option<String>,
}

type ImportedKey = Option<(Arc<dyn Browse>, bool)>;

enum Msg {
    Discover(u64, Result<Vec<Row>, String>),
    Found {
        generation: u64,
        append: bool,
        reached: usize,
        answer: Result<Found, String>,
    },
    Picture {
        id: String,
        picture: Option<Picture>,
        stars: Vec<bool>,
    },
    Details {
        generation: u64,
        answer: Box<Result<Option<Shown>, String>>,
    },
    Hero {
        id: String,
        hero: Option<Picture>,
        /// Each with the address it came from, so the picture viewer can find it again.
        shots: Vec<(String, Picture)>,
    },
    Database(Option<Database>),
    Swept(Result<bool, String>),
    Watched {
        before: std::collections::BTreeMap<String, u64>,
        answer: Result<Vec<rimstack_core::rimworld::workshop::Details>, String>,
    },
    Downloaded(Result<(), String>),
    Keyed(Result<Option<Arc<dyn Browse>>, String>),
    KeyKept(Result<Arc<dyn Browse>, String>),
    KeyForgotten(Result<(), String>),
    /// RimStack's key, read: the source built with it, and whether RimHub kept its own copy.
    KeyFromRimStack(Result<ImportedKey, String>),
}

/// The key as the screen shows it: never the key itself.
#[derive(Clone, Debug, Default, Serialize)]
pub struct KeyState {
    /// Steam is being searched with a key.
    pub in_use: bool,
    pub checking: bool,
    pub refused: bool,
    /// Why the key isn't in use, or what happened to it last.
    pub note: Option<String>,
    /// Where the key in use came from.
    pub origin: Option<KeyOrigin>,
}

/// Where the key in use came from: what Settings says of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyOrigin {
    /// Typed in and checked with Steam this run.
    Typed,
    /// Read from RimHub's entry in the credential store, kept on an earlier run.
    Stored,
    /// RimStack's key, found in the credential store and kept as RimHub's own.
    RimStack,
}

/// The key as Settings and the Workshop's side show it. Never the key itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyStatus {
    /// No key: the downloaded database is searched.
    None,
    Checking,
    /// Typed in and checked this run.
    Configured,
    /// Read from the credential store.
    Stored,
    /// RimStack's key, read from the credential store and kept as RimHub's.
    Imported,
    /// Kept in the credential store and not read yet: the Workshop reads it when it opens.
    Waiting,
    /// Steam refused the key in use: the database is searched instead.
    Refused,
}

impl KeyStatus {
    /// A key is kept or in use: Replace and Forget apply.
    pub fn has_key(self) -> bool {
        !matches!(self, KeyStatus::None | KeyStatus::Checking)
    }

    /// The sentence shown for it (English; the view translates it).
    pub fn said(self) -> &'static str {
        match self {
            KeyStatus::None => named("No key: searching the downloaded Workshop database"),
            KeyStatus::Checking => named("Checking the key with Steam…"),
            KeyStatus::Configured => named("Configured: searching Steam with your key"),
            KeyStatus::Stored => named("From the credential store: searching Steam with your key"),
            KeyStatus::Imported => {
                named("From the credential store (RimStack's key): searching Steam with it")
            }
            KeyStatus::Waiting => {
                named("Kept in the credential store: read when the Workshop screen opens")
            }
            KeyStatus::Refused => named("Steam refused the key: searching the database instead"),
        }
    }
}

/// Where the key stands, for Settings and the Workshop's side.
pub fn key_status(s: &App) -> KeyStatus {
    let w = &s.workshop;
    if w.key.checking {
        return KeyStatus::Checking;
    }
    if w.keyed.is_some() {
        if w.watch.refused() || w.key.refused {
            return KeyStatus::Refused;
        }
        return match w.key.origin {
            Some(KeyOrigin::Stored) => KeyStatus::Stored,
            Some(KeyOrigin::RimStack) => KeyStatus::Imported,
            Some(KeyOrigin::Typed) | None => KeyStatus::Configured,
        };
    }
    match s.settings.prefs.steam_key_kept {
        true => KeyStatus::Waiting,
        false => KeyStatus::None,
    }
}

pub struct Workshop {
    pub mode: Mode,
    pub query: TextEdit,
    pub asked: Asked,
    /// The sort the player chose, by id; the one in use is `asked.sort`.
    pub wanted_sort: String,
    pub discoveries: Vec<Row>,
    pub weekly: bool,
    pub discovering: bool,
    pub discovery_failed: bool,
    discovery_generation: u64,
    discovered_at: Option<u64>,
    pub rows: Vec<Row>,
    pub total: usize,
    pub more: bool,
    reached: usize,
    pub sidebar: Sidebar,
    /// A search has landed (or is running) since the screen opened.
    pub searched: bool,
    pub searching: bool,
    pub page_problem: Option<String>,
    pub scroll_reset: bool,
    pub notice: Option<String>,
    pub problem: Option<String>,
    /// `(which, id, the item's name)`: a related list in place of the search's results.
    pub related: Option<(Related, String, String)>,
    search_rows: usize,
    pub selected: Option<String>,
    pub shown: Option<Shown>,
    pub description_expanded: bool,
    pub opening: bool,
    pub hero: Option<Picture>,
    pub shots: Vec<Picture>,
    /// The address each of `shots` came from, in the same order.
    pub shot_urls: Vec<String>,
    pub pictures: HashMap<String, Picture>,
    pub stars: HashMap<String, Vec<bool>>,
    asked_pictures: HashSet<String>,
    picture_order: VecDeque<String>,
    /// Cards whose picture was asked for and has none (no preview, or it couldn't be fetched):
    /// drawn as "No preview" rather than as still loading.
    missing_pictures: HashSet<String>,
    /// Narrow windows: the filters shown in place of the results.
    pub filters_open: bool,
    /// Results as a dense list rather than cards: a view choice for this session.
    pub dense: bool,
    pub database: Option<Database>,
    sweep_started: bool,
    watch_check_at: Option<Instant>,
    pub watch_notice: Option<String>,
    pub reading: Reading,
    pub downloading: bool,
    pub database_problem: Option<String>,
    pub key: KeyState,
    pub key_input: TextEdit,
    vault: Arc<dyn Vault>,
    watch: Arc<key::Watch>,
    keyed: Option<Arc<dyn Browse>>,
    made_up: Option<Arc<dyn Browse>>,
    /// Made-up items counted as installed, as a real library would have some.
    pub made_up_installed: HashSet<String>,
    pub page: usize,
    generation: u64,
    details_generation: u64,
    preview: std::cell::RefCell<Option<Preview>>,
    pub revision: u64,
    /// RimStack kept a Steam key and RimHub hasn't asked for it yet: the first time the screen
    /// opens with no key of RimHub's own, RimStack's is read and kept as RimHub's.
    pub rimstacks_key: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for Workshop {
    fn default() -> Self {
        Workshop::new(Mode::MadeUp)
    }
}

impl Workshop {
    pub fn new(mode: Mode) -> Workshop {
        let (tx, rx) = channel();
        let made_up = matches!(mode, Mode::MadeUp);
        let (vault, transport): (Arc<dyn Vault>, Arc<dyn Transport>) = match made_up {
            true => (Arc::new(Memory::default()), Arc::new(Refusing)),
            false => (Arc::new(System), Arc::new(Web::default())),
        };
        Workshop {
            mode,
            query: TextEdit::new(""),
            asked: Asked::default(),
            wanted_sort: String::new(),
            discoveries: Vec::new(),
            weekly: false,
            discovering: false,
            discovery_failed: false,
            discovery_generation: 0,
            discovered_at: None,
            rows: Vec::new(),
            total: 0,
            more: false,
            reached: 0,
            sidebar: Sidebar::default(),
            searched: false,
            searching: false,
            page_problem: None,
            scroll_reset: false,
            notice: None,
            problem: None,
            related: None,
            search_rows: 0,
            selected: None,
            shown: None,
            description_expanded: false,
            opening: false,
            hero: None,
            shots: Vec::new(),
            shot_urls: Vec::new(),
            pictures: HashMap::new(),
            stars: HashMap::new(),
            asked_pictures: HashSet::new(),
            picture_order: VecDeque::new(),
            missing_pictures: HashSet::new(),
            filters_open: false,
            dense: false,
            database: None,
            sweep_started: false,
            watch_check_at: None,
            watch_notice: None,
            reading: Reading::Unread,
            downloading: false,
            database_problem: None,
            key: KeyState::default(),
            key_input: TextEdit::new(""),
            vault,
            watch: Arc::new(key::Watch::new(transport)),
            keyed: None,
            made_up: made_up.then(|| Arc::new(Fixture::new()) as Arc<dyn Browse>),
            made_up_installed: match made_up {
                true => HashSet::from([rimstack_core::sources::browse::HARMONY.to_string()]),
                false => HashSet::new(),
            },
            page: PAGE,
            generation: 0,
            details_generation: 0,
            preview: Default::default(),
            revision: 0,
            rimstacks_key: false,
            tx,
            rx,
        }
    }

    /// A store standing in for the system's, for tests.
    #[cfg(test)]
    pub fn with_vault(mut self, vault: Arc<dyn Vault>) -> Workshop {
        self.vault = vault;
        self
    }

    /// The source searches go to now: the key's while Steam takes it, else the database.
    pub fn source(&self) -> Option<Arc<dyn Browse>> {
        if let Some(keyed) = self.keyed.as_ref().filter(|_| !self.watch.refused()) {
            return Some(keyed.clone());
        }
        self.kept_source()
    }

    /// The source without the key: what a refused key falls back to.
    fn kept_source(&self) -> Option<Arc<dyn Browse>> {
        if let Some(made_up) = &self.made_up {
            return Some(made_up.clone());
        }
        let db = self.database.as_ref()?;
        Some(Arc::new(Cache::new(db.index.clone())))
    }

    pub fn origin(&self) -> Origin {
        match (&self.mode, self.key_mode()) {
            (Mode::Off(_), _) => Origin::Off,
            (_, true) => Origin::Steam,
            (Mode::MadeUp, false) => Origin::MadeUp,
            _ if self.database.is_some() => Origin::Database,
            _ => Origin::Nothing,
        }
    }

    pub fn key_mode(&self) -> bool {
        self.keyed.is_some() && !self.watch.refused()
    }

    pub fn is_made_up(&self) -> bool {
        matches!(self.mode, Mode::MadeUp)
    }

    /// The sorts the source in use offers, labelled for the words asked.
    pub fn sort_offers(&self) -> Vec<SortOffer> {
        let offered = self.source().map_or_else(Vec::new, |s| s.sorts());
        facets::offers(&offered, self.words())
    }

    fn words(&self) -> bool {
        !Query::parse(&self.asked.text).words.is_empty()
    }

    /// The sort in use, by id.
    pub fn sort_id(&self) -> &'static str {
        facets::id_of(self.asked.sort)
    }

    pub fn sort_label(&self) -> &'static str {
        let id = self.sort_id();
        self.sort_offers()
            .into_iter()
            .find(|o| o.id == id)
            .map_or("Sort", |o| o.label)
    }

    pub fn can_load_more(&self) -> bool {
        self.more && !self.searching && self.related.is_none()
    }

    fn settle_sort(&mut self) {
        let words = self.words();
        let offers = self.sort_offers();
        let id = facets::effective(&self.wanted_sort, &offers, words);
        self.asked.sort = facets::sort_of(id).unwrap_or(Sort::Relevance);
        if !self.key_mode() {
            self.asked.collections = false;
        }
    }

    /// The picture a card shows, when it has one.
    pub fn picture(&self, id: &str) -> Option<&Picture> {
        self.pictures.get(id)
    }

    /// The card's picture was asked for and there is none: the item has no preview, or it
    /// couldn't be fetched. Until then a card without a picture is still loading.
    pub fn picture_missing(&self, id: &str) -> bool {
        self.missing_pictures.contains(id)
    }

    /// The installed game's folder, the database and the previews: RimHub's own.
    fn own(&self) -> Option<&Path> {
        match &self.mode {
            Mode::Window { own, .. } => own.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn previews_dir(&self) -> Option<PathBuf> {
        Some(self.own()?.join("previews"))
    }

    /// Lands what the jobs sent. True when anything changed on screen.
    fn drain(s: &mut App) -> bool {
        let mut any = false;
        while let Ok(msg) = s.workshop.rx.try_recv() {
            land(s, msg);
            any = true;
        }
        if any {
            s.workshop.revision += 1;
        }
        any
    }
}

/// The key's stand-in transport in made-up mode: there's no network to reach.
struct Refusing;

impl Transport for Refusing {
    fn call(
        &self,
        _: rimstack_core::rimworld::steamapi::Call,
        _: &serde_json::Value,
        _: &rimstack_core::rimworld::steamapi::ApiKey,
    ) -> Result<String, rimstack_core::sources::browse::Failure> {
        Err(rimstack_core::sources::browse::Failure::Unreachable)
    }
}

/// Sets the browser up for this run, as downloads are set up.
pub fn attach(s: &mut App, headless: bool) {
    if s.game.is_none() {
        return;
    }
    s.workshop = Workshop::new(match headless {
        true => Mode::Off(
            crate::language::tr("The Workshop browser works only in the window: headless runs never use the network")
                .into(),
        ),
        false => {
            let (own, rimstack) = crate::community::default_dirs();
            Mode::Window { own, rimstack }
        }
    });
    // Moving from RimStack: its key is looked for once, when RimHub has none of its own.
    let prefs = &s.settings.prefs;
    s.workshop.rimstacks_key =
        !headless && !prefs.steam_key_kept && !prefs.rimstack_key_checked && key::rimstack_kept();
}

/// On a thread that wakes the window, or in place headless (made-up only), landed at once.
fn run_job(s: &mut App, job: impl FnOnce(Sender<Msg>) + Send + 'static) {
    let tx = s.workshop.tx.clone();
    match s.waker.clone() {
        Some(waker) => {
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                job(tx);
                waker();
            });
        }
        None => {
            job(tx);
            Workshop::drain(s);
        }
    }
}

/// Called from `App::poll`.
pub fn poll(s: &mut App) -> bool {
    Workshop::drain(s)
}

fn now() -> u64 {
    crate::saves::now()
}

/// What showing the screen starts: the database and the key read (a window), or the made-up
/// items listed. Nothing here reaches the network but the due sweep, on its own thread.
pub fn wanted(s: &mut App) {
    match s.workshop.mode.clone() {
        Mode::Off(_) => {}
        Mode::MadeUp => {
            if s.screen == Screen::Workshop && !s.workshop.searched {
                let _ = search(s, 0, false);
            }
        }
        Mode::Window { own, rimstack } => {
            if s.workshop.reading == Reading::Unread {
                read_database(s, own, rimstack);
            }
            if s.screen == Screen::Workshop {
                sweep_if_due(s);
            }
            if s.settings.prefs.steam_key_kept
                && s.workshop.keyed.is_none()
                && !s.workshop.key.checking
            {
                read_key(s);
            } else if s.workshop.rimstacks_key
                && !s.settings.prefs.steam_key_kept
                && s.workshop.keyed.is_none()
                && !s.workshop.key.checking
            {
                read_rimstacks_key(s);
            }
            browse_on_open(s);
        }
    }
    discover(s);
}

/// Refreshes RimHub's own downloaded database when its sweep is due (RimStack's
/// `sweep_if_due`): once per run, on a thread, and only in a window. RimStack's copy is never
/// swept from here, since RimHub doesn't write it.
fn sweep_if_due(s: &mut App) {
    let w = &mut s.workshop;
    let Some(database) = w
        .database
        .as_ref()
        .filter(|db| !db.from_rimstack && db.items > 0)
    else {
        return;
    };
    let Some(own) = w.own().map(Path::to_path_buf) else {
        return;
    };
    if w.sweep_started || s.waker.is_none() {
        return;
    }
    w.sweep_started = true;
    let index = database.index.clone();
    run_job(s, move |tx| {
        let file = workshopsweep::file_in(&own);
        let at = now();
        let result = if workshopsweep::Sweep::due_in(&file, at) {
            sweep::run(
                index.ids(),
                &file,
                &sweep::Web::default(),
                &sweep::Pace::GENTLE,
                at,
            )
            .map(|_| true)
            .map_err(|e| e.to_string())
        } else {
            Ok(false)
        };
        let _ = tx.send(Msg::Swept(result));
    });
}

/// Checks watched items for updates while the window is open: now, then every 15 minutes
/// (RimStack checks on its update interval). Lands as `Msg::Watched`.
pub fn window_effects(s: &mut App, tx: &mut rune::Tx) -> bool {
    if !matches!(s.workshop.mode, Mode::Window { .. }) || s.waker.is_none() {
        return false;
    }
    let watched = &s.settings.prefs.workshop_watched;
    // With checks by themselves on, the app-wide update check asks about watched items too.
    if watched.is_empty() || s.settings.prefs.mod_checks {
        s.workshop.watch_check_at = None;
        return false;
    }
    let now = Instant::now();
    if let Some(at) = s.workshop.watch_check_at.filter(|&at| at > now) {
        tx.wake_after(at - now);
        return false;
    }
    let interval = Duration::from_secs(15 * 60);
    s.workshop.watch_check_at = Some(now + interval);
    tx.wake_after(interval);
    let before = watched.clone();
    run_job(s, move |tx| {
        let ids: Vec<_> = before.keys().cloned().collect();
        let answer =
            rimstack_core::rimworld::workshop::fetch_details(&ids).map_err(|e| e.to_string());
        let _ = tx.send(Msg::Watched { before, answer });
    });
    false
}

/// The expansions installed, by package ID: what "only expansions I own" is told.
fn official_ids(s: &App) -> Vec<String> {
    Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter().copied())
        .filter_map(|uid| s.mods.get(uid))
        .map(|m| ids::fold(&m.id))
        .filter(|id| id.starts_with("ludeon.rimworld."))
        .collect()
}

/// Blocks on the disk: RimHub's copy first, RimStack's when RimHub has none.
fn read_from(dirs: &[(PathBuf, bool)], official: &[String]) -> Option<Database> {
    dirs.iter().find_map(|(dir, theirs)| {
        let file = workshopindex::file_in(dir);
        let meta = std::fs::metadata(&file).ok().filter(|m| m.len() > 0)?;
        let sweep = workshopsweep::Sweep::read(&workshopsweep::file_in(dir));
        let index = Index::read(&file).with_sweep(&sweep);
        let names = workshopdb::read(&workshopdb::file_in(dir));
        let mut owned: Vec<String> = official
            .iter()
            .filter_map(|id| names.get(id))
            .map(|item| item.workshop_id.clone())
            .collect();
        owned.sort();
        let at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        Some(Database {
            items: index.len(),
            index: Arc::new(index),
            at,
            from_rimstack: *theirs,
            owned,
        })
    })
}

fn dirs_of(own: Option<PathBuf>, rimstack: Option<PathBuf>) -> Vec<(PathBuf, bool)> {
    [(own, false), (rimstack, true)]
        .into_iter()
        .filter_map(|(d, theirs)| Some((d?, theirs)))
        .collect()
}

fn read_database(s: &mut App, own: Option<PathBuf>, rimstack: Option<PathBuf>) {
    s.workshop.reading = Reading::Busy;
    let official = official_ids(s);
    run_job(s, move |tx| {
        let found = read_from(&dirs_of(own, rimstack), &official);
        let _ = tx.send(Msg::Database(found));
    });
}

/// Asks the credential store for the key and builds Steam's source with it, off this thread.
fn read_key(s: &mut App) {
    s.workshop.key.checking = true;
    let vault = s.workshop.vault.clone();
    let watch: Arc<dyn Transport> = s.workshop.watch.clone();
    let index = s.workshop.database.as_ref().map(|d| d.index.clone());
    let mature = s.settings.prefs.show_mature;
    run_job(s, move |tx| {
        let answer = vault.get().map(|held| {
            let key = rimstack_core::rimworld::steamapi::ApiKey::new(&held?)?;
            Some(Arc::new(Steam::new(key, watch, index, mature)) as Arc<dyn Browse>)
        });
        let _ = tx.send(Msg::Keyed(answer));
    });
}

/// Reads the key RimStack kept (never writing its entry), keeps a copy as RimHub's own and
/// builds Steam's source with it, off this thread. Asked once: the player can forget the copy
/// without RimStack's coming back.
fn read_rimstacks_key(s: &mut App) {
    s.workshop.rimstacks_key = false;
    s.workshop.key.checking = true;
    s.settings.prefs.rimstack_key_checked = true;
    s.settings.changed();
    let vault = s.workshop.vault.clone();
    let watch: Arc<dyn Transport> = s.workshop.watch.clone();
    let index = s.workshop.database.as_ref().map(|d| d.index.clone());
    let mature = s.settings.prefs.show_mature;
    run_job(s, move |tx| {
        let answer = vault.rimstacks().map(|held| {
            let key = rimstack_core::rimworld::steamapi::ApiKey::new(&held?)?;
            let kept = vault.set(key.reveal()).is_ok();
            let source = Arc::new(Steam::new(key, watch, index, mature)) as Arc<dyn Browse>;
            Some((source, kept))
        });
        let _ = tx.send(Msg::KeyFromRimStack(answer));
    });
}

/// Runs the search asked (`offset` 0 starts again; more appends), off the window's thread.
fn search(s: &mut App, offset: usize, append: bool) -> Result<String, String> {
    let w = &mut s.workshop;
    if let Mode::Off(why) = &w.mode {
        return Err(why.clone());
    }
    let Some(source) = w.source() else {
        return Err(match w.reading {
            Reading::Busy | Reading::Unread => crate::language::tr(
                "The Workshop database is still being read: search again in a moment",
            )
            .into(),
            _ => crate::language::tr(
                "Download the Workshop database first, or search Steam with a key",
            )
            .into(),
        });
    };
    w.settle_sort();
    if !append {
        w.related = None;
        w.more = false;
        w.scroll_reset = true;
    }
    w.generation += 1;
    w.searching = true;
    w.searched = true;
    w.problem = None;
    w.page_problem = None;
    let generation = w.generation;
    let count = if append {
        w.page
    } else {
        // Back from a related list asks again for as many rows as were showing.
        w.page
            .max(std::mem::take(&mut w.search_rows).min(w.page * 4))
    };
    let keyed = w.key_mode();
    let fallback = if keyed { w.kept_source() } else { None };
    let owned = w.asked.picked.hide_unowned.then(|| match &w.database {
        Some(db) => db.owned.clone(),
        // Made-up: the made-up game owns the second made-up expansion.
        None => vec!["1826140".to_string()],
    });
    let asked = w.asked.clone();
    let watch = w.watch.clone();
    let game = s.mods.current_game();
    let text = asked.text.clone();
    run_job(s, move |tx| {
        let request = Request {
            query: Query::parse(&asked.text),
            filters: asked.picked.filters(owned),
            sort: asked.sort,
            collections: asked.collections,
            offset,
            count,
        };
        watch.forget();
        let answer = match search_in(&*source, &request, &asked, &game) {
            Err(problem) if keyed => match (watch.take(), fallback) {
                (Some(failure), Some(cache)) => {
                    let notice = match failure {
                        rimstack_core::sources::browse::Failure::Status(401 | 403) => {
                            "Steam refused the key: searching the downloaded database instead"
                        }
                        _ => "Steam couldn't be reached: searching the downloaded database instead",
                    };
                    search_in(&*cache, &request, &asked, &game).map(|mut found| {
                        found.notice = Some(notice.to_string());
                        found
                    })
                }
                _ => Err(problem),
            },
            answer => answer,
        };
        let _ = tx.send(Msg::Found {
            generation,
            append,
            reached: offset + count,
            answer,
        });
    });
    Ok(match (s.workshop.searching, text.trim()) {
        (true, "") => crate::language::tr("Searching the Workshop…").into(),
        (true, t) => crate::tr!("Searching the Workshop for {}…", format!("{t:?}")),
        (false, _) => found_said(&s.workshop),
    })
}

fn search_in(
    source: &dyn Browse,
    request: &Request,
    asked: &Asked,
    game: &str,
) -> Result<Found, String> {
    let page = source.search(request).map_err(|e| e.to_string())?;
    let sidebar = (request.offset == 0).then(|| {
        Sidebar::of(
            source.counts(request).as_ref(),
            &source.catalog(),
            &asked.picked,
            Some(game).filter(|g| !g.is_empty()),
            !asked.text.trim().is_empty(),
            page.total,
        )
    });
    Ok(Found {
        rows: shown::rows_of(source, &page.ids),
        total: page.total,
        sidebar,
        notice: None,
    })
}

fn found_said(w: &Workshop) -> String {
    match (&w.problem, &w.related) {
        (Some(why), _) => why.clone(),
        (None, Some((which, _, name))) => {
            crate::tr!("{}: {}", which.said(name), w.sidebar_found(w.rows.len()))
        }
        (None, None) => w.sidebar.found(),
    }
}

impl Workshop {
    fn sidebar_found(&self, n: usize) -> String {
        crate::tr_n!(n, "{} item", "{} items")
    }
}

/// A related list: what an item requires, what needs it, its author's others, a collection's.
fn related(s: &mut App, which: Related, id: String) -> Result<String, String> {
    let w = &mut s.workshop;
    let source = w
        .source()
        .ok_or(crate::language::tr("There's nothing to search yet"))?;
    if w.related.is_none() {
        w.search_rows = w.rows.len();
    }
    let name = w
        .shown
        .as_ref()
        .filter(|sh| sh.id == id)
        .map(|sh| sh.title.clone())
        .or_else(|| source.entry(&id).map(|e| e.title))
        .unwrap_or_else(|| id.clone());
    w.related = Some((which, id.clone(), name.clone()));
    w.more = false;
    w.page_problem = None;
    w.scroll_reset = true;
    w.generation += 1;
    w.searching = true;
    w.problem = None;
    let generation = w.generation;
    run_job(s, move |tx| {
        let ids = match which {
            Related::Requires => source.requires(&id),
            Related::NeededBy => source.needed_by(&id),
            Related::SameAuthor => source.same_author(&id),
            Related::Collection => source.collection_items(std::slice::from_ref(&id)),
        };
        let answer = ids.map_err(|e| e.to_string()).map(|ids| {
            let rows = shown::rows_of(&*source, &ids);
            Found {
                total: rows.len(),
                rows,
                sidebar: None,
                notice: None,
            }
        });
        let _ = tx.send(Msg::Found {
            generation,
            append: false,
            reached: 0,
            answer,
        });
    });
    Ok(match s.workshop.searching {
        true => format!("{}…", which.said(&name)),
        false => found_said(&s.workshop),
    })
}

/// A made-up picture for a made-up item, painted from its id: the viewer paints the same.
fn painted(id: &str) -> Pixels {
    crate::gallery::painted(id)
}

/// Each card's picture and stars: from Steam (or the database's source) for real, made up for
/// made-up items. Only ids not asked before.
fn fetch_pictures(s: &mut App) {
    let start = s
        .workshop
        .rows
        .len()
        .saturating_sub(s.workshop.page.min(MOST_PICTURES));
    fetch_pictures_for(s, start..s.workshop.rows.len());
}

pub fn fetch_pictures_for(s: &mut App, indices: impl IntoIterator<Item = usize>) {
    let w = &s.workshop;
    let ids: Vec<String> = indices
        .into_iter()
        .filter_map(|index| w.rows.get(index))
        .map(|r| r.id.clone())
        .collect();
    fetch_picture_ids(s, ids);
}

fn fetch_picture_ids(s: &mut App, ids: Vec<String>) {
    let w = &mut s.workshop;
    let Some(source) = w.source() else { return };
    let ids: Vec<_> = ids
        .into_iter()
        .filter(|id| !w.asked_pictures.contains(id))
        .collect();
    if ids.is_empty() {
        return;
    }
    for id in &ids {
        w.asked_pictures.insert(id.clone());
        w.picture_order.push_back(id.clone());
    }
    while w.picture_order.len() > MOST_PICTURES {
        if let Some(id) = w.picture_order.pop_front() {
            w.pictures.remove(&id);
            w.asked_pictures.remove(&id);
            w.missing_pictures.remove(&id);
            w.stars.remove(&id);
        }
    }
    let made_up = w.is_made_up();
    if !made_up && s.waker.is_none() {
        return;
    }
    let dir = w.previews_dir();
    run_job(s, move |tx| {
        let details = source.details(&ids).unwrap_or_default();
        for id in &ids {
            let found = details.iter().find(|d| d.id == *id);
            let stars = shown::stars_of(found.and_then(|d| d.votes));
            let url = found.map(|d| d.preview_url.as_str()).unwrap_or_default();
            // Made-up collections have no picture, as many real ones don't.
            let collection = found.is_some_and(|d| d.collection);
            let picture = match (&dir, made_up) {
                (_, true) if collection => None,
                (_, true) => Some(Picture::Painted(painted(id))),
                (Some(dir), false) if !url.is_empty() => {
                    previews::fetch(url, dir).ok().map(Picture::File)
                }
                _ => None,
            };
            let _ = tx.send(Msg::Picture {
                id: id.clone(),
                picture,
                stars,
            });
        }
        if let Some(dir) = &dir {
            previews::trim(dir, previews::CACHE_CAP);
        }
    });
}

/// Opens an item in the details column: what the source knows at once, Steam's answer after.
fn select(s: &mut App, id: String) -> Result<String, String> {
    let w = &mut s.workshop;
    let source = w
        .source()
        .ok_or(crate::language::tr("There's nothing to search yet"))?;
    if w.selected.as_deref() != Some(&id) {
        w.description_expanded = false;
        w.hero = None;
        w.shots.clear();
        w.shot_urls.clear();
        w.shown = None;
    }
    w.selected = Some(id.clone());
    w.opening = true;
    w.details_generation += 1;
    let generation = w.details_generation;
    let title = w
        .rows
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.title.clone())
        .or_else(|| source.entry(&id).map(|e| e.title))
        .unwrap_or_else(|| id.clone());
    run_job(s, move |tx| {
        let (details, problem) = match source.item_details(&id) {
            Ok(found) => (found, None),
            Err(why) => (None, Some(why.to_string())),
        };
        let entry = source.entry(&id).or_else(|| {
            details.as_ref().map(|d| workshopindex::Entry {
                id: d.id.clone(),
                title: d.title.clone(),
                author: None,
                package_id: None,
                tags: d.tags.clone(),
                requires: Vec::new(),
                dlc: Vec::new(),
            })
        });
        let answer = Ok(entry.map(|e| Shown::of(&e, &*source, details.as_ref(), problem, now())));
        let _ = tx.send(Msg::Details {
            generation,
            answer: Box::new(answer),
        });
    });
    Ok(match &s.workshop.shown {
        Some(sh) if !s.workshop.opening => sh.title.clone(),
        _ => crate::tr!("Opening {}…", title),
    })
}

/// The opened item's preview and screenshots.
fn fetch_hero(s: &mut App, shown: &Shown) {
    let made_up = s.workshop.is_made_up();
    let dir = s.workshop.previews_dir();
    let (id, url, shots) = (
        shown.id.clone(),
        shown.preview_url.clone(),
        shown.screenshot_urls.clone(),
    );
    if !made_up && (dir.is_none() || (url.is_empty() && shots.is_empty())) {
        return;
    }
    run_job(s, move |tx| {
        let take = |url: &str| -> Option<Picture> {
            match (&dir, made_up) {
                (_, true) => Some(Picture::Painted(painted(url))),
                (Some(dir), false) => previews::fetch(url, dir).ok().map(Picture::File),
                _ => None,
            }
        };
        let hero = match made_up {
            true => Some(Picture::Painted(painted(&id))),
            false if url.is_empty() => None,
            false => take(&url),
        };
        let shots = shots
            .iter()
            .take(SCREENSHOTS)
            .filter_map(|u| Some((u.clone(), take(u)?)))
            .collect();
        let _ = tx.send(Msg::Hero { id, hero, shots });
    });
}

/// Is this Workshop id installed: in the library, made up as installed, or downloaded this run.
pub fn installed(s: &App, id: &str) -> bool {
    s.downloads.installed.contains(id)
        || s.workshop.made_up_installed.contains(id)
        || s.downloads
            .entries
            .iter()
            .any(|e| e.source == id && e.state == crate::downloads::State::Done && e.uid.is_some())
}

pub fn visible_rows(s: &App) -> impl Iterator<Item = (usize, &Row)> {
    s.workshop
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| !s.settings.prefs.workshop_hide_installed || !installed(s, &r.id))
}

/// Is it waiting or running in the Downloads queue.
pub fn queued(s: &App, id: &str) -> bool {
    s.downloads.is_queued(id)
}

/// What a card or the details say of an item: installed, queued, or nothing (it can be added).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Installed,
    Queued,
    New,
}

pub fn standing(s: &App, id: &str) -> Standing {
    if installed(s, id) {
        Standing::Installed
    } else if queued(s, id) {
        Standing::Queued
    } else {
        Standing::New
    }
}

/// Both the preview and the action walk the same cached graph. The action always
/// checks again since the user may have changed the queue in another panel.
fn queue_plan(s: &App, source: &dyn Browse, id: &str) -> (Vec<(String, String)>, usize) {
    let mut list = DownloadList::default();
    for e in &s.downloads.entries {
        if !e.state.finished() {
            list.add(ListRow::new(e.source.clone(), e.title.clone(), Why::Added));
        }
    }
    let already = list.rows().len();
    let done = add_with_requirements(&mut list, source, &|at| installed(s, at), id);
    let items = list.rows()[already..]
        .iter()
        .map(|r| (r.id.clone(), r.title.clone()))
        .collect();
    (items, done.unknown.len())
}

#[derive(Default)]
pub struct Preview {
    stamp: (u64, u64, u64, u64),
    pub downloads: usize,
    pub unknown: usize,
    pub exact: Option<u32>,
    pub alternatives: Vec<u32>,
}

/// Only an exact Workshop ID can identify a copy for activation. Sharing a
/// package ID (including RimWorld's _steam suffix) is evidence of a variant.
fn copies(s: &App, id: &str, package: Option<&str>) -> (Option<u32>, Vec<u32>) {
    let exact = crate::unsubscribe::installed_from(s, id).or_else(|| {
        s.downloads.entries.iter().find_map(|e| {
            let uid = e.uid?;
            (e.source == id
                && e.state == crate::downloads::State::Done
                && s.mods.place(uid).is_some())
            .then_some(uid)
        })
    });
    let Some(package) = exact
        .and_then(|uid| s.mods.get(uid))
        .map(|m| m.id.as_str())
        .filter(|p| !p.is_empty())
        .or(package)
    else {
        return (exact, vec![]);
    };
    let base = ids::split_steam(package).0;
    if base.is_empty() {
        return (exact, vec![]);
    }
    let alternatives = [Side::Active, Side::Inactive]
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter().copied())
        .filter(|&uid| {
            Some(uid) != exact
                && s.mods.get(uid).is_some_and(|m| {
                    !m.id.is_empty()
                        && (s.game.is_none() || m.installed.is_some())
                        && ids::split_steam(&m.id).0 == base
                })
        })
        .collect();
    (exact, alternatives)
}

/// One selected item only. Never walk the installed library per card or frame.
pub fn preview<'a>(s: &'a App, shown: &Shown) -> std::cell::Ref<'a, Preview> {
    let w = &s.workshop;
    let stamp = (
        w.details_generation,
        w.revision,
        s.mods.revision(),
        s.downloads.revision,
    );
    if w.preview.borrow().as_ref().is_none_or(|p| p.stamp != stamp) {
        let source = w.source();
        let package = source
            .as_ref()
            .and_then(|src| src.entry(&shown.id))
            .and_then(|entry| entry.package_id);
        let (exact, alternatives) = copies(s, &shown.id, package.as_deref());
        let (downloads, unknown) = if let Some(src) = source
            .filter(|_| !shown.collection && (!shown.requires.is_empty() || shown.unknown > 0))
        {
            let (items, unknown) = queue_plan(s, &*src, &shown.id);
            (items.len(), unknown)
        } else {
            (0, shown.unknown)
        };
        w.preview.replace(Some(Preview {
            stamp,
            downloads,
            unknown,
            exact,
            alternatives,
        }));
    }
    std::cell::Ref::map(w.preview.borrow(), |p| p.as_ref().unwrap())
}

/// Hands an item (and, asked, what it requires and isn't installed) to the Downloads queue,
/// waiting for Download there. A collection is queued whole: Downloads opens it into its items.
fn add(s: &mut App, id: String, with_requirements: bool) -> Result<String, String> {
    let source = s
        .workshop
        .source()
        .ok_or(crate::language::tr("There's nothing to search yet"))?;
    let collection = s
        .workshop
        .shown
        .as_ref()
        .is_some_and(|sh| sh.id == id && sh.collection);
    let title = source
        .entry(&id)
        .map(|e| e.title)
        .or_else(|| {
            s.workshop
                .rows
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.title.clone())
        })
        .unwrap_or_else(|| id.clone());
    if installed(s, &id) && !with_requirements {
        return Err(crate::tr!("{} is already installed", title));
    }
    if queued(s, &id) && !with_requirements {
        return Err(crate::tr!("{} is already in the Downloads queue", title));
    }
    let mut items: Vec<(String, String)> = Vec::new();
    let mut unknown = 0;
    if with_requirements {
        (items, unknown) = queue_plan(s, &*source, &id);
    } else {
        items.push((id.clone(), title.clone()));
    }
    if items.is_empty() {
        return Err(crate::tr!(
            "{} and what it requires are installed or queued already",
            title
        ));
    }
    let n = s.downloads.queue_workshop(&items, collection);
    let more = n.saturating_sub(1);
    let mut said = match (items.first().is_some_and(|(at, _)| *at == id), more) {
        (true, 0) => crate::tr!("Queued {} on Downloads", title),
        (true, m) => crate::tr_count!(
            m,
            "Queued {} and {} mod it requires on Downloads",
            "Queued {} and {} mods it requires on Downloads",
            title,
            m
        ),
        (false, _) => crate::tr_n!(
            n,
            "Queued {} mod {} requires on Downloads",
            "Queued {} mods {} requires on Downloads",
            title
        ),
    };
    if unknown > 0 {
        said += &crate::tr_n!(
            unknown,
            "; {} requirement isn't in the database",
            "; {} requirements aren't in the database"
        );
    }
    Ok(said)
}

/// Keeps the opened collection as a list named after it: installed mods by package ID, the rest
/// by Workshop ID until installed.
fn save_collection_list(s: &mut App, id: &str) -> Result<String, String> {
    let shown = s
        .workshop
        .shown
        .as_ref()
        .filter(|sh| sh.id == id && sh.collection)
        .cloned()
        .ok_or_else(|| crate::language::tr("Open a collection first").to_string())?;
    if shown.items.is_empty() {
        return Err(crate::language::tr("This collection has no items to save").into());
    }
    let base = shown.title.trim();
    let base = if base.is_empty() {
        crate::language::tr("Workshop collection").to_string()
    } else {
        base.to_string()
    };
    let ids = crate::lists::collection_ids(s, &shown.items);
    let n = ids.len();
    let waker = s.waker.clone();
    let chosen = s.lists.chosen.clone();
    let from_same = s
        .lists
        .kept
        .iter()
        .find(|k| k.from == crate::lists::Origin::RimHub && k.collection.as_deref() == Some(id))
        .map(|k| k.name.clone());
    let name = match from_same {
        Some(name) => name,
        None => s.lists.free_name(&base),
    };
    s.lists
        .keep_as(&name, ids, Some(id.to_string()), waker.as_ref())?;
    s.lists.chosen = chosen;
    Ok(crate::tr_count!(
        n,
        "Saved {} as a list ({} mod)",
        "Saved {} as a list ({} mods)",
        format!("{:?}", name),
        n
    ))
}

/// Downloads RimSort's Steam Workshop Database into RimHub's folder (a big file: a few minutes
/// on a slow line), then reads it.
fn download_database(s: &mut App) -> Result<String, String> {
    let w = &mut s.workshop;
    match &w.mode {
        Mode::Off(why) => return Err(why.clone()),
        Mode::MadeUp => {
            return Err(
                crate::language::tr("Made-up mods search made-up items: start with --installed to download the Workshop database")
                    .into(),
            );
        }
        Mode::Window { .. } => {}
    }
    if w.downloading {
        return Err(crate::language::tr("Already downloading the Workshop database").into());
    }
    let own = w.own().map(Path::to_path_buf).ok_or(crate::language::tr(
        "There's no folder to keep the database in: the system's data folder isn't known",
    ))?;
    w.downloading = true;
    w.database_problem = None;
    let official = official_ids(s);
    run_job(s, move |tx| {
        let got = std::fs::create_dir_all(&own)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                workshopdb::download(&workshopdb::file_in(&own))
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            });
        let read = got
            .is_ok()
            .then(|| read_from(&[(own, false)], &official))
            .flatten();
        let _ = tx.send(Msg::Downloaded(got));
        if read.is_some() {
            let _ = tx.send(Msg::Database(read));
        }
    });
    Ok(crate::language::tr("Downloading the Workshop database…").into())
}

/// Checks the key with one cheap call to Steam, then keeps it in the credential store.
fn keep_key(s: &mut App, typed: String) -> Result<String, String> {
    let w = &mut s.workshop;
    if let Mode::Off(why) = &w.mode {
        return Err(why.clone());
    }
    let Some(key) = rimstack_core::rimworld::steamapi::ApiKey::new(&typed) else {
        return Err(crate::language::tr("Type the key first").into());
    };
    if w.key.checking {
        return Err(crate::language::tr("Already checking a key").into());
    }
    w.key_input = TextEdit::new("");
    w.key.checking = true;
    w.key.note = None;
    w.watch.forgive();
    let vault = w.vault.clone();
    let made_up = w.is_made_up();
    let watch: Arc<dyn Transport> = w.watch.clone();
    let index = w.database.as_ref().map(|d| d.index.clone());
    let mature = s.settings.prefs.show_mature;
    run_job(s, move |tx| {
        let answer = if made_up {
            vault
                .set(key.reveal())
                .map(|()| Arc::new(Steam::fixture()) as Arc<dyn Browse>)
        } else {
            match check_key(&Web::default(), &key) {
                KeyCheck::Valid => vault
                    .set(key.reveal())
                    .map(|()| Arc::new(Steam::new(key, watch, index, mature)) as Arc<dyn Browse>),
                KeyCheck::Invalid => Err(crate::language::tr("Steam refused this key").into()),
                KeyCheck::Unreachable => Err(crate::language::tr(
                    "Steam couldn't be reached to check the key, so it wasn't kept",
                )
                .into()),
            }
        };
        let _ = tx.send(Msg::KeyKept(answer));
    });
    Ok(match s.workshop.key.checking {
        true => crate::language::tr("Checking the key with Steam…").into(),
        false => key_said(&s.workshop),
    })
}

fn key_said(w: &Workshop) -> String {
    match (&w.key.note, w.key_mode()) {
        (Some(note), _) => note.clone(),
        (None, true) => crate::language::tr("Searching Steam with your key").into(),
        (None, false) => crate::language::tr("The key is forgotten").into(),
    }
}

fn forget_key(s: &mut App) -> Result<String, String> {
    if !s.settings.prefs.steam_key_kept && s.workshop.keyed.is_none() {
        return Err(crate::language::tr("No key is kept").into());
    }
    let vault = s.workshop.vault.clone();
    s.workshop.keyed = None;
    s.workshop.key = KeyState::default();
    s.workshop.watch.forgive();
    // Made-up mods use an in-memory store: the real settings keep pointing at the real key.
    if s.game.is_some() {
        s.settings.prefs.steam_key_kept = false;
        s.settings.changed();
    }
    run_job(s, move |tx| {
        let _ = tx.send(Msg::KeyForgotten(vault.delete()));
    });
    after_source_change(s);
    Ok(crate::language::tr("Forgot the Steam key: searching the database").into())
}

/// The source changed (a key kept or forgotten, the database read): the results go again.
// Run once per browser session, whether the source was ready before or after opening.
// Hub queries have their own lifecycle. They must never replace the user's
// search, selected item, facets or pagination.
pub fn discover(s: &mut App) {
    let w = &s.workshop;
    if s.screen != Screen::Hub
        || s.settings.prefs.hide_hub_workshop
        || w.discovering
        || w.key.checking
        || w.discovered_at
            .is_some_and(|t| now().saturating_sub(t) < 1800)
    {
        return;
    }
    let Some(source) = w.source() else { return };
    let weekly = source.sorts().contains(&Sort::Trending { days: 7 });
    let w = &mut s.workshop;
    w.weekly = weekly;
    w.discovering = true;
    w.discovery_failed = false;
    w.discovery_generation += 1;
    let generation = w.discovery_generation;
    run_job(s, move |tx| {
        let request = Request {
            query: Query::parse(""),
            filters: Picked::default().filters(None),
            sort: if weekly {
                Sort::Trending { days: 7 }
            } else {
                Sort::MostRecent
            },
            collections: false,
            offset: 0,
            count: 8,
        };
        let result = source
            .search(&request)
            .map(|p| shown::rows_of(&*source, &p.ids))
            .map_err(|e| e.to_string());
        let _ = tx.send(Msg::Discover(generation, result));
    });
}

fn browse_on_open(s: &mut App) {
    let w = &s.workshop;
    if s.screen == Screen::Workshop
        && !w.searched
        && !w.key.checking
        && w.query.text.trim().is_empty()
        && w.source().is_some()
    {
        let _ = search(s, 0, false);
    }
}

fn after_source_change(s: &mut App) {
    s.workshop.discovery_generation += 1;
    s.workshop.discovering = false;
    s.workshop.discovered_at = None;
    s.workshop.discoveries.clear();
    s.workshop.discovery_failed = false;
    discover(s);
    s.workshop.settle_sort();
    // Another source knows other pictures and votes: ask for them again.
    s.workshop.asked_pictures.clear();
    s.workshop.picture_order.clear();
    s.workshop.pictures.clear();
    s.workshop.missing_pictures.clear();
    s.workshop.stars.clear();
    if s.workshop.searched {
        let _ = search(s, 0, false);
    } else {
        browse_on_open(s);
    }
}

fn land(s: &mut App, msg: Msg) {
    match msg {
        Msg::Discover(generation, result) => {
            let w = &mut s.workshop;
            if generation != w.discovery_generation {
                return;
            }
            w.discovering = false;
            w.discovery_failed = result.is_err();
            w.discovered_at = result.is_ok().then(now);
            w.discoveries = result.unwrap_or_default();
            if !s.settings.prefs.hide_hub_workshop && s.screen == Screen::Hub {
                let ids = w.discoveries.iter().take(8).map(|r| r.id.clone()).collect();
                fetch_picture_ids(s, ids);
            }
        }
        Msg::Found {
            generation,
            append,
            reached,
            answer,
        } => {
            let w = &mut s.workshop;
            if generation != w.generation {
                return;
            }
            w.searching = false;
            match answer {
                Ok(found) => {
                    if let Some(sidebar) = found.sidebar {
                        w.sidebar = sidebar;
                    }
                    if let Some(notice) = found.notice {
                        w.notice = Some(notice);
                    }
                    if w.watch.refused() {
                        w.key.refused = true;
                        w.key.note = Some(
                            crate::language::tr(
                                "Steam refused the key: searching the downloaded database instead",
                            )
                            .into(),
                        );
                    }
                    if append {
                        let present: HashSet<String> =
                            w.rows.iter().map(|r| r.id.clone()).collect();
                        w.rows
                            .extend(found.rows.into_iter().filter(|r| !present.contains(&r.id)));
                    } else {
                        w.rows = found.rows;
                    }
                    w.total = found.total;
                    w.reached = reached;
                    w.more = w.related.is_none() && reached < found.total;
                    w.problem = None;
                }
                Err(why) if append => {
                    s.notice = why.clone();
                    w.page_problem = Some(why);
                    return;
                }
                Err(why) => {
                    w.rows.clear();
                    (w.total, w.more) = (0, false);
                    w.problem = Some(why);
                }
            }
            s.notice = found_said(&s.workshop);
            fetch_pictures(s);
        }
        Msg::Picture { id, picture, stars } => {
            let w = &mut s.workshop;
            if !w.asked_pictures.contains(&id) {
                return;
            }
            match picture {
                Some(p) => {
                    w.missing_pictures.remove(&id);
                    w.pictures.insert(id.clone(), p);
                }
                None if !w.pictures.contains_key(&id) => {
                    w.missing_pictures.insert(id.clone());
                }
                None => {}
            }
            if !stars.is_empty() {
                w.stars.insert(id, stars);
            }
        }
        Msg::Details { generation, answer } => {
            if generation != s.workshop.details_generation {
                return;
            }
            s.workshop.opening = false;
            match *answer {
                Ok(Some(shown)) => {
                    fetch_hero(s, &shown);
                    s.workshop.preview.get_mut().take();
                    s.workshop.shown = Some(shown);
                }
                Ok(None) => {
                    s.workshop.shown = None;
                    s.notice =
                        crate::language::tr("Neither the database nor Steam knows that item")
                            .into();
                }
                Err(why) => s.notice = why,
            }
        }
        Msg::Hero { id, hero, shots } => {
            let w = &mut s.workshop;
            if w.selected.as_deref() == Some(&id) {
                w.hero = hero;
                (w.shot_urls, w.shots) = shots.into_iter().unzip();
            }
        }
        Msg::Database(found) => {
            let w = &mut s.workshop;
            w.reading = match found {
                Some(_) => Reading::Ready,
                None => Reading::Missing,
            };
            let had = w.database.is_some();
            w.database = found.or(w.database.take());
            // The key's source carries the database for what Steam can't answer: build it again.
            if w.keyed.is_some() && (!had || w.sweep_started) {
                w.keyed = None;
                read_key(s);
            }
            after_source_change(s);
            if s.screen == Screen::Workshop {
                sweep_if_due(s);
            }
        }
        Msg::Swept(Ok(true)) => {
            if let Mode::Window { own, rimstack } = s.workshop.mode.clone() {
                read_database(s, own, rimstack);
            }
        }
        Msg::Swept(Ok(false)) => {}
        Msg::Swept(Err(why)) => {
            s.notice = crate::tr!("Workshop refresh failed: {}", why);
        }
        Msg::Watched { before, answer } => {
            let Ok(found) = answer else { return };
            let watched = &mut s.settings.prefs.workshop_watched;
            let mut updated = Vec::new();
            let mut changed = false;
            for item in found {
                if let Some(seen) = watched.get_mut(&item.id)
                    && before.get(&item.id) == Some(seen)
                    && item.updated > *seen
                {
                    if *seen > 0 {
                        updated.push(item.title);
                    }
                    *seen = item.updated;
                    changed = true;
                }
            }
            if changed {
                s.settings.changed();
            }
            if let [name] = updated.as_slice() {
                s.notice = crate::tr!("{} was updated on the Workshop", name);
                s.workshop.watch_notice = Some(s.notice.clone());
            } else if !updated.is_empty() {
                s.notice = crate::tr!(
                    "{} watched mods were updated on the Workshop",
                    updated.len()
                );
                s.workshop.watch_notice = Some(s.notice.clone());
            }
        }
        Msg::Downloaded(got) => {
            let w = &mut s.workshop;
            w.downloading = false;
            match got {
                Ok(()) => s.notice = crate::language::tr("Downloaded the Workshop database").into(),
                Err(why) => {
                    let said = crate::tr!("The Workshop database didn't download: {}", why);
                    w.database_problem = Some(said.clone());
                    s.notice = said;
                }
            }
        }
        Msg::Keyed(answer) => {
            let w = &mut s.workshop;
            w.key.checking = false;
            match answer {
                Ok(Some(source)) => {
                    w.keyed = Some(source);
                    w.key = KeyState {
                        in_use: true,
                        origin: Some(KeyOrigin::Stored),
                        ..KeyState::default()
                    };
                }
                Ok(None) => {
                    // The store holds no key: the flag was wrong.
                    s.settings.prefs.steam_key_kept = false;
                    s.settings.changed();
                }
                Err(why) => w.key.note = Some(why),
            }
            after_source_change(s);
        }
        Msg::KeyKept(answer) => {
            let w = &mut s.workshop;
            w.key.checking = false;
            match answer {
                Ok(source) => {
                    w.keyed = Some(source);
                    w.key = KeyState {
                        in_use: true,
                        origin: Some(KeyOrigin::Typed),
                        ..KeyState::default()
                    };
                    if s.game.is_some() {
                        s.settings.prefs.steam_key_kept = true;
                        s.settings.changed();
                    }
                    s.notice = crate::language::tr("Kept the key: searching Steam with it").into();
                }
                Err(why) => {
                    w.key.note = Some(why.clone());
                    s.notice = why;
                }
            }
            after_source_change(s);
        }
        Msg::KeyFromRimStack(answer) => {
            let w = &mut s.workshop;
            w.key.checking = false;
            match answer {
                Ok(Some((source, kept))) => {
                    w.keyed = Some(source);
                    w.key = KeyState {
                        in_use: true,
                        origin: Some(KeyOrigin::RimStack),
                        ..KeyState::default()
                    };
                    if kept {
                        s.settings.prefs.steam_key_kept = true;
                        s.settings.changed();
                    }
                    s.notice =
                        crate::language::tr("Searching Steam with the key RimStack kept").into();
                }
                // RimStack's entry is gone: the database is searched, as without a key.
                Ok(None) => {}
                Err(why) => w.key.note = Some(why),
            }
            after_source_change(s);
        }
        Msg::KeyForgotten(done) => {
            if let Err(why) = done {
                s.notice = crate::tr!(
                    "The key couldn't be removed from the credential store: {}",
                    why
                );
            }
        }
    }
}

/// The id an action names, or the opened item's.
fn chosen(s: &App, id: &Option<String>) -> Result<String, String> {
    match id.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
        Some(id) => Ok(id.to_string()),
        None => s
            .workshop
            .selected
            .clone()
            .ok_or_else(|| "Open an item first".into()),
    }
}

/// Handles the Workshop actions for `App::run`.
pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    // The key is kept or forgotten from Settings too, which stays showing.
    let keyed = matches!(
        action,
        Action::WorkshopKeyKeep { .. } | Action::WorkshopKeyForget
    );
    if s.screen != Screen::Workshop && !keyed {
        s.show(Screen::Workshop);
        if !matches!(action, Action::WorkshopSearch { .. }) {
            wanted(s);
        }
    }
    match action {
        Action::WorkshopQuery { text } => {
            if s.workshop.query.text != *text {
                s.workshop.query = TextEdit::new(text.as_str());
            }
            Ok(String::new())
        }
        Action::WorkshopBookmark => {
            let w = &s.workshop;
            let text = w.query.text.trim();
            if text.is_empty() || text.len() > 1024 {
                return Err(crate::language::tr("Enter a shorter, nonempty search").into());
            }
            let item = Bookmark {
                text: text.to_owned(),
                picked: w.asked.picked.clone(),
                sort: w.sort_id().into(),
                collections: w.asked.collections,
                hide_installed: s.settings.prefs.workshop_hide_installed,
            };
            let saved = &mut s.settings.prefs.workshop_searches;
            if saved.contains(&item) {
                return Ok(crate::language::tr("Search already saved").into());
            }
            if saved.len() >= 12 {
                return Err(crate::language::tr("Remove a saved search first").into());
            }
            saved.insert(0, item);
            s.settings.changed();
            Ok(crate::language::tr("Search saved").into())
        }
        Action::WorkshopForget { at } | Action::WorkshopRecall { at } => {
            let saved = &mut s.settings.prefs.workshop_searches;
            let item = saved
                .get(*at)
                .cloned()
                .ok_or_else(|| crate::language::tr("Saved search unavailable"))?;
            if matches!(action, Action::WorkshopForget { .. }) {
                saved.remove(*at);
                s.settings.changed();
                return Ok(String::new());
            }
            s.workshop.asked.picked = item.picked;
            s.workshop.asked.collections = item.collections;
            s.workshop.wanted_sort = item.sort;
            s.settings.prefs.workshop_hide_installed = item.hide_installed;
            s.settings.changed();
            run(
                s,
                &Action::WorkshopSearch {
                    text: Some(item.text),
                },
            )
        }
        Action::WorkshopSearch { text } => {
            if let Some(text) = text
                && s.workshop.query.text != *text
            {
                s.workshop.query = TextEdit::new(text.as_str());
            }
            s.workshop.asked.text = s.workshop.query.text.trim().to_string();
            s.workshop.notice = None;
            if s.workshop.selected.is_some() && text.is_some() {
                s.workshop.selected = None;
                s.workshop.shown = None;
                s.workshop.description_expanded = false;
                s.workshop.details_generation += 1;
                s.workshop.opening = false;
            }
            search(s, 0, false)
        }
        Action::WorkshopSort { sort } => {
            // Preserve the original action id for all-time popularity without search words.
            let sort = if sort == "relevance" && !s.workshop.words() && s.workshop.key_mode() {
                "popular-all"
            } else {
                sort.as_str()
            };
            let offers = s.workshop.sort_offers();
            let offer =
                offers.iter().find(|o| o.id == sort).ok_or_else(|| {
                    match facets::sort_of(sort) {
                        Some(_) => crate::tr!("This source can't sort by {}", sort),
                        None => crate::tr!(
                            "No sort is called {}: {}",
                            format!("{sort:?}"),
                            facets::sort_ids().join(", ")
                        ),
                    }
                })?;
            s.workshop.wanted_sort = offer.id.to_string();
            s.workshop.search_rows = 0;
            let label = offer.label;
            search(s, 0, false).map(|_| crate::tr!("Sorted by {}", crate::language::tr(label)))
        }
        Action::WorkshopTag { tag, include } => {
            s.workshop.asked.picked.tag(tag, *include);
            search(s, 0, false)
        }
        Action::WorkshopDlc { app, include } => {
            s.workshop.asked.picked.dlc(app, *include);
            search(s, 0, false)
        }
        Action::WorkshopClear { chip } => {
            match chip {
                Some(chip) => {
                    if !s.workshop.asked.picked.clear(chip) {
                        return Err(crate::tr!("No filter {} is in use", format!("{chip:?}")));
                    }
                }
                None => {
                    if s.workshop.asked.picked == Picked::default() {
                        return Err(crate::language::tr("No filter is in use").into());
                    }
                    s.workshop.asked.picked = Picked::default();
                }
            }
            search(s, 0, false)
        }
        Action::WorkshopSwitch { switch, on } => {
            let w = &mut s.workshop;
            let flip = |now: bool| on.unwrap_or(!now);
            match switch {
                Switch::HideInstalled => {
                    s.settings.prefs.workshop_hide_installed =
                        flip(s.settings.prefs.workshop_hide_installed);
                    s.settings.changed();
                    return Ok(String::new());
                }
                Switch::Dense => {
                    w.dense = flip(w.dense);
                    return Ok(String::new());
                }
                Switch::HideUnowned => {
                    w.asked.picked.hide_unowned = flip(w.asked.picked.hide_unowned)
                }
                Switch::ShowIncompatible => {
                    w.asked.picked.show_incompatible = flip(w.asked.picked.show_incompatible)
                }
                Switch::Collections => {
                    if !w.key_mode() {
                        return Err(crate::language::tr(
                            "Collections are searched with a Steam key",
                        )
                        .into());
                    }
                    w.asked.collections = flip(w.asked.collections);
                }
                Switch::Mature => {
                    let mature = flip(s.settings.prefs.show_mature);
                    s.settings.prefs.show_mature = mature;
                    s.settings.changed();
                    // The key's source asks Steam with the choice built in.
                    if s.workshop.keyed.is_some() && !s.workshop.is_made_up() {
                        s.workshop.keyed = None;
                        read_key(s);
                    }
                    return Ok(match mature {
                        true => crate::language::tr("Steam's adult content is shown").into(),
                        false => crate::language::tr("Steam's adult content is left out").into(),
                    });
                }
            }
            search(s, 0, false)
        }
        Action::WorkshopMore => {
            let w = &s.workshop;
            if !w.can_load_more() {
                return Err(crate::language::tr("There are no more results").into());
            }
            let at = w.reached;
            search(s, at, true)
        }
        Action::WorkshopDescription { expanded } => {
            let w = &mut s.workshop;
            if !w
                .shown
                .as_ref()
                .is_some_and(|sh| sh.description_preview().is_some())
            {
                return Err(crate::language::tr("There is no longer description to show").into());
            }
            w.description_expanded = expanded.unwrap_or(!w.description_expanded);
            Ok(String::new())
        }
        Action::WorkshopSelect { id } => match id.as_deref().map(str::trim) {
            None | Some("") => {
                let w = &mut s.workshop;
                w.selected = None;
                w.shown = None;
                w.description_expanded = false;
                w.details_generation += 1;
                w.hero = None;
                w.shots.clear();
                w.shot_urls.clear();
                w.opening = false;
                Ok(crate::language::tr("Closed the details").into())
            }
            Some(id) => select(s, id.to_string()),
        },
        Action::WorkshopRelated { which, id } => {
            let id = chosen(s, id)?;
            related(s, *which, id)
        }
        Action::WorkshopBack => {
            if s.workshop.related.take().is_none() {
                return Err(crate::language::tr("The search's results are showing already").into());
            }
            search(s, 0, false)
        }
        Action::WorkshopAdd {
            id,
            with_requirements,
        } => {
            let id = chosen(s, id)?;
            add(s, id, *with_requirements)
        }
        Action::WorkshopSaveList { id } => {
            let id = chosen(s, id)?;
            save_collection_list(s, &id)
        }
        Action::WorkshopWatch { id } => {
            let id = chosen(s, id)?;
            if !rimstack_core::rimworld::workshop::is_id(&id) {
                return Err(crate::language::tr("Choose a Workshop mod to watch").into());
            }
            let watched = &mut s.settings.prefs.workshop_watched;
            let notice = if watched.remove(&id).is_some() {
                crate::language::tr("Stopped watching this mod")
            } else {
                let updated = s
                    .workshop
                    .shown
                    .as_ref()
                    .filter(|item| item.id == id)
                    .map_or(0, |item| item.updated);
                watched.insert(id, updated);
                crate::language::tr("Watching this mod for updates")
            };
            s.settings.changed();
            Ok(notice.into())
        }
        Action::WorkshopOpenPage { id, change_notes } => {
            let id = chosen(s, id)?;
            if !rimstack_core::rimworld::workshop::is_id(&id) {
                return Err(crate::language::tr("Choose a valid Workshop item").into());
            }
            let url = match change_notes {
                true => {
                    format!("https://steamcommunity.com/sharedfiles/filedetails/changelog/{id}")
                }
                false => s.workshop_url(&id),
            };
            s.opening.push(crate::info::Opening::Page(url));
            Ok(match change_notes {
                true => crate::language::tr("Opened the change notes on Steam").into(),
                false => crate::language::tr("Opened the Workshop page").into(),
            })
        }
        Action::WorkshopFilters { open } => {
            s.workshop.filters_open = *open;
            Ok(match open {
                true => crate::language::tr("Filters shown").into(),
                false => crate::language::tr("Filters hidden").into(),
            })
        }
        Action::WorkshopDatabaseDownload => download_database(s),
        Action::WorkshopKeyKeep { key } => {
            let typed = match key {
                Some(Secret(k)) => k.clone(),
                None => s.workshop.key_input.text.clone(),
            };
            keep_key(s, typed)
        }
        Action::WorkshopKeyForget => forget_key(s),
        _ => Err(crate::language::tr("Not a Workshop action").into()),
    }
}

/// The browser in `--describe`: never the key.
pub fn describe(s: &App) -> serde_json::Value {
    let w = &s.workshop;
    serde_json::json!({
        "origin": w.origin(),
        "query": w.query.text,
        "asked": w.asked.text,
        "sort": w.sort_id(),
        "sorts": w.sort_offers(),
        "picked": w.asked.picked,
        "collections": w.asked.collections,
        "searching": w.searching,
        "total": w.total,
        "more": w.more,
        "page_problem": w.page_problem,
        "hide_installed": s.settings.prefs.workshop_hide_installed,
        "problem": w.problem,
        "notice": w.notice,
        "watched": s.settings.prefs.workshop_watched,
        "related": w.related.as_ref().map(|(which, id, name)| serde_json::json!({"which": which, "id": id, "name": name})),
        "rows": visible_rows(s).take(30).map(|(_, r)| serde_json::json!({
            "id": r.id, "title": r.title, "author": r.author, "standing": standing(s, &r.id),
        })).collect::<Vec<_>>(),
        "selected": w.selected,
        "shown": w.shown.as_ref().map(|sh| serde_json::json!({
            "id": sh.id, "title": sh.title, "loaded": sh.loaded, "requires": sh.requires.len(),
            "description_expanded": w.description_expanded,
            "facts": sh.facts().collect::<Vec<_>>(), "problem": sh.problem, "standing": standing(s, &sh.id),
        })),
        "database": {
            "reading": w.reading, "downloading": w.downloading, "problem": w.database_problem,
            "items": w.database.as_ref().map(|d| d.items),
            "from_rimstack": w.database.as_ref().map(|d| d.from_rimstack),
        },
        "key": w.key,
        "key_status": key_status(s),
        "show_mature": s.settings.prefs.show_mature,
    })
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    #[test]
    fn bookmarks_round_trip_without_storing_credentials() {
        let mut s = App::demo();
        s.apply(&Action::WorkshopQuery {
            text: "storage".into(),
        })
        .unwrap();
        s.workshop.asked.picked.hide_unowned = true;
        for _ in 0..2 {
            s.apply(&Action::WorkshopBookmark).unwrap();
        }
        assert_eq!(s.settings.prefs.workshop_searches.len(), 1);
        let json = serde_json::to_string(&s.settings.prefs.workshop_searches).unwrap();
        s.settings.prefs.workshop_searches = serde_json::from_str(&json).unwrap();
        s.workshop.asked.picked.hide_unowned = false;
        s.apply(&Action::WorkshopRecall { at: 0 }).unwrap();
        assert!(s.workshop.asked.picked.hide_unowned);
        assert_eq!(s.workshop.asked.text, "storage");
        s.apply(&Action::WorkshopForget { at: 0 }).unwrap();
        assert!(s.apply(&Action::WorkshopRecall { at: 0 }).is_err());
    }
    #[test]
    fn queue_preview_matches_the_action_and_refreshes_without_activating() {
        let mut s = App::demo();
        s.apply(&Action::Screen {
            screen: Screen::Workshop,
        })
        .unwrap();
        s.apply(&Action::WorkshopSelect {
            id: Some("3100000002".into()),
        })
        .unwrap();
        let before = s.mods.list(crate::model::Side::Active).to_vec();
        let plan = preview(&s, s.workshop.shown.as_ref().unwrap());
        assert_eq!((plan.downloads, plan.unknown), (2, 1));
        drop(plan);
        s.apply(&Action::WorkshopAdd {
            id: None,
            with_requirements: true,
        })
        .unwrap();
        assert_eq!(s.downloads.entries.len(), 2);
        assert_eq!(preview(&s, s.workshop.shown.as_ref().unwrap()).downloads, 0);
        assert_eq!(s.mods.list(crate::model::Side::Active), before);
    }
    #[test]
    fn an_exact_copy_and_an_active_variant_are_separate() {
        let mut s = App::demo();
        let uid = *s
            .mods
            .list(Side::Inactive)
            .iter()
            .find(|&&uid| s.mods.get(uid).unwrap().workshop)
            .unwrap();
        let other = s.mods.list(Side::Active)[0];
        s.mods.set_id(uid, "author.mod_steam");
        s.mods.set_id(other, "Author.Mod");
        let item = crate::unsubscribe::workshop_id(&s, uid).unwrap();
        assert_eq!(copies(&s, &item, None), (Some(uid), vec![other]));
    }
    #[test]
    fn shared_package_id_alone_never_enables_activation() {
        let mut s = App::demo();
        let uid = s.mods.list(crate::model::Side::Inactive)[0];
        s.mods.set_id(uid, "Author.Mod_steam");
        assert_eq!(
            copies(&s, "3100000002", Some("author.mod")),
            (None, vec![uid])
        );
        assert_eq!(copies(&s, "3100000002", Some("")), (None, vec![]));
    }
}
