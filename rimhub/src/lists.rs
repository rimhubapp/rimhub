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

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use rimstack_core::kept::lists as kept;
use rimstack_core::mods::list::Mod;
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
}

/// A change for the disk, done in the order asked.
enum Job {
    Save {
        name: String,
        ids: Vec<String>,
    },
    Delete {
        name: String,
    },
    Rename {
        from: String,
        to: String,
        ids: Vec<String>,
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
    /// The last list exported as text, waiting for the window to put it on the clipboard.
    pub exported: Option<String>,
    reading: Option<Receiver<Vec<Kept>>>,
    writer: Option<Writer>,
}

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

/// Blocks on the disk: RimHub's lists first, so a RimStack list of the same name gives way.
fn read_all(own: Option<PathBuf>, rimstack: Option<PathBuf>) -> Vec<Kept> {
    let mut found: Vec<Kept> = Vec::new();
    for (dir, from) in [(own, Origin::RimHub), (rimstack, Origin::RimStack)] {
        let Some(dir) = dir else { continue };
        for saved in kept::all(&dir) {
            let taken = found.iter().any(|k| same(&k.name, &saved.name));
            if let (false, Ok(ids)) = (taken, kept::load(&dir, &saved.name)) {
                found.push(Kept {
                    name: saved.name,
                    ids,
                    from,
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
        Job::Save { name, ids } => kept::save(dir, &name, &ids).map_err(e),
        Job::Delete { name } => kept::delete(dir, &name).map_err(e),
        Job::Rename { from, to, ids } => {
            // One file already: writing it again is the whole rename.
            if file_name(&from) == file_name(&to) {
                return kept::save(dir, &to, &ids).map_err(e);
            }
            // Names that differ only in case may share a file (Windows, macOS): the old one goes
            // first, or deleting it would take the new one with it.
            if file_name(&from).to_lowercase() == file_name(&to).to_lowercase() {
                kept::delete(dir, &from).map_err(e)?;
                return kept::save(dir, &to, &ids).map_err(e);
            }
            // Otherwise the new one is written before the old one goes, so a failure loses nothing.
            kept::save(dir, &to, &ids).map_err(e)?;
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
        if let Some(rx) = &self.reading
            && let Ok(read) = rx.try_recv()
        {
            self.reading = None;
            self.landed(read);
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
        (changed, failed)
    }

    /// Keeps `ids` as `name`, replacing RimHub's list of that name.
    pub fn keep(
        &mut self,
        name: &str,
        ids: Vec<String>,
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
            },
            waker,
        )?;
        self.kept.retain(|k| !same(&k.name, name));
        self.kept.push(Kept {
            name: name.into(),
            ids,
            from: Origin::RimHub,
        });
        self.kept.sort_by_key(|k| k.name.to_lowercase());
        self.chosen = Some(name.into());
        Ok(())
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

/// Makes the mods `ids` name (those installed, in that order) the load order, as one step undo
/// takes back; false when that's the load order already. A list the player didn't pick by name.
pub fn use_ids(app: &mut App, ids: &[String]) -> bool {
    let found = by_id(app);
    let mut order = Vec::new();
    for id in ids {
        if let Some(&uid) = found.get(&rimstack_core::rimworld::id::fold(id))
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

/// The list as text, in the format RimStack and RimSort share lists in.
fn listing(app: &App, ids: &[String]) -> String {
    let found = by_id(app);
    let entries: Vec<share::Entry> = ids
        .iter()
        .map(|id| {
            let m = found.get(id).and_then(|&u| app.mods.get(u));
            let installed = m.and_then(|m| m.installed).and_then(|i| {
                let game = app.game.as_ref()?;
                game.library.get(i)
            });
            match (installed, m) {
                (Some(i), _) => share::Entry {
                    package_id: id.clone(),
                    ..share::Entry::of(i)
                },
                (None, Some(m)) => share::Entry {
                    name: m.name.clone(),
                    package_id: id.clone(),
                    url: None,
                },
                (None, None) => share::Entry {
                    name: id.clone(),
                    package_id: id.clone(),
                    url: None,
                },
            }
        })
        .collect();
    let version = app
        .game
        .as_ref()
        .map(|g| g.library.game_version.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "unknown".into());
    share::listing(&version, &entries)
}

/// Handles the list actions for `App::run`.
/// The load order as text, as it's copied and shared.
pub fn order_listing(app: &App) -> String {
    listing(app, &active_ids(app))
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
            let list = named(app, name)?.clone();
            let found = by_id(app);
            let mut order = Vec::new();
            let mut missing = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for id in &list.ids {
                let key = rimstack_core::rimworld::id::fold(id);
                if key.is_empty() || !seen.insert(key.clone()) {
                    return Err(crate::tr!("Invalid or duplicate package ID: {}", id));
                }
                match found.get(&key) {
                    Some(&uid) => order.push(uid),
                    None => missing.push(id.clone()),
                }
            }
            app.lists.chosen = Some(list.name.clone());
            app.lists.missing = missing.clone();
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
                    .map(|id| app.mods.missing_name(id))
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
                },
                waker.as_ref(),
            )?;
            for k in &mut app.lists.kept {
                if same(&k.name, &list.name) {
                    k.name = to.into();
                }
            }
            app.lists.kept.sort_by_key(|k| k.name.to_lowercase());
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
            let n = ids.len();
            app.lists.exported = Some(listing(app, &ids));
            crate::tr_count!(
                n,
                "{} as text ({} mod), in the format RimStack and RimSort share",
                "{} as text ({} mods), in the format RimStack and RimSort share",
                title,
                n
            )
        }
        Action::ListNew { expansions } => return start_fresh(app, *expansions),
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
            app.lists.keep(&list.name, ids, waker.as_ref())?;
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
}
