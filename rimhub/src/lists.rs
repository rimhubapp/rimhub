//! Lists: load orders kept under a name, to come back to later or to share as text.
//!
//! A list is one JSON file (`{"name", "ids"}`) written by `rimstack_core::kept::lists`, exactly
//! as RimStack keeps its own, so the two apps read each other's lists.
//!
//! **Where they live.** RimHub keeps its lists in `<data>/RimHub/lists` (`brand::FOLDER`), where
//! `<data>` is the data root RimStack uses too (`paths::app_dirs`: `%LOCALAPPDATA%` on Windows,
//! `$XDG_DATA_HOME` or `~/.local/share` on Linux, `~/Library/Application Support` on macOS).
//! RimStack's lists, in `<data>/RimStack/lists`, are read as well and shown marked "RimStack".
//! RimHub writes only into its own folder, so a RimStack list can be loaded, copied and saved
//! again (which makes RimHub's own copy, shown in its place), but not renamed or deleted here.
//!
//! The lists on show are the truth while the app runs; the disk follows on a background thread
//! (see `Lists::write`). Headless runs and made-up mods keep lists for the run only.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rimstack_core::kept::lists as kept;
use rimstack_core::mods::list::Mod;
use rimstack_core::mods::list_file;
use rimstack_core::mods::share;
use rune::{TextEdit, Waker};
use serde::Serialize;

use crate::app::{Action, App};
use crate::model::Side;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    RimHub,
    /// Read from RimStack's folder; RimHub never writes there.
    RimStack,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Kept {
    pub name: String,
    pub ids: Vec<String>,
    pub from: Origin,
    /// The Workshop collection this list was saved from, so saving that collection again
    /// replaces it while another collection of the same name gets a numbered list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection: Option<String>,
}

/// Mods a list add is waiting on: the list and the entries that weren't installed when it ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PendingAdd {
    pub list: String,
    pub missing: Vec<String>,
    /// The active order the add produced: mods land only while it is still the load order.
    #[serde(skip)]
    pub order: Vec<u32>,
    /// Undo length before the first mod landed, so landings from one add undo together.
    #[serde(skip)]
    pub undo_base: Option<usize>,
}

/// A change for the disk, done in the order asked.
enum Job {
    Save {
        name: String,
        ids: Vec<String>,
        collection: Option<String>,
    },
    Delete {
        name: String,
    },
    Rename {
        from: String,
        to: String,
        ids: Vec<String>,
        collection: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    #[default]
    Saved,
    Transfer,
    History,
}

#[derive(Default)]
pub struct Lists {
    pub section: Section,
    /// RimHub's own folder; `None` keeps lists for this run only.
    pub own: Option<PathBuf>,
    /// RimStack's folder, read only.
    pub rimstack: Option<PathBuf>,
    /// By name, case-blind.
    pub kept: Vec<Kept>,
    /// The Lists panel's name field and import box (view state, like the mod filter).
    pub name: TextEdit,
    pub paste: TextEdit,
    pub import_name: TextEdit,
    /// The list last picked in the panel, which Rename renames.
    pub chosen: Option<String>,
    /// Package IDs the last loaded list names that aren't installed.
    pub missing: Vec<String>,
    /// Mods an "Add to load order" is waiting on to install, with the offer to queue them.
    pub pending_add: Option<PendingAdd>,
    /// The last list exported as text, waiting for the window to put it on the clipboard.
    pub exported: Option<String>,
    reading: Option<Receiver<Vec<Kept>>>,
    reading_file: Option<Receiver<FileRead>>,
    saving_file: Option<Receiver<Result<String, String>>>,
    writer: Option<Writer>,
}

type FileRead = Result<(String, Vec<String>), String>;

/// The writer thread's way in (jobs, each with its folder) and out (how each went).
type Writer = (Sender<(PathBuf, Job)>, Receiver<Result<(), String>>);

/// RimHub's own lists folder and RimStack's, under the system's data folder.
pub fn default_dirs() -> (Option<PathBuf>, Option<PathBuf>) {
    use rimstack_core::rimworld::paths;
    let env = &paths::from_environment;
    let home = paths::home(env);
    if home.as_os_str().is_empty() {
        return (None, None);
    }
    let (_, data) = paths::app_dirs(paths::Os::running(), &home, env);
    (
        Some(data.join(crate::brand::FOLDER).join("lists")),
        Some(data.join("RimStack").join("lists")),
    )
}

/// A list's file name, as `kept::lists` makes it: two names written alike share one file.
fn file_name(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn read_list_file(path: &Path) -> Result<(String, Vec<String>), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| crate::tr!("{} can't be read: {}", path.display(), e))?;
    let ids = list_file::read(&text).map_err(|e| e.to_string())?;
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .map_or_else(
            || crate::language::tr("Opened list").to_string(),
            String::from,
        );
    Ok((name, ids))
}

fn opened_said(name: &str, n: usize) -> String {
    crate::tr_count!(
        n,
        "Opened {} as a list ({} mod)",
        "Opened {} as a list ({} mods)",
        format!("{:?}", name),
        n
    )
}

fn saved_said(path: &str) -> String {
    crate::tr!("Saved the load order to {} as ModsConfig.xml", path)
}

/// A list file's name, ids and collection provenance, or `None` when it isn't a list file.
/// RimStack's reader ignores the extra `collection` field, so old lists still read without it.
fn read_saved(path: &Path) -> Option<(String, Vec<String>, Option<String>)> {
    let root: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let ids = root
        .get("ids")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    let collection = root
        .get("collection")
        .and_then(|v| v.as_str())
        .map(String::from);
    Some((root.get("name")?.as_str()?.to_string(), ids, collection))
}

/// Writes a list in the shared JSON shape, with RimHub's collection provenance when it has one.
fn write_list(
    dir: &Path,
    name: &str,
    ids: &[String],
    collection: Option<&str>,
) -> Result<(), String> {
    let Some(collection) = collection else {
        return kept::save(dir, name, ids).map_err(|e| e.to_string());
    };
    if name.trim().is_empty() {
        return Err(crate::language::tr("Give the list a name").into());
    }
    let path = dir.join(format!("{}.json", file_name(name)));
    if let Some((other, _, _)) = read_saved(&path).filter(|(kept, _, _)| kept != name.trim()) {
        return Err(crate::tr!(
            "The list {} already uses the same file name. Give this one another name.",
            format!("{other:?}")
        ));
    }
    let mut root = serde_json::json!({ "name": name.trim(), "ids": ids });
    root["collection"] = serde_json::Value::String(collection.into());
    rimstack_core::base::atomic_file::write(&path, root.to_string()).map_err(|e| e.to_string())
}

