//! Updates waiting upstream: Steam asked when each installed Workshop mod, each copy SteamCMD put
//! in the game's Mods folder and each watched Workshop item was last updated, and Git asked how
//! far each checkout in the Mods folder is behind its remote. RimStack's `check_updates`,
//! `checkouts_asked` and `updates_of`, on `rimstack-core`'s `kept::updates` and
//! `sources::downloads`.
//!
//! - The network is used only when the player asks: the Downloads screen's Check for updates, or
//!   the checks by themselves they turned on in Settings (`Prefs::mod_checks`), every
//!   `Prefs::mod_check_minutes`, from `App::poll` whichever screen shows.
//! - A check runs on a thread that wakes the window and is landed in `poll`. What it found is
//!   kept in `<data>/RimHub/updates.json` (RimStack's `LastCheck`), read back on a thread at the
//!   next start so the last answer shows before the next check.
//! - Updating goes through the Downloads queue (`Entry::update`), its reviewed paths: a
//!   checkout is pulled fast-forward only, a SteamCMD copy is downloaded again and swapped in,
//!   Steam is asked to download its own copy, and a watched item not installed is downloaded.
//! - Made-up mods get made-up answers, in place; an installed game headless gets none, so tests
//!   and `--snap` never reach Steam or Git's remotes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use rimstack_core::base::translate::named;
use rimstack_core::kept::copies::Copies;
use rimstack_core::kept::updates::{self, LastCheck, Remote as Said};
use rimstack_core::mods::library::{Library, ModId};
use rimstack_core::rimworld::workshop::{self, Details, Version};
use rimstack_core::sources::downloads::{self, OnDisk, Origin};
use rimstack_core::sources::{git, rimsort_steamcmd};
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::downloads::Kind;
use crate::language::{put, tr};
use crate::model::Side;
use crate::{tr, tr_n};

/// The minutes a player may choose between two checks by themselves (RimStack's `UPDATE_EVERY`).
pub const EVERY: [u64; 6] = [1, 5, 10, 15, 30, 60];
/// The first check by itself waits this long after start, so start-up isn't slowed.
pub(crate) const FIRST_WAIT: Duration = Duration::from_secs(20);
/// Git is asked about at most this many checkouts in one check, a few at a time.
const MOST_CHECKOUTS: usize = 200;
const GIT_AT_ONCE: usize = 4;

/// Where RimHub keeps what it found and what SteamCMD downloaded: `<data>/RimHub`.
pub fn data_dir() -> Option<PathBuf> {
    crate::lists::default_dirs()
        .0
        .and_then(|lists| Some(lists.parent()?.to_path_buf()))
}

/// The one place a check reaches the network.
pub trait Ask: Send + Sync {
    /// Blocks: Steam's details of Workshop ids. Ids it doesn't know are left out.
    fn details(&self, ids: &[String]) -> Result<Vec<Details>, String>;
    /// Blocks: `details`, keeping what was answered when only a part of the asking failed.
    fn details_partly(&self, ids: &[String]) -> Answer {
        match self.details(ids) {
            Ok(found) => Answer {
                found,
                ..Answer::default()
            },
            Err(why) => Answer {
                unasked: ids.to_vec(),
                problem: Some(why),
                ..Answer::default()
            },
        }
    }
    fn hub_key(&self, _kept: bool) -> Option<rimstack_core::rimworld::steamapi::ApiKey> {
        None
    }
    /// Blocks: fetches the checkout's remote and counts the commits it's behind.
    fn behind(&self, checkout: &Path) -> Result<u64, String>;
}

/// What Steam said of the ids it was asked about.
#[derive(Default)]
pub struct Answer {
    pub found: Vec<Details>,
    /// Ids whose ask failed: nothing new is known of them.
    pub unasked: Vec<String>,
    pub problem: Option<String>,
}

/// Steam's Web API and the Git installed on the system.
pub struct Web;

impl Ask for Web {
    fn hub_key(&self, kept: bool) -> Option<rimstack_core::rimworld::steamapi::ApiKey> {
        crate::hub::details::key(kept)
    }

    fn details(&self, ids: &[String]) -> Result<Vec<Details>, String> {
        workshop::fetch_details(ids).map_err(|e| put(e.sentence()))
    }

    fn details_partly(&self, ids: &[String]) -> Answer {
        let mut all = Answer::default();
        for (batch, answer) in workshop::fetch_batches(ids) {
            match answer {
                Ok(found) => all.found.extend(found),
                Err(e) => {
                    all.unasked.extend_from_slice(batch);
                    all.problem = Some(put(e.sentence()));
                }
            }
        }
        all
    }

    fn behind(&self, checkout: &Path) -> Result<u64, String> {
        behind_by_git(checkout)
    }
}

/// Git's answer, with a sentence a player can act on when Git isn't there at all.
pub fn behind_by_git(checkout: &Path) -> Result<u64, String> {
    git::behind(checkout)
        .map(|n| n as u64)
        .map_err(|e| match git::installed() {
            None => NO_GIT.into(),
            Some(_) => format!("{UNREACHABLE}{}", put(e.sentence())),
        })
}

// A Git problem is kept as a code, not a sentence, so it reads in the language chosen when it's
// shown rather than the one in use when the check ran. A saved sentence from before (no code)
// is shown as it was written.
const NO_GIT: &str = "git:missing";
const UNREACHABLE: &str = "git:unreachable:";

/// A kept problem as a sentence in the current language.
pub fn problem_said(kept: &str) -> String {
    if kept == NO_GIT {
        tr("Git isn't installed, so Git mods can't be checked for updates").into()
    } else if let Some(detail) = kept.strip_prefix(UNREACHABLE) {
        tr!("Git couldn't reach the remote: {}", detail)
    } else {
        kept.into()
    }
}