/// Blocks on the disk: RimHub's lists first, so a RimStack list of the same name gives way.
fn read_all(own: Option<PathBuf>, rimstack: Option<PathBuf>) -> Vec<Kept> {
    let mut found: Vec<Kept> = Vec::new();
    for (dir, from) in [(own, Origin::RimHub), (rimstack, Origin::RimStack)] {
        let Some(dir) = dir else { continue };
        for saved in kept::all(&dir) {
            let taken = found.iter().any(|k| same(&k.name, &saved.name));
            if let (false, Ok(ids)) = (taken, kept::load(&dir, &saved.name)) {
                let collection = (from == Origin::RimHub)
                    .then(|| dir.join(format!("{}.json", file_name(&saved.name))))
                    .and_then(|path| read_saved(&path))
                    .and_then(|(_, _, collection)| collection);
                found.push(Kept {
                    name: saved.name,
                    ids,
                    from,
                    collection,
                });
            }
        }
    }
    found.sort_by_key(|k| k.name.to_lowercase());
    found
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn run_job(dir: &std::path::Path, job: Job) -> Result<(), String> {
    let e = |e: rimstack_core::base::error::Error| e.to_string();
    match job {
        Job::Save {
            name,
            ids,
            collection,
        } => write_list(dir, &name, &ids, collection.as_deref()),
        Job::Delete { name } => kept::delete(dir, &name).map_err(e),
        Job::Rename {
            from,
            to,
            ids,
            collection,
        } => {
            // One file already: writing it again is the whole rename.
            if file_name(&from) == file_name(&to) {
                return write_list(dir, &to, &ids, collection.as_deref());
            }
            // Names that differ only in case may share a file (Windows, macOS): the old one goes
            // first, or deleting it would take the new one with it.
            if file_name(&from).to_lowercase() == file_name(&to).to_lowercase() {
                kept::delete(dir, &from).map_err(e)?;
                return write_list(dir, &to, &ids, collection.as_deref());
            }
            // Otherwise the new one is written before the old one goes, so a failure loses nothing.
            write_list(dir, &to, &ids, collection.as_deref())?;
            kept::delete(dir, &from).map_err(e)
        }
    }
}

impl Lists {
    pub fn at(own: Option<PathBuf>, rimstack: Option<PathBuf>) -> Lists {
        Lists {
            own,
            rimstack,
            ..Lists::default()
        }
    }

    pub fn find(&self, name: &str) -> Option<&Kept> {
        self.kept.iter().find(|k| same(&k.name, name))
    }

    /// `base`, numbered `base 2`, `base 3` and so on past any kept name or file name clash.
    pub fn free_name(&self, base: &str) -> String {
        let base = base.trim();
        let mut n = 1;
        loop {
            let name = match n {
                1 => base.to_string(),
                _ => format!("{base} {n}"),
            };
            let taken = self.find(&name).is_some()
                || self.kept.iter().any(|k| {
                    k.from == Origin::RimHub
                        && file_name(&k.name).to_lowercase() == file_name(&name).to_lowercase()
                });
            if !taken {
                return name;
            }
            n += 1;
        }
    }

    /// Reads both folders: off the window's thread when there is one, in place headless.
    pub fn read(&mut self, waker: Option<&Waker>) {
        if self.own.is_none() && self.rimstack.is_none() {
            return;
        }
        let (own, rimstack) = (self.own.clone(), self.rimstack.clone());
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                let locale = crate::language::current_locale();
                std::thread::spawn(move || {
                    crate::language::install(Some(locale));
                    let _ = tx.send(read_all(own, rimstack));
                    waker();
                });
                self.reading = Some(rx);
            }
            None => self.landed(read_all(own, rimstack)),
        }
    }

    /// Lists read from disk, keeping any kept this run that the read didn't see yet.
    fn landed(&mut self, mut read: Vec<Kept>) {
        for k in &self.kept {
            let on_disk = read
                .iter()
                .any(|r| r.from == Origin::RimHub && same(&r.name, &k.name));
            if k.from == Origin::RimHub && !on_disk {
                read.retain(|r| !same(&r.name, &k.name));
                read.push(k.clone());
            }
        }
        read.sort_by_key(|k| k.name.to_lowercase());
        self.kept = read;
    }

    /// Hands `job` to the one writer thread, which keeps the order jobs were asked in.
    fn write(&mut self, job: Job, waker: Option<&Waker>) -> Result<(), String> {
        let Some(dir) = self.own.clone() else {
            return Ok(());
        };
        let Some(waker) = waker else {
            return run_job(&dir, job);
        };
        if self.writer.is_none() {
            let (jobs, rx) = channel::<(PathBuf, Job)>();
            let (said, results) = channel();
            let waker = waker.clone();
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                while let Ok((dir, job)) = rx.recv() {
                    let _ = said.send(run_job(&dir, job));
                    waker();
                }
            });
            self.writer = Some((jobs, results));
        }
        if let Some((jobs, _)) = &self.writer {
            let _ = jobs.send((dir, job));
        }
        Ok(())
    }

    /// Lands a finished read and any failed write; `Some` says what the status bar should.
    pub fn poll(&mut self, waker: Option<&Waker>) -> (bool, Option<String>) {
        let mut changed = false;
        let mut said = None;
        if let Some(rx) = &self.reading
            && let Ok(read) = rx.try_recv()
        {
            self.reading = None;
            self.landed(read);
            changed = true;
        }
        if let Some(rx) = &self.reading_file
            && let Ok(result) = rx.try_recv()
        {
            self.reading_file = None;
            said = Some(match result {
                Ok((name, ids)) => {
                    let name = self.free_name(&name);
                    let n = ids.len();
                    match self.keep(&name, ids, waker) {
                        Ok(()) => opened_said(&name, n),
                        Err(why) => why,
                    }
                }
                Err(why) => crate::tr!("The list file couldn't be read: {}", why),
            });
            changed = true;
        }
        if let Some(rx) = &self.saving_file
            && let Ok(result) = rx.try_recv()
        {
            self.saving_file = None;
            said = Some(match result {
                Ok(path) => saved_said(&path),
                Err(why) => crate::tr!("The load order couldn't be saved: {}", why),
            });
            changed = true;
        }
        let mut failed = None;
        if let Some((_, results)) = &self.writer {
            while let Ok(result) = results.try_recv() {
                if let Err(why) = result {
                    failed = Some(crate::tr!("A list wasn't kept on disk: {}", why));
                }
            }
        }
        if failed.is_some() {
            // What's on show may be ahead of the disk: show the disk again.
            self.kept.clear();
            self.read(waker);
            changed = true;
        }
        (changed, said.or(failed))
    }

    /// Reads a load order file off the window's thread (in place headless) and keeps its list
    /// under the file's name.
    pub fn open_file(&mut self, path: &Path, waker: Option<&Waker>) -> Result<String, String> {
        if self.reading_file.is_some() {
            return Err(crate::language::tr("Already reading a list file").into());
        }
        let path = path.to_path_buf();
        let shown_path = path.display().to_string();
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                let locale = crate::language::current_locale();
                std::thread::spawn(move || {
                    crate::language::install(Some(locale));
                    let _ = tx.send(read_list_file(&path));
                    waker();
                });
                self.reading_file = Some(rx);
                Ok(crate::tr!("Reading {}…", shown_path))
            }
            None => {
                let (name, ids) = read_list_file(&path)?;
                let name = self.free_name(&name);
                let n = ids.len();
                self.keep(&name, ids, None)?;
                Ok(opened_said(&name, n))
            }
        }
    }

    /// Writes the current load order as `ModsConfig.xml` off the window's thread (in place
    /// headless). Never writes to the game's own `ModsConfig.xml`; headless runs also refuse an
    /// existing file unless `overwrite` is set.
    pub fn save_file(
        &mut self,
        path: &Path,
        game_version: &str,
        ids: &[String],
        waker: Option<&Waker>,
        overwrite: bool,
        game_config: Option<&Path>,
    ) -> Result<String, String> {
        if self.saving_file.is_some() {
            return Err(crate::language::tr("Already saving a list file").into());
        }
        let mut path = path.to_path_buf();
        if path.extension().is_none() {
            path.set_extension("xml");
        }
        // The game's file and RimHub's backup of it are written only through game::Saving.
        if game_config.is_some_and(|config| {
            same_path(&path, config) || same_path(&path, &crate::game::backup_of(config))
        }) {
            return Err(crate::language::tr("Use Save to write the game's load order").into());
        }
        let shown_path = path.display().to_string();
        let headless = waker.is_none() || rune::is_headless();
        if headless && path.exists() && !overwrite {
            return Err(crate::tr!(
                "{} already exists; pass overwrite to replace it",
                shown_path
            ));
        }
        let text = list_file::written_as_xml(game_version, ids);
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                let locale = crate::language::current_locale();
                std::thread::spawn(move || {
                    crate::language::install(Some(locale));
                    let result = rimstack_core::base::atomic_file::write(&path, text)
                        .map(|()| path.display().to_string())
                        .map_err(|e| e.to_string());
                    let _ = tx.send(result);
                    waker();
                });
                self.saving_file = Some(rx);
                Ok(crate::tr!("Saving {}…", shown_path))
            }
            None => {
                rimstack_core::base::atomic_file::write(&path, text).map_err(|e| e.to_string())?;
                Ok(saved_said(&path.display().to_string()))
            }
        }
    }

    /// Keeps `ids` as `name`, replacing RimHub's list of that name.
    pub fn keep(
        &mut self,
        name: &str,
        ids: Vec<String>,
        waker: Option<&Waker>,
    ) -> Result<(), String> {
        self.keep_as(name, ids, None, waker)
    }

    /// Keeps `ids` as `name` with its collection provenance (`None` for a plain list).
    pub fn keep_as(
        &mut self,
        name: &str,
        ids: Vec<String>,
        collection: Option<String>,
        waker: Option<&Waker>,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(crate::language::tr("Give the list a name").into());
        }
        let clash = self.kept.iter().find(|k| {
            k.from == Origin::RimHub
                && !same(&k.name, name)
                && file_name(&k.name).to_lowercase() == file_name(name).to_lowercase()
        });
        if let Some(other) = clash {
            return Err(crate::tr!(
                "The list {} is written almost the same way; give this one another name",
                format!("{:?}", other.name)
            ));
        }
        self.write(
            Job::Save {
                name: name.into(),
                ids: ids.clone(),
                collection: collection.clone(),
            },
            waker,
        )?;
        self.kept.retain(|k| !same(&k.name, name));
        self.kept.push(Kept {
            name: name.into(),
            ids,
            from: Origin::RimHub,
            collection,
        });
        self.kept.sort_by_key(|k| k.name.to_lowercase());
        self.chosen = Some(name.into());
        Ok(())
    }
}