/// How an update would come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// A Git checkout in the game's Mods folder, behind its remote.
    Git,
    /// A copy RimHub (or RimStack) downloaded with SteamCMD.
    SteamCmd,
    /// A copy RimSort's SteamCMD downloaded, known by its record.
    Linked,
    /// Steam's own Workshop folder: Steam updates it, and can be asked to now.
    Steam,
    /// A watched Workshop item that isn't installed, updated since it was last seen.
    Watched,
}

impl Via {
    pub fn label(self) -> &'static str {
        match self {
            Via::Git => named("Git"),
            Via::SteamCmd | Via::Linked => named("SteamCMD"),
            Via::Steam => named("Workshop"),
            Via::Watched => named("Watched"),
        }
    }

    /// The list it's in on the Updates screen; a watched item that isn't installed has none.
    pub fn group(self) -> Option<Group> {
        match self {
            Via::Git => Some(Group::Git),
            Via::SteamCmd | Via::Linked => Some(Group::SteamCmd),
            Via::Steam => Some(Group::Steam),
            Via::Watched => None,
        }
    }

    /// What its button does.
    pub fn verb(self) -> &'static str {
        match self {
            Via::Git => named("Pull"),
            Via::SteamCmd | Via::Linked => named("Re-download"),
            Via::Steam => named("Update"),
            Via::Watched => named("Download"),
        }
    }
}

/// The ways an installed mod is updated, each a list on the Updates screen with its own Update
/// all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Steam,
    SteamCmd,
    Git,
}

/// The parts of the Updates screen that fold, by the name an action gives.
pub const FOLDS: [&str; 3] = ["steam-inactive", "steamcmd-inactive", "git"];

/// One mod with a newer version upstream.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Available {
    pub via: Via,
    /// The Workshop id, or the checkout's folder.
    pub id: String,
    /// The installed mod; `None` for a watched item that isn't installed.
    #[serde(skip)]
    pub mod_id: Option<ModId>,
    pub name: String,
    pub active: bool,
    /// Commits behind, for a checkout.
    pub behind: u64,
    /// Seconds since 1970 when the copy on disk and the newest were published (Workshop only).
    pub have: u64,
    pub now: u64,
}

/// A checkout Git couldn't be asked about.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unchecked {
    #[serde(skip)]
    pub mod_id: Option<ModId>,
    pub name: String,
    pub problem: String,
}

/// A copy the check names without an update: its version isn't known, or Steam doesn't say.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Listed {
    /// The Workshop id.
    pub id: String,
    #[serde(skip)]
    pub mod_id: Option<ModId>,
    pub name: String,
    pub active: bool,
}

/// A Git checkout in the Mods folder and what Git said of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Checkout {
    /// The checkout's folder.
    pub id: String,
    #[serde(skip)]
    pub mod_id: Option<ModId>,
    pub name: String,
    pub active: bool,
    /// Commits behind its remote; `None` when Git hasn't been asked or couldn't be.
    pub behind: Option<u64>,
    pub problem: Option<String>,
    /// Why the last pull didn't go through, kept until one does or a check finds it current.
    pub refused: Option<String>,
}

/// What the last check found.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    /// Seconds since 1970 when Steam last answered.
    pub checked: Option<u64>,
    pub available: Vec<Available>,
    pub unchecked: Vec<Unchecked>,
    /// Checkouts asked of Git.
    pub checkouts: usize,
    /// Copies in the Mods folder whose version isn't known (put there by hand or another tool).
    pub untracked: usize,
    /// Those copies, to show; and the ones Steam doesn't answer for (unlisted by their authors).
    pub unknown: Vec<Listed>,
    pub unlisted: Vec<Listed>,
    /// Every checkout in the Mods folder.
    pub git: Vec<Checkout>,
    /// Why Steam wasn't answered this time; the last answer still shows.
    pub problem: Option<String>,
}

/// What the check thread sends back.
struct Checked {
    report: Report,
    /// Each watched item Steam answered for: id, title, last update, and whether it's installed.
    watched: Vec<(String, String, u64, bool)>,
    /// The watched items as they were when the check began.
    before: BTreeMap<String, u64>,
    asked: bool,
    steam: crate::hub::steam::Upstream,
    copies: HashMap<String, u64>,
    git: BTreeSet<String>,
}

#[derive(Default)]
pub struct Remote {
    /// `<data>/RimHub`, for an installed game in the window (or a test's temp folder).
    pub dir: Option<PathBuf>,
    /// `None` where checks can't run: an installed game headless.
    pub ask: Option<Arc<dyn Ask>>,
    pending: Option<Receiver<Checked>>,
    /// The kept answer was read back (or there was none to read).
    restored: bool,
    /// When the next check by itself is due; worked out again when the choice changes.
    pub next_at: Option<Instant>,
    pub report: Report,
    /// Workshop ids Steam was asked to download an update of this run, shown "Sent to Steam"
    /// until a check finds them current.
    pub asked: BTreeSet<String>,
    /// The folds the player opened (`FOLDS`).
    pub open: BTreeSet<String>,
    /// A Git pull being taken back, on a thread.
    pub(super) taking: Option<Receiver<super::applied::Taken>>,
}

impl Remote {
    pub fn checking(&self) -> bool {
        self.pending.is_some()
    }

    /// Mods with an update waiting.
    pub fn count(&self) -> usize {
        self.report.available.len()
    }
}

pub fn attach(app: &mut App, headless: bool) {
    let remote = &mut app.mod_updates.remote;
    *remote = Remote::default();
    if app.game.is_some() && !headless {
        remote.dir = data_dir();
        remote.ask = Some(Arc::new(Web));
    }
    // Made-up mods are answered in place; headless with a game nothing is asked or read.
    remote.restored = remote.dir.is_none();
}

/// The installed mod of each `uid` in the lists, and back.
pub fn installed(app: &App) -> HashMap<ModId, (u32, bool)> {
    Side::ALL
        .into_iter()
        .flat_map(|side| {
            app.mods.list(side).iter().filter_map(move |&uid| {
                let id = if app.game.is_none() {
                    ModId::new(uid, 0)
                } else {
                    app.mods.get(uid)?.installed?
                };
                Some((id, (uid, side == Side::Active)))
            })
        })
        .collect()
}

/// A row as shown: with its `uid` in this run's lists, where it's installed.
pub struct Shown<'a> {
    pub uid: Option<u32>,
    pub active: bool,
    pub row: &'a Available,
}

impl Shown<'_> {
    /// What the row is named by in actions and keys: `#uid`, or a watched item's Workshop id.
    pub fn name(&self) -> String {
        match self.uid {
            Some(uid) => format!("#{uid}"),
            None => self.row.id.clone(),
        }
    }
}

/// The updates waiting, active mods first, each mod as the lists have it now.
pub fn shown(app: &App) -> Vec<Shown<'_>> {
    let installed = installed(app);
    let mut rows: Vec<Shown> = app
        .mod_updates
        .remote
        .report
        .available
        .iter()
        .filter_map(|row| {
            let (uid, active) = match row.mod_id {
                Some(id) => {
                    let &(uid, active) = installed.get(&id)?;
                    (Some(uid), active)
                }
                None => (None, false),
            };
            Some(Shown { uid, active, row })
        })
        .collect();
    rows.sort_by(|a, b| {
        let key = |r: &Shown| {
            (
                !r.active,
                r.row.via == Via::Watched,
                r.row.name.to_lowercase(),
            )
        };
        key(a).cmp(&key(b))
    });
    rows
}

/// "Checked 5 minutes ago", or that it never was.
pub fn checked_said(app: &App) -> String {
    match app.mod_updates.remote.report.checked {
        Some(at) => tr!(
            "Checked {}",
            put(&rimstack_core::base::elapsed::ago(now().saturating_sub(at)))
        ),
        None => tr("Never checked").into(),
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::ModUpdatesCheck => check(app),
        Action::ModUpdatesAuto { on } => {
            let prefs = &mut app.settings.prefs;
            if prefs.mod_checks != *on {
                prefs.mod_checks = *on;
                app.settings.changed();
            }
            app.mod_updates.remote.next_at = None;
            Ok(if *on {
                tr!(
                    "Mods are checked for updates every {} minutes",
                    app.settings.prefs.mod_check_minutes
                )
            } else {
                tr("Mods are checked for updates only when you ask").into()
            })
        }
        Action::ModUpdatesEvery { minutes } => {
            if !EVERY.contains(minutes) {
                return Err(tr!(
                    "Choose one of {} minutes",
                    EVERY.map(|m| m.to_string()).join(", ")
                ));
            }
            if app.settings.prefs.mod_check_minutes != *minutes {
                app.settings.prefs.mod_check_minutes = *minutes;
                app.settings.changed();
            }
            app.mod_updates.remote.next_at = None;
            Ok(tr!("Mods are checked every {} minutes", minutes))
        }
        Action::ModUpdate { name } => {
            let row = find(app, name)?;
            let title = row.name.clone();
            queue(app, &row)?;
            crate::downloads::start_queue(app)?;
            Ok(tr!("Updating {}", title))
        }
        Action::ModUpdateAll => {
            let rows: Vec<Available> = shown(app)
                .into_iter()
                .filter(|s| s.row.via != Via::Watched)
                .map(|s| s.row.clone())
                .collect();
            if rows.is_empty() {
                return Err(tr("No installed mod has an update waiting").into());
            }
            let mut queued = 0;
            for row in &rows {
                if queue(app, row).is_ok() {
                    queued += 1;
                }
            }
            if queued == 0 {
                return Err(tr("Those updates are queued already").into());
            }
            crate::downloads::start_queue(app)?;
            Ok(tr_n!(queued, "Updating {} mod", "Updating {} mods"))
        }
        Action::ModUpdateGroup { group } => {
            let rows: Vec<Available> = shown(app)
                .into_iter()
                .filter(|s| s.row.via.group() == Some(*group))
                .map(|s| s.row.clone())
                .collect();
            if rows.is_empty() {
                return Err(tr("No mod in that list has an update waiting").into());
            }
            let queued = rows.iter().filter(|row| queue(app, row).is_ok()).count();
            if queued == 0 {
                return Err(tr("Those updates are queued already").into());
            }
            crate::downloads::start_queue(app)?;
            Ok(tr_n!(queued, "Updating {} mod", "Updating {} mods"))
        }
        Action::ModUpdatesTrack => {
            let rows = app.mod_updates.remote.report.unknown.clone();
            if rows.is_empty() {
                return Err(tr("Every copy's version is known").into());
            }
            let queued = rows
                .iter()
                .filter(|row| {
                    app.downloads
                        .queue_update(Kind::Item, &row.id, &row.name, false)
                })
                .count();
            if queued == 0 {
                return Err(tr("Those downloads are queued already").into());
            }
            crate::downloads::start_queue(app)?;
            Ok(tr_n!(
                queued,
                "Downloading {} mod again with SteamCMD",
                "Downloading {} mods again with SteamCMD"
            ))
        }
        Action::ModUpdatesFold { section } => {
            if !FOLDS.contains(&section.as_str()) {
                return Err(tr!("Choose one of {}", FOLDS.join(", ")));
            }
            let open = &mut app.mod_updates.remote.open;
            let now = open.insert(section.clone());
            if !now {
                open.remove(section);
            }
            Ok(match now {
                true => tr("Showing more of the list").into(),
                false => tr("Folded the list").into(),
            })
        }
        Action::ModUpdatesStartSteam => {
            app.opening
                .push(crate::info::Opening::Page("steam://open/main".into()));
            Ok(tr("Starting Steam. Press Update again once it's running").into())
        }
        Action::ModUpdatesShow { name } => {
            let uid = app
                .find(name)
                .ok_or_else(|| tr!("{} isn't among your mods", name))?;
            app.show(crate::layout::Screen::Mods);
            let side = app.mods.place(uid).map(|(side, _)| side);
            let panel = match side {
                Some(Side::Active) => crate::layout::Panel::Active,
                _ => crate::layout::Panel::Inactive,
            };
            app.run(&Action::Open { panel })?;
            app.run(&Action::Select {
                name: format!("#{uid}"),
            })
        }
        _ => unreachable!("only mod update actions reach the update check"),
    }
}