/// The path a file has (or would have in its canonical folder), for comparing two paths.
fn canonical_path(path: &Path) -> Option<PathBuf> {
    if let Ok(found) = std::fs::canonicalize(path) {
        return Some(found);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path.file_name()?;
    std::fs::canonicalize(parent).ok().map(|p| p.join(name))
}

fn same_path(a: &Path, b: &Path) -> bool {
    let (Some(a), Some(b)) = (canonical_path(a), canonical_path(b)) else {
        return false;
    };
    #[cfg(windows)]
    {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// The ID a list names a mod by: its package ID, or for a made-up mod (which has none) one made
/// from its name, so made-up lists still round-trip.
pub fn id_of(m: &Mod) -> String {
    if !m.id.is_empty() {
        return rimstack_core::rimworld::id::fold(&m.id);
    }
    let slug: String = m
        .name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("madeup.{slug}")
}

pub(crate) fn active_ids(app: &App) -> Vec<String> {
    app.mods
        .list(Side::Active)
        .iter()
        .filter_map(|&u| app.mods.get(u))
        .map(id_of)
        .collect()
}

/// Every mod by the ID a list would name it by; the first of twins wins, the load order first.
pub(crate) fn by_id(app: &App) -> HashMap<String, u32> {
    let mut found = HashMap::new();
    for side in [Side::Active, Side::Inactive] {
        for &uid in app.mods.list(side) {
            if let Some(m) = app.mods.get(uid) {
                found.entry(id_of(m)).or_insert(uid);
            }
        }
    }
    found
}

/// A list entry can name a Workshop item that isn't installed yet as `steam:<workshop id>`.
/// Lists stay JSON `{"name","ids"}`; package IDs never start with `steam:`, so existing list
/// files read unchanged and the prefix is only a marker until the item installs and resolves
/// to its package ID.
pub const STEAM_PREFIX: &str = "steam:";

pub fn steam_id(id: &str) -> Option<&str> {
    let (head, wid) = id.trim().split_once(':')?;
    (head.eq_ignore_ascii_case("steam") && !wid.is_empty()).then_some(wid)
}

pub fn workshop_entry(wid: &str) -> String {
    format!("{STEAM_PREFIX}{wid}")
}

/// The installed mod from Workshop item `wid`: one downloaded this run, or one the game's
/// library already has.
pub fn installed_by_workshop(app: &App, wid: &str) -> Option<u32> {
    let downloaded = app.downloads.entries.iter().find_map(|e| {
        (e.source == wid
            && e.state == crate::downloads::State::Done
            && !matches!(
                e.kind,
                crate::downloads::Kind::Collection | crate::downloads::Kind::Unsubscribe
            ))
        .then_some(e.uid)
        .flatten()
        .filter(|&uid| app.mods.get(uid).is_some())
    });
    downloaded.or_else(|| crate::unsubscribe::installed_from(app, wid))
}

fn resolve_uid(app: &App, found: &HashMap<String, u32>, id: &str) -> Option<u32> {
    if let Some(wid) = steam_id(id) {
        installed_by_workshop(app, wid)
    } else {
        found.get(&rimstack_core::rimworld::id::fold(id)).copied()
    }
}

/// The list entry for a Workshop item: its installed mod's package ID, or `steam:<id>` until
/// the item is installed.
pub fn list_id_for_workshop(app: &App, wid: &str) -> String {
    installed_by_workshop(app, wid)
        .and_then(|uid| app.mods.get(uid).map(id_of))
        .unwrap_or_else(|| workshop_entry(wid))
}

/// The ids a collection's Workshop items become in a list, in the collection's order.
pub fn collection_ids(app: &App, items: &[String]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for wid in items {
        let id = list_id_for_workshop(app, wid);
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// What a list calls a mod that isn't installed: its Workshop ID for a `steam:<id>` entry,
/// otherwise the Workshop names database's name or the package ID.
pub fn missing_name(app: &App, id: &str) -> String {
    match steam_id(id) {
        Some(wid) => crate::tr!("Steam Workshop {}", wid),
        None => app.mods.missing_name(id),
    }
}

/// Once a mod from a Workshop item is installed, replace `steam:<id>` entries in RimHub's kept
/// lists with its package ID, so the list stops depending on the Workshop ID. RimStack's lists
/// are read only and stay as they are.
pub fn resolve_installed_entries(app: &mut App, waker: Option<&Waker>) {
    let lists = app.lists.kept.clone();
    let mut updates = Vec::new();
    for kept in &lists {
        if kept.from != Origin::RimHub {
            continue;
        }
        let mut ids: Vec<String> = Vec::new();
        let mut changed = false;
        for id in &kept.ids {
            let next = match steam_id(id) {
                Some(wid) => match installed_by_workshop(app, wid) {
                    Some(uid) => app.mods.get(uid).map_or_else(|| id.clone(), id_of),
                    None => id.clone(),
                },
                None => id.clone(),
            };
            if next != *id {
                changed = true;
            }
            if ids.contains(&next) {
                changed = true;
            } else {
                ids.push(next);
            }
        }
        if changed {
            updates.push((kept.name.clone(), ids, kept.collection.clone()));
        }
    }
    for (name, ids, collection) in updates {
        if let Some(kept) = app.lists.kept.iter_mut().find(|k| same(&k.name, &name)) {
            kept.ids = ids.clone();
        }
        let _ = app.lists.write(
            Job::Save {
                name,
                ids,
                collection,
            },
            waker,
        );
    }
}

/// A mod finished installing from Workshop item `source`: adds it to the load order when it is
/// one a list add was waiting on, and resolves `steam:<id>` list entries to its package ID.
/// The pending add while the load order is still the one it produced; after a reorder, a sort or
/// an undo its mods would no longer join it.
pub fn live_pending(app: &App) -> Option<&PendingAdd> {
    app.lists
        .pending_add
        .as_ref()
        .filter(|p| app.mods.list(Side::Active) == p.order.as_slice())
}

pub fn landed(app: &mut App, uid: u32, source: &str) -> bool {
    let package = app.mods.get(uid).map(id_of).unwrap_or_default();
    let mut add = false;
    if let Some(pending) = app.lists.pending_add.clone() {
        if app.mods.list(Side::Active) != pending.order.as_slice() {
            // The player changed or took back the order since the add: never append to it now.
            app.lists.pending_add = None;
            if app
                .lists
                .chosen
                .as_deref()
                .is_some_and(|c| same(c, &pending.list))
            {
                app.lists.missing.clear();
            }
        } else {
            let mut still = Vec::new();
            let mut matched = false;
            for entry in &pending.missing {
                let matches = match steam_id(entry) {
                    Some(wid) => wid == source || installed_by_workshop(app, wid) == Some(uid),
                    None => {
                        !package.is_empty() && rimstack_core::rimworld::id::fold(entry) == package
                    }
                };
                if matches {
                    matched = true;
                } else {
                    still.push(entry.clone());
                }
            }
            if matched {
                let mut order = app.mods.list(Side::Active).to_vec();
                let mut undo_base = pending.undo_base;
                if !order.contains(&uid) {
                    order.push(uid);
                    let before = app.mods.undo_len();
                    if app.mods.replace_active(order) {
                        // Mods landing for one list add share a single undo step, but only
                        // while nothing else was pushed between them: otherwise (or with the
                        // undo stack full) this landing starts a step of its own.
                        match undo_base {
                            Some(base) if app.mods.undo_len() == base + 2 => {
                                app.mods.squash_undo_since(base)
                            }
                            _ => undo_base = Some(before),
                        }
                        app.dep_prompt = None;
                        app.sort = None;
                        add = true;
                    }
                }
                let order_now = app.mods.list(Side::Active).to_vec();
                app.lists.pending_add = (!still.is_empty()).then(|| PendingAdd {
                    list: pending.list.clone(),
                    missing: still.clone(),
                    order: order_now,
                    undo_base,
                });
                if app
                    .lists
                    .chosen
                    .as_deref()
                    .is_some_and(|c| same(c, &pending.list))
                {
                    app.lists.missing = still;
                }
            }
        }
    }
    let waker = app.waker.clone();
    resolve_installed_entries(app, waker.as_ref());
    add
}

/// Makes the mods `ids` name (those installed, in that order) the load order, as one step undo
/// takes back; false when that's the load order already. A list the player didn't pick by name.
pub fn use_ids(app: &mut App, ids: &[String]) -> bool {
    let found = by_id(app);
    let mut order = Vec::new();
    for id in ids {
        if let Some(uid) = resolve_uid(app, &found, id)
            && !order.contains(&uid)
        {
            order.push(uid);
        }
    }
    app.sort = None;
    app.mods.replace_active(order)
}

/// The journal's kind for a change to the load order (a sort, a save): its `undo` holds the load
/// order from before it (`{"ids": [...]}`), which taking it back puts on show.
pub const ORDER: &str = "order";

pub fn order_undo(ids: &[String]) -> serde_json::Value {
    serde_json::json!({ "ids": ids })
}

/// Takes back a sort or a save by putting the load order from before it in the editor, as one
/// undo step; Save writes it, as with any list.
pub fn take_back_order(app: &mut App, entry: &crate::history::Entry) -> Result<String, String> {
    let ids: Vec<String> = entry
        .undo
        .get("ids")
        .cloned()
        .and_then(|ids| serde_json::from_value(ids).ok())
        .ok_or(crate::language::tr(
            "This change can't be read, so it can't be taken back",
        ))?;
    let moved = use_ids(app, &ids);
    app.history.took_back(entry.id);
    Ok(match moved {
        true => crate::tr!(
            "Took back: {}. The load order from before it is on show (undo takes it back; Save writes it)",
            entry.what
        ),
        false => crate::tr!(
            "Took back: {}. The load order was already as it was before",
            entry.what
        ),
    })
}

fn named<'a>(app: &'a App, name: &str) -> Result<&'a Kept, String> {
    app.lists
        .find(name)
        .ok_or_else(|| crate::tr!("No list is named {}", format!("{name:?}")))
}

fn some(ids: &[String], most: usize) -> String {
    let mut said = ids
        .iter()
        .take(most)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if ids.len() > most {
        said += &crate::tr!(" and {} more", ids.len() - most);
    }
    said
}

/// The list as text, in the format RimStack and RimSort share lists in, and how many entries
/// were left out because their Workshop item isn't installed yet (the shared format holds
/// package IDs only, never `steam:<id>` placeholders).
fn listing(app: &App, ids: &[String]) -> (String, usize) {
    let found = by_id(app);
    let mut entries = Vec::new();
    let mut skipped = 0;
    for given in ids {
        let (id, m) = match steam_id(given) {
            Some(wid) => match installed_by_workshop(app, wid)
                .and_then(|uid| app.mods.get(uid).map(|m| (uid, id_of(m))))
            {
                Some((uid, id)) => (id, app.mods.get(uid)),
                None => {
                    skipped += 1;
                    continue;
                }
            },
            None => (
                given.clone(),
                found.get(given).and_then(|&u| app.mods.get(u)),
            ),
        };
        let installed = m.and_then(|m| m.installed).and_then(|i| {
            let game = app.game.as_ref()?;
            game.library.get(i)
        });
        entries.push(match (installed, m) {
            (Some(i), _) => share::Entry {
                package_id: id,
                ..share::Entry::of(i)
            },
            (None, Some(m)) => share::Entry {
                name: m.name.clone(),
                package_id: id,
                url: None,
            },
            (None, None) => share::Entry {
                name: id.clone(),
                package_id: id,
                url: None,
            },
        });
    }
    let version = app
        .game
        .as_ref()
        .map(|g| g.library.game_version.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "unknown".into());
    (share::listing(&version, &entries), skipped)
}

/// The load order as text, as it's copied and shared.
pub fn order_listing(app: &App) -> String {
    listing(app, &active_ids(app)).0
}

/// RimWorld's expansions in the order they came out; any newer one follows them.
const EXPANSIONS: [&str; 5] = ["royalty", "ideology", "biotech", "anomaly", "odyssey"];
const CORE: &str = "ludeon.rimworld";

/// The game alone, or with the expansions installed, as the load order.
fn start_fresh(app: &mut App, expansions: bool) -> Result<String, String> {
    let found = by_id(app);
    if !found.contains_key(CORE) {
        return Err(crate::language::tr("The game itself isn't among these mods").into());
    }
    let mut ids = vec![CORE.to_owned()];
    if expansions {
        let mut official: Vec<&String> = found
            .keys()
            .filter(|id| id.starts_with("ludeon.rimworld."))
            .collect();
        official.sort_by_key(|id| {
            let name = id.rsplit('.').next().unwrap_or_default();
            let at = EXPANSIONS.iter().position(|known| *known == name);
            (at.unwrap_or(EXPANSIONS.len()), (*id).clone())
        });
        ids.extend(official.into_iter().cloned());
    }
    if !use_ids(app, &ids) {
        return Err(crate::language::tr("The load order is that already").into());
    }
    Ok(crate::language::tr(if expansions {
        "The load order is now the game and its expansions. Undo brings the old one back"
    } else {
        "The load order is now the game alone. Undo brings the old one back"
    })
    .into())
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    let waker = app.waker.clone();
    Ok(match action {
        Action::ListSnapshot => {
            let base = crate::tr!(
                "Snapshot {}",
                chrono::Local::now().format("%Y-%m-%d %H-%M-%S")
            );
            let mut name = base.clone();
            let mut n = 1;
            while app.lists.find(&name).is_some() {
                n += 1;
                name = format!("{base} ({n})");
            }
            return run(app, &Action::ListSave { name });
        }
        Action::ListSave { name } => {
            let ids = active_ids(app);
            let n = ids.len();
            app.lists.keep(name, ids, waker.as_ref())?;
            crate::tr_count!(
                n,
                "Kept the load order as {} ({} mod)",
                "Kept the load order as {} ({} mods)",
                format!("{:?}", name.trim()),
                n
            )
        }
        Action::ListLoad { name } => {
            resolve_installed_entries(app, waker.as_ref());
            let list = named(app, name)?.clone();
            let found = by_id(app);
            let mut order = Vec::new();
            let mut missing = Vec::new();
            let mut seen = HashSet::new();
            for id in &list.ids {
                let key = rimstack_core::rimworld::id::fold(id);
                if key.is_empty() || !seen.insert(key.clone()) {
                    return Err(crate::tr!("Invalid or duplicate package ID: {}", id));
                }
                match resolve_uid(app, &found, id) {
                    Some(uid) => {
                        if !order.contains(&uid) {
                            order.push(uid);
                        }
                    }
                    None => missing.push(id.clone()),
                }
            }
            app.lists.chosen = Some(list.name.clone());
            app.lists.missing = missing.clone();
            app.lists.pending_add = None;
            if order.is_empty() {
                return Err(crate::tr!(
                    "None of the {} mods in {} is installed",
                    list.ids.len(),
                    format!("{:?}", list.name)
                ));
            }
            if !missing.is_empty() {
                let names: Vec<_> = missing
                    .iter()
                    .take(3)
                    .map(|id| missing_name(app, id))
                    .collect();
                return Err(crate::tr_n!(
                    missing.len(),
                    "Load order unchanged. {} missing mod: {}",
                    "Load order unchanged. {} missing mods: {}",
                    some(&names, 3)
                ));
            }
            app.dep_prompt = None;
            app.sort = None;
            let n = order.len();
            let moved = app.mods.replace_active(order);
            if moved {
                crate::tr_count!(
                    n,
                    "Loaded {}: {} mod (undo takes it back; Save writes it)",
                    "Loaded {}: {} mods (undo takes it back; Save writes it)",
                    format!("{:?}", list.name),
                    n
                )
            } else {
                crate::tr!("{} is already the load order", format!("{:?}", list.name))
            }
        }
        Action::ListAddToOrder { name } => {
            resolve_installed_entries(app, waker.as_ref());
            let list = named(app, name)?.clone();
            let found = by_id(app);
            let active = app.mods.list(Side::Active).to_vec();
            let mut order = active.clone();
            let mut missing: Vec<String> = Vec::new();
            let mut missing_seen = HashSet::new();
            for id in &list.ids {
                let key = rimstack_core::rimworld::id::fold(id);
                if key.is_empty() {
                    continue;
                }
                match resolve_uid(app, &found, id) {
                    Some(uid) => {
                        if !order.contains(&uid) {
                            order.push(uid);
                        }
                    }
                    None => {
                        if missing_seen.insert(key) {
                            missing.push(id.clone());
                        }
                    }
                }
            }
            let added = order.len() - active.len();
            app.lists.chosen = Some(list.name.clone());
            app.lists.missing = missing.clone();
            app.dep_prompt = None;
            app.sort = None;
            let moved = added > 0 && app.mods.replace_active(order);
            let order_now = app.mods.list(Side::Active).to_vec();
            app.lists.pending_add = (!missing.is_empty()).then(|| PendingAdd {
                list: list.name.clone(),
                missing: missing.clone(),
                order: order_now,
                undo_base: None,
            });
            let mut said = if moved {
                crate::tr_count!(
                    added,
                    "Added {} mod from {} to the end of the load order",
                    "Added {} mods from {} to the end of the load order",
                    added,
                    format!("{:?}", list.name)
                )
            } else if missing.is_empty() {
                crate::tr!(
                    "The mods in {} are in the load order already",
                    format!("{:?}", list.name)
                )
            } else {
                crate::tr!(
                    "No mods in {} to add: the missing ones are listed in Lists",
                    format!("{:?}", list.name)
                )
            };
            if !missing.is_empty() && (moved || missing.len() < list.ids.len()) {
                said += &crate::tr_n!(
                    missing.len(),
                    ". {} mod isn't installed; queue it from Lists",
                    ". {} mods aren't installed; queue them from Lists"
                );
            }
            said
        }
        Action::ListQueueMissing => {
            let Some(pending) = live_pending(app).cloned() else {
                app.lists.pending_add = None;
                return Err(crate::language::tr("No list add is waiting on mods").into());
            };
            let mut known: Vec<(String, String)> = Vec::new();
            let mut still = Vec::new();
            let mut unknown = 0;
            for id in &pending.missing {
                match steam_id(id) {
                    Some(wid) => {
                        still.push(id.clone());
                        let title = crate::tr!("Workshop item {}", wid).to_string();
                        if installed_by_workshop(app, wid).is_none() {
                            known.push((wid.to_string(), title));
                        }
                    }
                    None => match app.mods.workshop_name(id) {
                        Some(item) => {
                            still.push(id.clone());
                            if installed_by_workshop(app, &item.workshop_id).is_none() {
                                known.push((item.workshop_id.clone(), item.name.clone()));
                            }
                        }
                        // Nothing can queue an entry with no Workshop ID or database name: stop
                        // waiting on it once the player has been told.
                        None => unknown += 1,
                    },
                }
            }
            if unknown > 0 {
                app.lists.pending_add = (!still.is_empty()).then(|| PendingAdd {
                    list: pending.list.clone(),
                    missing: still.clone(),
                    order: pending.order.clone(),
                    undo_base: pending.undo_base,
                });
                if app
                    .lists
                    .chosen
                    .as_deref()
                    .is_some_and(|c| same(c, &pending.list))
                {
                    app.lists.missing = still;
                }
            }
            let n = app.downloads.queue_workshop(&known, false);
            if n > 0 {
                app.show(crate::layout::Screen::Downloads);
                app.downloads.section = crate::downloads::Section::Queue;
            }
            let mut said = if n > 0 {
                crate::tr_n!(
                    n,
                    "Queued {} mod on Downloads; it joins the load order once installed",
                    "Queued {} mods on Downloads; they join the load order once installed"
                )
            } else if unknown > 0 {
                crate::tr_n!(
                    unknown,
                    "RimHub doesn't know where to get {} mod: download it yourself",
                    "RimHub doesn't know where to get {} mods: download them yourself"
                )
            } else {
                crate::language::tr("Those mods are installed or queued already").into()
            };
            if n > 0 && unknown > 0 {
                said += &crate::tr_n!(
                    unknown,
                    "; {} mod needs downloading yourself",
                    "; {} mods need downloading yourself"
                );
            }
            said
        }
        Action::ListPendingDismiss => {
            if app.lists.pending_add.take().is_none() {
                return Err(crate::language::tr("Nothing is waiting to be added").into());
            }
            app.lists.missing.clear();
            crate::language::tr("Stopped waiting on missing mods").into()
        }
        Action::ListDelete { name } => {
            let list = named(app, name)?.clone();
            if list.from == Origin::RimStack {
                return Err(crate::tr!(
                    "{} is RimStack's list; RimHub only reads those, so delete it in RimStack",
                    format!("{:?}", list.name)
                ));
            }
            app.lists.write(
                Job::Delete {
                    name: list.name.clone(),
                },
                waker.as_ref(),
            )?;
            app.lists.kept.retain(|k| !same(&k.name, &list.name));
            if app
                .lists
                .pending_add
                .as_ref()
                .is_some_and(|p| same(&p.list, &list.name))
            {
                app.lists.pending_add = None;
            }
            if app
                .lists
                .chosen
                .as_deref()
                .is_some_and(|c| same(c, &list.name))
            {
                app.lists.chosen = None;
                app.lists.missing.clear();
            }
            // RimStack's list of that name, hidden behind RimHub's, shows again on the next read.
            crate::tr!("Deleted the list {}", format!("{:?}", list.name))
        }
        Action::ListRename { name, to } => {
            let list = named(app, name)?.clone();
            let to = to.trim();
            if list.from == Origin::RimStack {
                return Err(crate::tr!(
                    "{} is RimStack's list; save it under the new name to keep RimHub's own copy",
                    format!("{:?}", list.name)
                ));
            }
            if to.is_empty() {
                return Err(crate::language::tr("Give the list a new name").into());
            }
            if to == list.name {
                return Ok(crate::tr!("{} already has that name", format!("{to:?}")));
            }
            if app
                .lists
                .find(to)
                .is_some_and(|k| !same(&k.name, &list.name))
            {
                return Err(crate::tr!("A list is already named {}", format!("{to:?}")));
            }
            app.lists.write(
                Job::Rename {
                    from: list.name.clone(),
                    to: to.into(),
                    ids: list.ids.clone(),
                    collection: list.collection.clone(),
                },
                waker.as_ref(),
            )?;
            for k in &mut app.lists.kept {
                if same(&k.name, &list.name) {
                    k.name = to.into();
                }
            }
            app.lists.kept.sort_by_key(|k| k.name.to_lowercase());
            if let Some(pending) = &mut app.lists.pending_add
                && same(&pending.list, &list.name)
            {
                pending.list = to.into();
            }
            app.lists.chosen = Some(to.into());
            crate::tr!(
                "Renamed {} to {}",
                format!("{:?}", list.name),
                format!("{to:?}")
            )
        }
        Action::ListExport { name } => {
            let (title, ids) = match name {
                Some(name) => {
                    let list = named(app, name)?;
                    (format!("{:?}", list.name), list.ids.clone())
                }
                None => (
                    crate::language::tr("The load order").to_string(),
                    active_ids(app),
                ),
            };
            let (text, skipped) = listing(app, &ids);
            let n = ids.len() - skipped;
            app.lists.exported = Some(text);
            let mut said = crate::tr_count!(
                n,
                "{} as text ({} mod), in the format RimStack and RimSort share",
                "{} as text ({} mods), in the format RimStack and RimSort share",
                title,
                n
            );
            if skipped > 0 {
                said += &crate::tr_n!(
                    skipped,
                    ". {} entry not installed yet was left out",
                    ". {} entries not installed yet were left out"
                );
            }
            said
        }
        Action::ListNew { expansions } => {
            app.lists.pending_add = None;
            return start_fresh(app, *expansions);
        }
        Action::ListOpenFile { path } => {
            return app.lists.open_file(Path::new(path), waker.as_ref());
        }
        Action::ListSaveFile { path, overwrite } => {
            let ids = app.mods.active_ids();
            let version = app
                .game
                .as_ref()
                .map(|g| g.library.game_version.clone())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| app.mods.current_game());
            let game_config = app.game.as_ref().map(|g| g.config.clone());
            return app.lists.save_file(
                Path::new(path),
                &version,
                &ids,
                waker.as_ref(),
                *overwrite,
                game_config.as_deref(),
            );
        }
        Action::ListImport { name, text } => {
            if let Some(page) = rimstack_core::sources::rentry::link_id(text) {
                return crate::rentry::import(app, name, page);
            }
            let ids = share::ids_in(text);
            if ids.is_empty() {
                return Err(crate::language::tr(
                    "No package IDs in the pasted text (lines like \"Name [author.mod]\")",
                )
                .into());
            }
            let found = by_id(app);
            let missing = ids.iter().filter(|id| !found.contains_key(*id)).count();
            let n = ids.len();
            app.lists.keep(name, ids, waker.as_ref())?;
            app.lists.paste = TextEdit::new("");
            app.lists.import_name = TextEdit::new("");
            app.lists.section = Section::Saved;
            let mut said = crate::tr_count!(
                n,
                "Imported {}: {} mod",
                "Imported {}: {} mods",
                format!("{:?}", name.trim()),
                n
            );
            if missing > 0 {
                said += &crate::tr!(", {} not installed", missing);
            }
            said + crate::language::tr(". Load it to use it")
        }
        Action::ListAdd { name, mods } => {
            let list = named(app, name)?.clone();
            let mut ids = list.ids.clone();
            let have: std::collections::HashSet<String> = ids
                .iter()
                .map(|id| rimstack_core::rimworld::id::fold(id))
                .collect();
            let (mut added, mut already) = (0, 0);
            for mod_name in mods {
                let uid = app
                    .find(mod_name)
                    .ok_or_else(|| crate::tr!("no mod is named {}", format!("{mod_name:?}")))?;
                let id = app.mods.get(uid).map(id_of).unwrap_or_default();
                if have.contains(&id) || ids.contains(&id) {
                    already += 1;
                } else {
                    ids.push(id);
                    added += 1;
                }
            }
            if added == 0 {
                return Ok(crate::tr!(
                    "{} has them already",
                    format!("{:?}", list.name)
                ));
            }
            // Adding to a list doesn't make it the one the load order came from.
            let chosen = app.lists.chosen.clone();
            app.lists
                .keep_as(&list.name, ids, list.collection.clone(), waker.as_ref())?;
            app.lists.chosen = chosen;
            let mut said = crate::tr_n!(
                added,
                "Added {} mod to {}",
                "Added {} mods to {}",
                format!("{:?}", list.name)
            );
            if already > 0 {
                said += &crate::tr_n!(
                    already,
                    " ({} was in it already)",
                    " ({} were in it already)"
                );
            }
            said
        }
        _ => return Err(crate::language::tr("Not a list action").into()),
    })
}

#[cfg(test)]
mod fresh_tests {
    use super::*;

    #[test]
    fn starting_over_takes_the_game_and_its_expansions_in_order() {
        let mut a = App::demo();
        let err = a.apply(&Action::ListNew { expansions: true }).unwrap_err();
        assert!(err.contains("isn't among"), "{err}");
        let mut named = |id: &str| {
            let uid = a.mods.list(Side::Inactive)[0];
            a.mods.set_id(uid, id);
            a.apply(&Action::Activate {
                name: format!("#{uid}"),
            })
            .unwrap();
            uid
        };
        let biotech = named("Ludeon.RimWorld.Biotech");
        let royalty = named("Ludeon.RimWorld.Royalty");
        let core = named("Ludeon.RimWorld");
        let before = a.mods.list(Side::Active).to_vec();
        a.apply(&Action::ListNew { expansions: true }).unwrap();
        assert_eq!(a.mods.list(Side::Active), [core, royalty, biotech]);
        a.apply(&Action::Undo).unwrap();
        assert_eq!(a.mods.list(Side::Active), before);
        a.apply(&Action::ListNew { expansions: false }).unwrap();
        assert_eq!(a.mods.list(Side::Active), [core]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Mods;
    use rimstack_core::mods::demo;

    /// An app whose lists live in a throwaway folder, with RimStack's beside it.
    fn app(tag: &str) -> (App, PathBuf) {
        let root = std::env::temp_dir().join(format!("rimhub-lists-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut all = demo::generate(40);
        for (i, m) in all.iter_mut().enumerate() {
            m.id = format!("Test.Mod{i}");
            m.name = format!("Mod {i}");
        }
        let inactive = all.split_off(10);
        let mut a = App::with(Mods::new(all, inactive), "test");
        a.lists = Lists::at(Some(root.join("RimHub")), Some(root.join("RimStack")));
        (a, root)
    }

    #[test]
    fn selected_mods_are_added_to_a_list_once() {
        let (mut a, root) = app("add");
        a.apply(&Action::ListSave {
            name: "Medieval".into(),
        })
        .unwrap();
        let before = a.lists.find("Medieval").unwrap().ids.len();
        a.lists.chosen = None;
        let mods = vec!["Mod 0".to_string(), "Mod 20".into(), "Mod 21".into()];
        a.apply(&Action::ListAdd {
            name: "medieval".into(),
            mods: mods.clone(),
        })
        .unwrap();
        assert!(a.notice.contains("Added 2 mods"), "{}", a.notice);
        let ids = &a.lists.find("Medieval").unwrap().ids;
        assert_eq!(ids.len(), before + 2);
        assert_eq!(&ids[before..], ["test.mod20", "test.mod21"]);
        assert_eq!(a.lists.chosen, None);
        a.apply(&Action::ListAdd {
            name: "Medieval".into(),
            mods,
        })
        .unwrap();
        assert_eq!(a.lists.find("Medieval").unwrap().ids.len(), before + 2);
        assert!(
            a.apply(&Action::ListAdd {
                name: "Nowhere".into(),
                mods: vec!["Mod 1".into()],
            })
            .is_err()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    fn active(a: &App) -> Vec<String> {
        a.mods
            .list(Side::Active)
            .iter()
            .map(|&u| a.mods.get(u).unwrap().name.clone())
            .collect()
    }

    #[test]
    fn snapshots_preserve_the_order_without_replacing_previous_copies() {
        let (mut a, root) = app("snapshots");
        let ids = active_ids(&a);
        a.apply(&Action::ListSnapshot).unwrap();
        a.apply(&Action::ListSnapshot).unwrap();
        assert_eq!(a.lists.kept.len(), 2);
        assert_ne!(a.lists.kept[0].name, a.lists.kept[1].name);
        assert!(a.lists.kept.iter().all(|l| l.ids == ids));
        assert_eq!(active_ids(&a), ids);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_list_is_saved_loaded_as_one_undo_step_and_deleted() {
        let (mut a, root) = app("cycle");
        let first = active(&a);
        a.apply(&Action::ListSave {
            name: "Base".into(),
        })
        .unwrap();
        assert!(root.join("RimHub").join("Base.json").exists());

        a.apply(&Action::Activate {
            name: "Mod 20".into(),
        })
        .unwrap();
        a.apply(&Action::Deactivate {
            name: "Mod 0".into(),
        })
        .unwrap();
        let edited = active(&a);
        a.apply(&Action::ListLoad {
            name: "base".into(),
        })
        .unwrap();
        assert_eq!(active(&a), first, "the list's order, nothing else");
        assert!(a.lists.missing.is_empty());
        a.apply(&Action::Undo).unwrap();
        assert_eq!(active(&a), edited, "one step takes it back");

        a.apply(&Action::ListDelete {
            name: "Base".into(),
        })
        .unwrap();
        assert!(a.lists.kept.is_empty());
        assert!(!root.join("RimHub").join("Base.json").exists());
        assert!(
            a.apply(&Action::ListLoad {
                name: "Base".into()
            })
            .is_err()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rimstacks_lists_load_but_stay_rimstacks() {
        let (mut a, root) = app("rimstack");
        // Written by RimStack's own code into RimStack's folder.
        let ids: Vec<String> = ["test.mod12", "test.mod3", "someone.gone", "test.mod30"]
            .map(String::from)
            .to_vec();
        kept::save(&root.join("RimStack"), "Medieval run", &ids).unwrap();
        a.lists.read(None);
        assert_eq!(a.lists.kept.len(), 1);
        assert_eq!(a.lists.kept[0].from, Origin::RimStack);

        let before = active(&a);
        let error = a
            .apply(&Action::ListLoad {
                name: "Medieval run".into(),
            })
            .unwrap_err();
        assert_eq!(active(&a), before);
        assert_eq!(a.lists.missing, ["someone.gone"]);
        assert!(error.contains("someone.gone"), "{error}");

        assert!(
            a.apply(&Action::ListDelete {
                name: "Medieval run".into()
            })
            .is_err()
        );
        assert!(root.join("RimStack").join("Medieval run.json").exists());
        // Saving under its name makes RimHub's own copy, which then shows in its place.
        a.apply(&Action::ListSave {
            name: "Medieval run".into(),
        })
        .unwrap();
        a.lists.read(None);
        assert_eq!(a.lists.kept.len(), 1);
        assert_eq!(a.lists.kept[0].from, Origin::RimHub);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rename_export_and_import_round_trip_as_text() {
        let (mut a, root) = app("text");
        a.apply(&Action::ListSave { name: "One".into() }).unwrap();
        a.apply(&Action::ListRename {
            name: "One".into(),
            to: "Two".into(),
        })
        .unwrap();
        assert!(root.join("RimHub").join("Two.json").exists());
        assert!(!root.join("RimHub").join("One.json").exists());

        a.apply(&Action::ListExport {
            name: Some("Two".into()),
        })
        .unwrap();
        let text = a.lists.exported.clone().unwrap();
        assert!(text.contains("Mod 0 [test.mod0]"), "{text}");
        let pasted = format!("{text}Gone [someone.gone][No url specified]\n");
        a.apply(&Action::ListImport {
            name: "Shared".into(),
            text: pasted,
        })
        .unwrap();
        assert!(a.notice.contains("1 not installed"), "{}", a.notice);
        let shared = a.lists.find("shared").unwrap();
        assert_eq!(shared.ids.len(), 11);
        assert!(
            a.apply(&Action::ListImport {
                name: "Nothing".into(),
                text: "just words".into()
            })
            .is_err()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn made_up_mods_keep_lists_for_the_run() {
        let mut a = App::demo();
        a.apply(&Action::ListSave {
            name: "Demo".into(),
        })
        .unwrap();
        let before = active(&a);
        a.apply(&Action::Toggle {
            name: before[0].clone(),
        })
        .unwrap();
        a.apply(&Action::ListLoad {
            name: "Demo".into(),
        })
        .unwrap();
        assert_eq!(active(&a), before);
    }

    #[test]
    fn mods_config_rimsort_rml_save_json_and_text_files_open_as_lists() {
        let (mut a, root) = app("open-files");
        let files = root.join("files");
        std::fs::create_dir_all(&files).unwrap();
        let ids = ["test.mod1", "test.mod3"];
        let lis: String = ids.iter().map(|id| format!("<li>{id}</li>")).collect();
        let cases: [(&str, String); 6] = [
            (
                "ModsConfig.xml",
                format!(
                    "<?xml version=\"1.0\"?><ModsConfigData><version>1.6</version><activeMods>{lis}</activeMods></ModsConfigData>"
                ),
            ),
            (
                "RimSort.txt",
                "Created with RimSort\n\nOne [test.mod1][No url specified]\nThree [test.mod3][No url specified]\n".into(),
            ),
            (
                "SavedRml.rml",
                format!("<savedModList><modList><ids>{lis}</ids></modList></savedModList>"),
            ),
            (
                "Autosave.rws",
                format!("<savegame><meta><modIds>{lis}</modIds></meta><game/></savegame>"),
            ),
            (
                "StackList.json",
                serde_json::json!({"name": "Mine", "ids": ids}).to_string(),
            ),
            ("Pasted.txt", "test.mod1\ntest.mod3\n".into()),
        ];
        for (file, text) in cases {
            let path = files.join(file);
            std::fs::write(&path, text).unwrap();
            a.apply(&Action::ListOpenFile {
                path: path.display().to_string(),
            })
            .unwrap();
            let stem = path.file_stem().unwrap().to_str().unwrap();
            let kept = a.lists.find(stem).unwrap_or_else(|| {
                panic!("no list named {stem}: {:?}", a.lists.kept);
            });
            assert_eq!(kept.ids, ids, "{file}");
            assert!(root.join("RimHub").join(format!("{stem}.json")).exists());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn saving_to_file_writes_the_load_order_as_modsconfig_xml() {
        let (mut a, root) = app("save-file");
        let out = root.join("out.xml");
        a.apply(&Action::ListSaveFile {
            path: out.display().to_string(),
            overwrite: false,
        })
        .unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        let config = rimstack_core::rimworld::modsconfig::parse(&text).unwrap();
        let expected = a.mods.active_ids();
        assert_eq!(config.active, expected);
        assert_eq!(list_file::read(&text).unwrap(), expected);
        let no_ext = root.join("plain");
        a.apply(&Action::ListSaveFile {
            path: no_ext.display().to_string(),
            overwrite: false,
        })
        .unwrap();
        assert!(root.join("plain.xml").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn saving_to_file_refuses_the_games_mods_config_and_existing_files_headless() {
        let (mut a, root) = app("save-guard");
        let config = root.join("Config").join("ModsConfig.xml");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "keep me").unwrap();
        a.game = Some(crate::game::Game::at(config.clone(), Default::default()));
        let sideways = root
            .join("Config")
            .join("..")
            .join("Config")
            .join("ModsConfig.xml");
        let err = a
            .apply(&Action::ListSaveFile {
                path: sideways.display().to_string(),
                overwrite: true,
            })
            .unwrap_err();
        assert_eq!(err, "Use Save to write the game's load order");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "keep me");

        let out = root.join("out.xml");
        std::fs::write(&out, "old").unwrap();
        let err = a
            .apply(&Action::ListSaveFile {
                path: out.display().to_string(),
                overwrite: false,
            })
            .unwrap_err();
        assert!(
            err.contains("already exists") && err.contains("overwrite"),
            "{err}"
        );
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "old");
        a.apply(&Action::ListSaveFile {
            path: out.display().to_string(),
            overwrite: true,
        })
        .unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        assert_eq!(list_file::read(&text).unwrap(), a.mods.active_ids());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn adding_a_list_to_the_load_order_keeps_the_old_order_and_undoes_once() {
        let (mut a, root) = app("add-order");
        let before = active_ids(&a);
        let mix = ["test.mod3", "test.mod20", "test.mod0", "test.mod21"]
            .map(String::from)
            .to_vec();
        a.lists.keep("Mix", mix, None).unwrap();
        a.apply(&Action::ListAddToOrder { name: "Mix".into() })
            .unwrap();
        let mut after = before.clone();
        after.extend(["test.mod20".into(), "test.mod21".into()]);
        assert_eq!(active_ids(&a), after);
        assert_eq!(a.mods.undo_len(), 1);
        a.apply(&Action::Undo).unwrap();
        assert_eq!(active_ids(&a), before);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn opening_two_files_with_the_same_stem_keeps_both_lists() {
        let (mut a, root) = app("same-stem");
        let files = root.join("files");
        std::fs::create_dir_all(files.join("one")).unwrap();
        std::fs::create_dir_all(files.join("two")).unwrap();
        let first = files.join("one").join("ModsConfig.xml");
        let second = files.join("two").join("ModsConfig.xml");
        std::fs::write(
            &first,
            "<?xml version=\"1.0\"?><ModsConfigData><version>1.6</version><activeMods><li>test.mod1</li></activeMods></ModsConfigData>",
        )
        .unwrap();
        std::fs::write(
            &second,
            "<?xml version=\"1.0\"?><ModsConfigData><version>1.6</version><activeMods><li>test.mod3</li></activeMods></ModsConfigData>",
        )
        .unwrap();
        a.apply(&Action::ListOpenFile {
            path: first.display().to_string(),
        })
        .unwrap();
        a.apply(&Action::ListOpenFile {
            path: second.display().to_string(),
        })
        .unwrap();
        assert_eq!(a.lists.find("ModsConfig").unwrap().ids, ["test.mod1"]);
        assert_eq!(a.lists.find("ModsConfig 2").unwrap().ids, ["test.mod3"]);
        assert!(root.join("RimHub").join("ModsConfig.json").exists());
        assert!(root.join("RimHub").join("ModsConfig 2.json").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn steam_entries_are_left_out_of_exported_text() {
        let (mut a, root) = app("steam-export");
        let ids = vec!["test.mod1".to_string(), "steam:3100000001".into()];
        a.lists.keep("With Steam", ids, None).unwrap();
        a.apply(&Action::ListExport {
            name: Some("With Steam".into()),
        })
        .unwrap();
        let said = a.notice.clone();
        let text = a.lists.exported.clone().unwrap();
        assert!(text.contains("Mod 1 [test.mod1]"), "{text}");
        assert!(!text.contains("steam:"), "{text}");
        assert!(!text.contains("3100000001"), "{text}");
        assert!(
            said.contains("1 entry") && said.contains("left out"),
            "{said}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn unknown_missing_entries_stop_waiting_once_reported() {
        let (mut a, root) = app("unknown-missing");
        a.lists
            .keep("Gone", vec!["madeup.gone".into()], None)
            .unwrap();
        a.apply(&Action::ListAddToOrder {
            name: "Gone".into(),
        })
        .unwrap();
        assert_eq!(
            a.lists.pending_add.as_ref().unwrap().missing,
            ["madeup.gone"]
        );
        a.apply(&Action::ListQueueMissing).unwrap();
        let said = a.notice.clone();
        assert!(said.contains("doesn't know where to get"), "{said}");
        assert!(a.lists.pending_add.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn undo_then_download_lands_leaves_the_order_unchanged() {
        let root = std::env::temp_dir().join(format!("rimhub-undo-landed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut a = App::demo();
        a.lists = Lists::at(Some(root.join("RimHub")), None);
        a.apply(&Action::WorkshopKeyKeep {
            key: Some(crate::workshop::Secret("made-up".into())),
        })
        .unwrap();
        a.apply(&Action::WorkshopSwitch {
            switch: crate::workshop::Switch::Collections,
            on: Some(true),
        })
        .unwrap();
        let inactive = a.mods.list(Side::Inactive)[0];
        let installed_id = id_of(a.mods.get(inactive).unwrap());
        a.lists
            .keep(
                "Waiting",
                vec![installed_id, "steam:3100000001".into()],
                None,
            )
            .unwrap();
        let before = a.mods.list(Side::Active).to_vec();
        a.apply(&Action::ListAddToOrder {
            name: "Waiting".into(),
        })
        .unwrap();
        assert!(a.lists.pending_add.is_some());
        a.apply(&Action::ListQueueMissing).unwrap();
        a.apply(&Action::Undo).unwrap();
        assert_eq!(a.mods.list(Side::Active), before);
        assert!(a.lists.pending_add.is_none());
        a.apply(&Action::DownloadsStart).unwrap();
        assert!(
            installed_by_workshop(&a, "3100000001").is_some(),
            "the queued mod installed"
        );
        assert_eq!(
            a.mods.list(Side::Active),
            before,
            "landing after Undo never appends to the taken-back order"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_collection_lists_numbers_past_other_lists_and_replaces_its_own() {
        let root =
            std::env::temp_dir().join(format!("rimhub-collection-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut a = App::demo();
        a.lists = Lists::at(Some(root.join("RimHub")), None);
        a.apply(&Action::WorkshopKeyKeep {
            key: Some(crate::workshop::Secret("made-up".into())),
        })
        .unwrap();
        a.apply(&Action::WorkshopSwitch {
            switch: crate::workshop::Switch::Collections,
            on: Some(true),
        })
        .unwrap();
        a.apply(&Action::WorkshopSelect {
            id: Some("3000000001".into()),
        })
        .unwrap();
        a.lists
            .keep("Fixture Collection", vec!["test.mod1".into()], None)
            .unwrap();
        a.apply(&Action::WorkshopSaveList { id: None }).unwrap();
        assert_eq!(
            a.lists.find("Fixture Collection").unwrap().ids,
            ["test.mod1"],
            "the unrelated list is kept"
        );
        let numbered = a.lists.find("Fixture Collection 2").unwrap().clone();
        assert_eq!(numbered.collection.as_deref(), Some("3000000001"));
        a.apply(&Action::WorkshopSaveList { id: None }).unwrap();
        assert_eq!(
            a.lists.kept.len(),
            2,
            "same collection replaces its own list"
        );
        a.lists.read(None);
        assert_eq!(
            a.lists
                .find("Fixture Collection 2")
                .unwrap()
                .collection
                .as_deref(),
            Some("3000000001"),
            "collection provenance survives a disk read"
        );
        a.apply(&Action::WorkshopSaveList { id: None }).unwrap();
        assert_eq!(a.lists.kept.len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_collection_list_round_trips_and_resolves_once_its_mods_install() {
        let root =
            std::env::temp_dir().join(format!("rimhub-collection-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut a = App::demo();
        a.lists = Lists::at(Some(root.join("RimHub")), None);
        a.apply(&Action::WorkshopKeyKeep {
            key: Some(crate::workshop::Secret("made-up".into())),
        })
        .unwrap();
        a.apply(&Action::WorkshopSwitch {
            switch: crate::workshop::Switch::Collections,
            on: Some(true),
        })
        .unwrap();
        // Install one of the collection's two items (the second one), so it maps by Workshop ID
        // to its package ID while the other stays a `steam:<id>` entry.
        a.apply(&Action::DownloadsPaste {
            text: "3100000003".into(),
        })
        .unwrap();
        a.apply(&Action::DownloadsStart).unwrap();
        let installed =
            installed_by_workshop(&a, "3100000003").expect("the second collection item installed");
        let installed_id = id_of(a.mods.get(installed).unwrap());

        a.apply(&Action::WorkshopSelect {
            id: Some("3000000001".into()),
        })
        .unwrap();
        a.apply(&Action::WorkshopSaveList { id: None }).unwrap();
        let list = a.lists.find("Fixture Collection").unwrap().clone();
        assert_eq!(
            list.ids,
            vec!["steam:3100000001".into(), installed_id.clone()]
        );
        let on_disk = kept::load(&root.join("RimHub"), "Fixture Collection").unwrap();
        assert_eq!(
            on_disk, list.ids,
            "steam: entries round-trip in the list file"
        );

        let before = active_ids(&a);
        a.apply(&Action::ListAddToOrder {
            name: "Fixture Collection".into(),
        })
        .unwrap();
        assert_eq!(
            a.lists.pending_add.as_ref().unwrap().missing,
            ["steam:3100000001"]
        );
        assert_eq!(
            active_ids(&a),
            before
                .iter()
                .cloned()
                .chain([installed_id.clone()])
                .collect::<Vec<_>>()
        );
        let undo_after_add = a.mods.undo_len();
        let after_add = active_ids(&a);
        a.apply(&Action::ListQueueMissing).unwrap();
        assert_eq!(a.lists.pending_add.as_ref().unwrap().missing.len(), 1);
        a.apply(&Action::DownloadsStart).unwrap();
        assert!(a.lists.pending_add.is_none());
        assert!(a.lists.missing.is_empty());
        assert_eq!(
            a.mods.undo_len(),
            undo_after_add + 1,
            "landing one undo step"
        );
        let resolved = a.lists.find("Fixture Collection").unwrap().clone();
        assert_eq!(resolved.ids.len(), 2);
        assert!(resolved.ids.iter().all(|id| !id.starts_with("steam:")));
        assert_eq!(resolved.ids[1], installed_id);
        assert_eq!(
            kept::load(&root.join("RimHub"), "Fixture Collection").unwrap(),
            resolved.ids
        );
        assert_eq!(
            active_ids(&a),
            after_add
                .iter()
                .cloned()
                .chain([resolved.ids[0].clone()])
                .collect::<Vec<_>>()
        );
        a.apply(&Action::Undo).unwrap();
        assert_eq!(
            active_ids(&a),
            after_add,
            "undo takes back only the landing"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