/// The row of this mod, if the last check found an update for it.
pub fn waiting_for(app: &App, uid: u32) -> bool {
    shown(app).iter().any(|s| s.uid == Some(uid))
}

/// Why the last update of this source didn't go through, when it didn't: from this run's queue,
/// or, for a checkout, as kept from an earlier one.
pub fn refused(app: &App, source: &str) -> Option<String> {
    use crate::downloads::State;
    let entry = app
        .downloads
        .entries
        .iter()
        .rev()
        .find(|e| e.update && e.source == source);
    match entry.map(|e| &e.state) {
        Some(State::Failed { why }) => Some(why.clone()),
        None | Some(State::Cancelled) => {
            let git = &app.mod_updates.remote.report.git;
            git.iter().find(|c| c.id == source)?.refused.clone()
        }
        _ => None,
    }
}

/// A pull was refused: kept in `updates.json`, so it's still said after a restart.
pub fn pull_refused(app: &mut App, source: &str, why: &str) {
    let git = &mut app.mod_updates.remote.report.git;
    if let Some(checkout) = git.iter_mut().find(|c| c.id == source) {
        checkout.refused = Some(why.to_owned());
    }
    let why = why.to_owned();
    keep_checkout(app, source, move |said| said.refused = Some(why));
}

/// One writer of `updates.json` at a time: each reads it, changes it and writes it back.
fn writing() -> std::sync::MutexGuard<'static, ()> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WRITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Changes what `updates.json` says of one checkout: on a thread with a window.
fn keep_checkout(app: &App, folder: &str, change: impl FnOnce(&mut Said) + Send + 'static) {
    let Some(dir) = app.mod_updates.remote.dir.clone() else {
        return;
    };
    let folder = folder.to_owned();
    let keep = move || {
        let _writing = writing();
        let file = dir.join("updates.json");
        let mut kept = LastCheck::read(&file);
        change(kept.checkouts.entry(folder).or_default());
        if let Err(why) = kept.write(&file) {
            eprintln!("rimhub: {why}");
        }
    };
    match app.waker {
        Some(_) => {
            std::thread::spawn(keep);
        }
        None => keep(),
    }
}

/// Steam was asked to update and couldn't be: it isn't running, as far as RimHub can tell.
pub fn steam_waits(app: &App) -> bool {
    shown(app)
        .iter()
        .any(|s| s.row.via == Via::Steam && refused(app, &s.row.id).is_some())
}

/// The row an action names: `#uid`, a mod's name or package ID, or a watched item's id.
fn find(app: &App, name: &str) -> Result<Available, String> {
    if let Some(row) = app
        .find(name)
        .and_then(|uid| crate::hub::git::available(app, uid))
    {
        return Ok(row);
    }
    let rows = shown(app);
    let by_id = rows.iter().find(|s| s.uid.is_none() && s.row.id == *name);
    let row = match by_id {
        Some(found) => Some(found),
        None => app
            .find(name)
            .and_then(|uid| rows.iter().find(|s| s.uid == Some(uid))),
    };
    row.map(|s| s.row.clone())
        .or_else(|| crate::hub::steam::update_available(app, app.find(name)?))
        .ok_or_else(|| tr!("{} has no update waiting", name))
}

/// Puts the update in the Downloads queue, through its usual paths.
fn queue(app: &mut App, row: &Available) -> Result<(), String> {
    let d = &mut app.downloads;
    let fresh = match row.via {
        Via::Watched => d.queue_workshop(&[(row.id.clone(), row.name.clone())], false) > 0,
        Via::Git => d.queue_update(Kind::Git, &row.id, &row.name, false),
        Via::SteamCmd | Via::Linked => d.queue_update(Kind::Item, &row.id, &row.name, false),
        Via::Steam => d.queue_update(Kind::Item, &row.id, &row.name, true),
    };
    if fresh {
        Ok(())
    } else {
        Err(tr!("{} is queued already", row.name))
    }
}

/// An update from the queue landed: it's written in the journal, its row goes (a Steam one stays,
/// "Sent to Steam", until a check finds the new version), and a pulled checkout is kept as
/// caught up.
pub fn updated(
    app: &mut App,
    kind: Kind,
    source: &str,
    title: &str,
    by_steam: bool,
    pulled: Option<crate::downloads::Pulled>,
) {
    let row = app
        .mod_updates
        .remote
        .report
        .available
        .iter()
        .find(|row| row.id == source)
        .cloned();
    if let Some(range) = &pulled {
        crate::hub::git::pulled(app, range);
    }
    super::applied::log(app, kind, title, by_steam, row.as_ref(), pulled);
    let remote = &mut app.mod_updates.remote;
    remote.report.unknown.retain(|n| n.id != source);
    if by_steam {
        remote.asked.insert(source.to_owned());
    } else {
        remote.report.available.retain(|row| row.id != source);
    }
    if kind != Kind::Git {
        return;
    }
    if let Some(checkout) = remote.report.git.iter_mut().find(|c| c.id == source) {
        checkout.behind = Some(0);
        checkout.refused = None;
    }
    keep_checkout(app, source, |said| {
        *said = Said {
            behind: Some(0),
            ..Said::default()
        };
    });
}

/// Starts a check now, or says why it can't.
fn check(app: &mut App) -> Result<String, String> {
    if app.mod_updates.remote.checking() {
        return Err(tr("Already checking for updates").into());
    }
    if app.game.is_none() {
        made_up(app);
        return Ok(summary(app));
    }
    if app.mod_updates.remote.ask.is_none() {
        return Err(tr(
            "Update checks run only in the window: headless runs never use the network",
        )
        .into());
    }
    start(app, true);
    Ok(match app.mod_updates.remote.checking() {
        true => tr("Checking for updates…").into(),
        // Landed in place (no window): what landing said.
        false => app.notice.clone(),
    })
}

fn summary(app: &App) -> String {
    let r = &app.mod_updates.remote.report;
    match (&r.problem, r.available.len()) {
        (Some(why), _) => tr!("Steam couldn't be asked about updates: {}", why),
        (None, 0) => tr("Every mod checked is up to date").into(),
        (None, n) => tr_n!(n, "{} mod has an update", "{} mods have an update"),
    }
}

/// Starts the thread: `asked` reaches the network, otherwise the kept answer is only read back.
fn start(app: &mut App, asked: bool) {
    let Some(game) = &app.game else { return };
    let Some(dir) = app.mod_updates.remote.dir.clone() else {
        return;
    };
    let ask = if asked {
        let Some(ask) = app.mod_updates.remote.ask.clone() else {
            return;
        };
        Some(ask)
    } else {
        None
    };
    let active: HashSet<ModId> = app
        .mods
        .list(Side::Active)
        .iter()
        .filter_map(|&uid| app.mods.get(uid)?.installed)
        .collect();
    let job = Job {
        library: game.library.clone(),
        active,
        dir,
        steam_record: game.paths.steam_record(),
        local: game.paths.local_mods(),
        rimsort: data_dir().and_then(|own| crate::community::rimsort_dir(&own)),
        watched: app.settings.prefs.workshop_watched.clone(),
        ask,
        hub_ids: if app.settings.prefs.mod_checks {
            crate::hub::steam::eligible_ids(app)
        } else {
            HashSet::new()
        },
        keep_key: app.settings.prefs.steam_key_kept,
    };
    let (tx, rx) = mpsc::channel();
    app.mod_updates.remote.pending = Some(rx);
    match app.waker.clone() {
        Some(wake) => {
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                let _ = tx.send(job.run());
                wake();
            });
        }
        None => {
            let _ = tx.send(job.run());
            land(app);
        }
    }
}

struct Job {
    library: Library,
    active: HashSet<ModId>,
    dir: PathBuf,
    steam_record: Option<PathBuf>,
    local: Option<PathBuf>,
    rimsort: Option<PathBuf>,
    watched: BTreeMap<String, u64>,
    ask: Option<Arc<dyn Ask>>,
    hub_ids: HashSet<String>,
    keep_key: bool,
}

impl Job {
    fn run(self) -> Checked {
        let file = self.dir.join("updates.json");
        let mut kept = LastCheck::read(&file);
        let record = self
            .steam_record
            .as_deref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .unwrap_or_default();
        let copies = Copies::read(&self.dir.join("steamcmd-copies.json"));
        let known = self.copies_known(&copies);
        let ids: BTreeSet<String> = self
            .library
            .workshop_mods()
            .into_keys()
            .filter(|id| workshop::is_id(id))
            .map(str::to_owned)
            .chain(copy_ids(&self.library))
            .collect();
        let mut watched = Vec::new();
        let mut problem = None;
        let mut times = BTreeMap::new();
        let mut fallback = false;
        let mut git = BTreeSet::new();
        if let Some(ask) = &self.ask {
            let asked: BTreeSet<String> = ids
                .iter()
                .cloned()
                .chain(self.watched.keys().cloned())
                .collect();
            let asked: Vec<String> = asked.into_iter().collect();
            let keyed_ids: Vec<_> = asked
                .iter()
                .filter(|id| self.hub_ids.contains(*id))
                .cloned()
                .collect();
            let key = ask.hub_key(self.keep_key && !keyed_ids.is_empty());
            let answer = if asked.is_empty() {
                Answer::default()
            } else if let Some(key) = key {
                match crate::hub::details::keyed(&keyed_ids, &key) {
                    Ok(mut found) => {
                        let rest: Vec<_> = asked
                            .iter()
                            .filter(|id| !self.hub_ids.contains(*id))
                            .cloned()
                            .collect();
                        let mut answer = match rest.is_empty() {
                            true => Answer::default(),
                            false => ask.details_partly(&rest),
                        };
                        found.append(&mut answer.found);
                        Answer { found, ..answer }
                    }
                    Err(()) => {
                        fallback = true;
                        ask.details_partly(&asked)
                    }
                }
            } else {
                fallback = self.keep_key && !keyed_ids.is_empty();
                ask.details_partly(&asked)
            };
            let unasked: BTreeSet<&String> = answer.unasked.iter().collect();
            // Nothing answered at all leaves the last check as it was.
            if asked.iter().any(|id| !unasked.contains(id)) || asked.is_empty() {
                let (missed, ours): (Vec<String>, Vec<String>) =
                    ids.iter().cloned().partition(|id| unasked.contains(id));
                let mine: Vec<Details> = answer
                    .found
                    .iter()
                    .filter(|d| ids.contains(&d.id))
                    .cloned()
                    .collect();
                times.extend(
                    mine.iter()
                        .filter(|d| !d.banned && d.updated > 0)
                        .map(|d| (d.id.clone(), d.updated)),
                );
                kept.answered(&ours, &mine, &missed, now());
                watched = answer
                    .found
                    .into_iter()
                    .filter(|d| self.watched.contains_key(&d.id))
                    .map(|d| {
                        let installed = ids.contains(&d.id);
                        (d.id, d.title, d.updated, installed)
                    })
                    .collect();
            }
            problem = answer.problem;
            let said = self.checkouts_asked(ask.as_ref());
            git.extend(
                said.iter()
                    .filter(|(_, result)| result.behind.is_some())
                    .map(|(path, _)| path.clone()),
            );
            // Read again: a pull may have been refused, or have landed, while Git was asked.
            let _writing = writing();
            let before = std::mem::replace(&mut kept.checkouts, said);
            let since = LastCheck::read(&file).checkouts;
            // Not core's `keep_refusals`, which also drops one when the remote moves further on:
            // here a refusal stays until a pull goes through or the checkout is current.
            for (folder, now) in &mut kept.checkouts {
                if now.behind != Some(0) {
                    let then = since.get(folder).or_else(|| before.get(folder));
                    now.refused = then.and_then(|then| then.refused.clone());
                }
            }
            if let Err(why) = kept.write(&file) {
                eprintln!("rimhub: {why}");
            }
        }
        let mut report = self.report(&kept, &record, &known);
        let offline = problem.is_some();
        report.problem = problem;
        Checked {
            report,
            watched,
            before: self.watched,
            asked: self.ask.is_some(),
            steam: crate::hub::steam::Upstream {
                times,
                fallback,
                offline,
            },
            copies: known
                .into_iter()
                .map(|(id, (version, _))| (id, version.updated))
                .collect(),
            git,
        }
    }

    fn checkouts(&self) -> Vec<(ModId, &rimstack_core::mods::library::Installed)> {
        self.library
            .ids()
            .filter(|(_, m)| updates::asks_git(m.source, m.git, false))
            .take(MOST_CHECKOUTS)
            .collect()
    }

    /// Git asked about each checkout, a few at a time: each fetch waits on the network.
    fn checkouts_asked(&self, ask: &dyn Ask) -> BTreeMap<String, Said> {
        let folders: Vec<PathBuf> = self
            .checkouts()
            .iter()
            .map(|(_, m)| m.path.clone())
            .collect();
        let mut answers = BTreeMap::new();
        for batch in folders.chunks(GIT_AT_ONCE) {
            let said: Vec<(String, Said)> = std::thread::scope(|scope| {
                let asked: Vec<_> = batch
                    .iter()
                    .map(|folder| scope.spawn(move || (folder, ask.behind(folder))))
                    .collect();
                asked
                    .into_iter()
                    .filter_map(|h| h.join().ok())
                    .map(|(folder, answer)| {
                        let said = match answer {
                            Ok(n) => Said {
                                behind: Some(n),
                                ..Said::default()
                            },
                            Err(why) => Said {
                                problem: Some(why),
                                ..Said::default()
                            },
                        };
                        (folder.to_string_lossy().into_owned(), said)
                    })
                    .collect()
            });
            answers.extend(said);
        }
        answers
    }

    /// The copies whose version is known: RimHub's record first, then RimSort's for the rest.
    fn copies_known(&self, kept: &Copies) -> OnDisk {
        let copies: Vec<String> = copy_ids(&self.library).collect();
        let rimsort = match (&self.local, &self.rimsort) {
            (Some(local), Some(rimsort)) if copies.iter().any(|id| kept.get(id).is_none()) => {
                rimsort_steamcmd::versions(rimsort, local)
            }
            _ => HashMap::new(),
        };
        let known = |id: &str| match kept.get(id) {
            Some(copy) => Some((copy.have, Origin::SteamCmd)),
            None => Some((*rimsort.get(id)?, Origin::Linked)),
        };
        copies
            .into_iter()
            .filter_map(|id| {
                let found = known(&id)?;
                Some((id, found))
            })
            .collect()
    }

    fn report(&self, kept: &LastCheck, record: &str, known: &OnDisk) -> Report {
        let manifests = workshop::installed_manifests(record);
        let in_steam: OnDisk = workshop::installed_times(record)
            .into_iter()
            .map(|(id, updated)| {
                let manifest = manifests.get(&id).copied().unwrap_or(0);
                (id, (Version { manifest, updated }, Origin::Steam))
            })
            .collect();
        let (items, copies) = (
            downloads::items(&self.library, &self.active),
            downloads::copies(&self.library, &self.active),
        );
        let behind = downloads::behind(&[(&items, &in_steam), (&copies, known)], &kept.offered());
        let mut available: Vec<Available> = behind
            .into_iter()
            .map(|b| Available {
                via: match b.origin {
                    Origin::Steam => Via::Steam,
                    Origin::SteamCmd => Via::SteamCmd,
                    Origin::Linked => Via::Linked,
                },
                id: b.id,
                mod_id: Some(b.mod_id),
                name: b.name,
                active: b.active,
                behind: 0,
                have: b.have,
                now: b.now,
            })
            .collect();
        let mut unchecked = Vec::new();
        let mut git = Vec::new();
        let checkouts = self.checkouts();
        for (id, m) in &checkouts {
            let said = kept.checkouts.get(m.path.to_string_lossy().as_ref());
            let name = m.display_name().to_string();
            git.push(Checkout {
                id: m.path.to_string_lossy().into_owned(),
                mod_id: Some(*id),
                name: name.clone(),
                active: self.active.contains(id),
                behind: said.and_then(|said| said.behind),
                problem: said.and_then(|said| said.problem.clone()),
                refused: said.and_then(|said| said.refused.clone()),
            });
            let Some(said) = said else {
                continue;
            };
            if let Some(problem) = &said.problem {
                unchecked.push(Unchecked {
                    mod_id: Some(*id),
                    name,
                    problem: problem.clone(),
                });
            } else if let Some(n) = said.behind.filter(|&n| n > 0) {
                available.push(Available {
                    via: Via::Git,
                    id: m.path.to_string_lossy().into_owned(),
                    mod_id: Some(*id),
                    name,
                    active: self.active.contains(id),
                    behind: n,
                    have: 0,
                    now: 0,
                });
            }
        }
        let unknown = downloads::untracked(&copies, known, &kept.unanswered);
        Report {
            checked: kept.checked,
            available,
            unchecked,
            checkouts: checkouts.len(),
            untracked: unknown.len(),
            unknown: listed(&unknown),
            unlisted: listed(&downloads::unanswered([&items, &copies], &kept.unanswered)),
            git,
            problem: None,
        }
    }
}

fn listed(named: &[downloads::Named]) -> Vec<Listed> {
    named
        .iter()
        .map(|n| Listed {
            id: n.id.clone(),
            mod_id: Some(n.mod_id),
            name: n.name.clone(),
            active: n.active,
        })
        .collect()
}

/// The Workshop ids of the copies in the game's Mods folder.
fn copy_ids(library: &Library) -> impl Iterator<Item = String> + '_ {
    library
        .loadable()
        .filter(|(_, m)| downloads::is_copy(m))
        .map(|(_, m)| m.folder.clone())
}

/// Lands a finished check. True when anything changed on screen.
fn land(app: &mut App) -> bool {
    let Some(rx) = &app.mod_updates.remote.pending else {
        return false;
    };
    let checked = match rx.try_recv() {
        Ok(checked) => checked,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => {
            app.mod_updates.remote.pending = None;
            return true;
        }
    };
    app.hub.steam.installed_copies = checked.copies;
    app.hub.touch();
    let remote = &mut app.mod_updates.remote;
    remote.pending = None;
    remote.report = checked.report;
    let waiting: BTreeSet<&String> = remote.report.available.iter().map(|r| &r.id).collect();
    remote.asked.retain(|id| waiting.contains(id));
    if !checked.asked {
        return true;
    }
    // A watched item is told of once: its last-seen time moves up to Steam's. One not installed
    // stays listed until the next check, to download it from here.
    let watched = &mut app.settings.prefs.workshop_watched;
    let mut moved = false;
    let mut told = 0;
    for (id, title, updated, installed) in checked.watched {
        let Some(seen) = watched.get_mut(&id) else {
            continue;
        };
        if checked.before.get(&id) != Some(seen) || updated <= *seen {
            continue;
        }
        if *seen > 0 {
            told += 1;
            if !installed {
                remote.report.available.push(Available {
                    via: Via::Watched,
                    id: id.clone(),
                    mod_id: None,
                    name: title,
                    active: false,
                    behind: 0,
                    have: *seen,
                    now: updated,
                });
            }
        }
        *seen = updated;
        moved = true;
    }
    if moved {
        app.settings.changed();
    }
    app.notice = match told {
        0 => summary(app),
        n => tr_n!(
            n,
            "{} watched mod was updated on the Workshop",
            "{} watched mods were updated on the Workshop"
        ),
    };
    crate::hub::steam::after_check(app, checked.steam);
    crate::hub::git::after_check(app, &checked.git);
    true
}

/// Called from `App::poll`: reads the kept answer back once, starts a check by itself when one
/// is due, and lands what a check found.
pub fn poll(app: &mut App) -> bool {
    let changed = land(app) | super::applied::land(app);
    if app.waker.is_none() || app.mod_updates.remote.checking() {
        return changed;
    }
    if !app.mod_updates.remote.restored {
        app.mod_updates.remote.restored = true;
        start(app, false);
        return changed;
    }
    if !app.settings.prefs.mod_checks || app.mod_updates.remote.ask.is_none() {
        app.mod_updates.remote.next_at = None;
        return changed;
    }
    let every = Duration::from_secs(app.settings.prefs.mod_check_minutes.max(1) * 60);
    let remote = &mut app.mod_updates.remote;
    let at = *remote.next_at.get_or_insert_with(|| {
        // Due `every` after the last answer, but never in the first moments after start.
        let since = remote
            .report
            .checked
            .map_or(u64::MAX, |at| now().saturating_sub(at));
        let wait = every.saturating_sub(Duration::from_secs(since.min(u64::MAX / 2)));
        Instant::now() + wait.max(FIRST_WAIT)
    });
    if Instant::now() < at {
        return changed;
    }
    remote.next_at = Some(Instant::now() + every);
    start(app, true);
    true
}

/// Wakes the window when the next check by itself is due.
pub fn window_effects(app: &App, tx: &mut rune::Tx) -> bool {
    if let Some(at) = app
        .mod_updates
        .remote
        .next_at
        .filter(|_| app.settings.prefs.mod_checks)
    {
        tx.wake_after(at.saturating_duration_since(Instant::now()));
    }
    false
}

/// Made-up mods' made-up answers: the first active mod behind its Git remote, the next an
/// outdated SteamCMD copy, an inactive one updated on the Workshop, a watched item not
/// installed, and a checkout Git couldn't reach.
pub fn made_up(app: &mut App) {
    let active = app.mods.list(Side::Active).to_vec();
    let inactive = app.mods.list(Side::Inactive).to_vec();
    let name = |uid: u32| {
        app.mods
            .get(uid)
            .map_or_else(String::new, |m| m.name.clone())
    };
    let day = 86_400;
    let at = 1_760_086_400;
    let mut available = Vec::new();
    let mut unchecked = Vec::new();
    let mut add = |via, uid: u32, active, behind, id: String| {
        available.push(Available {
            via,
            id,
            mod_id: Some(ModId::new(uid, 0)),
            name: name(uid),
            active,
            behind,
            have: at - 9 * day,
            now: at - day,
        });
    };
    if let Some(&uid) = active.get(1) {
        add(Via::Git, uid, true, 3, format!("Mods/{}", name(uid)));
    }
    if let Some(&uid) = active.get(2) {
        add(Via::SteamCmd, uid, true, 0, "2009463077".into());
    }
    if let Some(&uid) = inactive.first() {
        add(Via::Steam, uid, false, 0, "2009463081".into());
    }
    if let Some(&uid) = active.first() {
        add(Via::Steam, uid, true, 0, "2009463075".into());
    }
    if let Some(&uid) = inactive.get(2) {
        add(Via::SteamCmd, uid, false, 0, "2009463090".into());
    }
    if let Some(&uid) = inactive.get(1) {
        unchecked.push(Unchecked {
            mod_id: Some(ModId::new(uid, 0)),
            name: name(uid),
            problem: format!("{UNREACHABLE}Could not resolve host: example.org"),
        });
    }
    available.push(Available {
        via: Via::Watched,
        id: "3100000002".into(),
        mod_id: None,
        name: "Salt Flats Biome".into(),
        active: false,
        behind: 0,
        have: at - 20 * day,
        now: at - 2 * day,
    });
    let listed = |uid: Option<&u32>, id: &str| {
        uid.map(|&uid| Listed {
            id: id.into(),
            mod_id: Some(ModId::new(uid, 0)),
            name: name(uid),
            active: active.contains(&uid),
        })
    };
    let unknown: Vec<Listed> = listed(active.get(3), "2009463101").into_iter().collect();
    let unlisted: Vec<Listed> = listed(inactive.get(3), "2009463102").into_iter().collect();
    let checkout = |uid: Option<&u32>, behind: Option<u64>, problem: Option<String>| {
        uid.map(|&uid| Checkout {
            id: format!("Mods/{}", name(uid)),
            mod_id: Some(ModId::new(uid, 0)),
            name: name(uid),
            active: active.contains(&uid),
            behind,
            problem,
            refused: None,
        })
    };
    let git: Vec<Checkout> = [
        checkout(active.get(1), Some(3), None),
        checkout(active.get(4), Some(0), None),
        checkout(
            inactive.get(1),
            None,
            unchecked.first().map(|u| u.problem.clone()),
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    app.mod_updates.remote.report = Report {
        checked: Some(now() - 5 * 60),
        available,
        unchecked,
        checkouts: git.len(),
        untracked: unknown.len(),
        unknown,
        unlisted,
        git,
        problem: None,
    };
}

/// The `downloads-updates` scene: made-up updates of each kind, waiting.
pub fn scene(app: &mut App) {
    made_up(app);
    app.show(crate::layout::Screen::Downloads);
    app.downloads.section = crate::downloads::Section::Updates;
}

/// The `downloads-updates-open` scene: the folds open, and Steam asked about its first update.
pub fn scene_open(app: &mut App) {
    scene(app);
    app.mod_updates
        .remote
        .open
        .extend(FOLDS.iter().map(|f| f.to_string()));
    if let Some(row) = app
        .mod_updates
        .remote
        .report
        .available
        .iter()
        .find(|r| r.via == Via::Steam && r.active)
    {
        let id = row.id.clone();
        app.mod_updates.remote.asked.insert(id);
    }
}

/// The `downloads-updates-steam` scene: Steam was asked, and wasn't running.
pub fn scene_steam(app: &mut App) {
    scene(app);
    let asked: Vec<(String, String)> = app
        .mod_updates
        .remote
        .report
        .available
        .iter()
        .filter(|r| r.via == Via::Steam)
        .map(|r| (r.id.clone(), r.name.clone()))
        .collect();
    for (id, name) in asked {
        app.downloads.made_up_failed(
            Kind::Item,
            &id,
            &name,
            true,
            &tr!(
                "Steam didn't start the update: {}",
                "Steam is not running, or does not own the game"
            ),
        );
    }
}

/// The `downloads-updates-cards` scene: what needs the player, a copy of unknown version, an
/// unlisted one and every checkout, with no update waiting.
pub fn scene_cards(app: &mut App) {
    scene(app);
    let git: Vec<(String, String)> = app
        .mod_updates
        .remote
        .report
        .available
        .iter()
        .filter(|r| r.via == Via::Git)
        .map(|r| (r.id.clone(), r.name.clone()))
        .collect();
    for (id, name) in git {
        app.downloads.made_up_failed(
            Kind::Git,
            &id,
            &name,
            false,
            "Not possible to fast-forward, aborting.",
        );
    }
    let remote = &mut app.mod_updates.remote;
    remote.report.available.retain(|r| r.via == Via::Git);
    remote.open.insert("git".into());
}

/// The `downloads-updates-listed` scene: unlisted copies and every checkout, nothing else.
pub fn scene_listed(app: &mut App) {
    scene(app);
    let remote = &mut app.mod_updates.remote;
    remote.report.available.clear();
    remote.report.unchecked.clear();
    remote.report.unknown.clear();
    remote.report.untracked = 0;
    remote.open.insert("git".into());
}

/// The `downloads-updates-checking` scene: a check under way, the last answer still showing.
pub fn scene_checking(app: &mut App) {
    made_up(app);
    let (tx, rx) = mpsc::channel::<Checked>();
    // Never answered: the snapshot is of the check still running.
    std::mem::forget(tx);
    app.mod_updates.remote.pending = Some(rx);
    app.show(crate::layout::Screen::Downloads);
    app.downloads.section = crate::downloads::Section::Updates;
}

/// `--describe`'s view of the update check.
pub fn describe(app: &App) -> serde_json::Value {
    let r = &app.mod_updates.remote;
    serde_json::json!({
        "checking": r.checking(),
        "by_themselves": app.settings.prefs.mod_checks,
        "every_minutes": app.settings.prefs.mod_check_minutes,
        "checked": r.report.checked,
        "problem": r.report.problem,
        "available": shown(app).iter().map(|s| serde_json::json!({
            "name": s.name(), "mod": s.row.name, "via": s.row.via, "active": s.active,
            "behind": s.row.behind, "have": s.row.have, "now": s.row.now,
        })).collect::<Vec<_>>(),
        "unchecked": r.report.unchecked,
        "untracked": r.report.untracked,
        "sent_to_steam": r.asked,
        "steam_waits": steam_waits(app),
        "open": r.open,
        "unknown": r.report.unknown,
        "unlisted": r.report.unlisted,
        "git": r.report.git,
    })
}

#[cfg(test)]
mod tests;
