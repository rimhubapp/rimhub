//! Moving mods' folders to the Recycle Bin: a duplicate local copy from Copies in Details, or the
//! selected local mods from the selection bar.
//!
//! This is the one place RimHub removes anything from the game's folders, so it is narrow on
//! purpose: only a folder in the game's own `Mods` folder (never the Workshop's or the game's
//! own `Data`), only when neither RimHub's load order nor the saved `ModsConfig.xml` uses it, and
//! only after the player confirms (or turned the selection's question off in Settings' terms,
//! with "Don't show this again"). A duplicate copy also needs another installed copy of the same
//! package to stay. The folder goes to the system Recycle Bin (the `trash` crate, as RimStack does
//! it), never deleted outright, so restoring it there is the undo.
//!
//! Everything is checked twice: when asked (to show the button and the question) and again on
//! the worker thread right before each move, against the disk, since the folder or the saved load
//! order may have changed meanwhile. The path must be a real folder (no link or junction) whose
//! canonical parent is the canonical `Mods` folder, and must not overlap the Workshop folder or
//! the game's config.
//!
//! Confirming hides the mods at once (`Mods::set_pending` under [`PENDING`]), so they leave both
//! lists, the filter and `App::find` in the same frame. One thread then moves them one after
//! another, reporting each; a mod whose move fails comes back, said in the status bar. When the
//! queue is done the library is read again on the same thread and taken in `poll`; until a rescan
//! no longer finds a folder its mod stays hidden.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use rimstack_core::mods::library::Library;
use rimstack_core::rimworld::paths::{Paths, Source};
use rimstack_core::rimworld::{about, id::fold, modsconfig};
use rimstack_core::sources::maintenance;

use crate::app::{Action, App};
use crate::model::Side;
use crate::prefs::Asked;

/// What `Mods`' pending set calls the mods on their way to the Recycle Bin.
pub const PENDING: &str = "recycle";

/// What moves a folder to the bin: the system's Recycle Bin, or a stand-in in tests.
type Bin = fn(&Path) -> Result<(), trash::Error>;

/// What the worker says: each mod as it's tried, then the library read afterwards with its
/// stamp (`None` when it couldn't be read).
enum Said {
    One {
        uid: u32,
        name: String,
        result: Result<(), String>,
    },
    // Boxed: a library is large, and the other message is sent once per mod.
    Done(Box<Option<(Library, u64)>>),
}

/// Where the question was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    /// Copies in Details: one local copy, with another installed copy that stays.
    Copy,
    /// The selection bar: the selected local mods.
    Selection,
}

/// A question being asked.
pub struct Prompt {
    pub from: From,
    /// The mods to move, with what was checked when asking.
    jobs: Vec<(u32, Job)>,
    /// Selected mods that stay, by name: Workshop mods, the game's own, active ones.
    pub kept: Vec<String>,
    /// "Don't show this again" is ticked (view state until the question is answered).
    pub dont_ask: bool,
}

impl Prompt {
    /// The mods to move, by name.
    pub fn names(&self) -> Vec<String> {
        self.jobs.iter().map(|(_, job)| job.name.clone()).collect()
    }
}

pub struct Removal {
    prompt: Option<Prompt>,
    pending: Option<Receiver<Said>>,
    bin: Bin,
    /// The queue running: how many are done, of how many.
    pub progress: (usize, usize),
    /// The running or last queue's results, by mod name.
    pub results: Vec<(String, Result<(), String>)>,
}

impl Default for Removal {
    fn default() -> Self {
        Removal {
            prompt: None,
            pending: None,
            bin: |path| trash::delete(path),
            progress: (0, 0),
            results: Vec::new(),
        }
    }
}

/// Everything the worker needs, taken from the library when asking. Confirming refuses unless
/// the same job still comes out of the current library.
#[derive(PartialEq)]
struct Job {
    game: PathBuf,
    root: PathBuf,
    path: PathBuf,
    workshop: Option<PathBuf>,
    config: PathBuf,
    home: PathBuf,
    paths: Paths,
    package: String,
    /// For a duplicate copy, the other installed copies' folders: one must still be there with
    /// the same package. `None` for a selected mod, which goes whatever else is installed.
    alternatives: Option<Vec<PathBuf>>,
    name: String,
}

impl Job {
    /// How the status bar names what's moved.
    fn what(&self) -> &'static str {
        if self.alternatives.is_some() {
            "the local copy"
        } else {
            "the mod"
        }
    }
}

impl Removal {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// The question to show in the Copies block of one of `copies`, while it's being asked.
    pub fn prompt(&self, copies: &[u32]) -> Option<String> {
        let prompt = self.prompt.as_ref().filter(|p| p.from == From::Copy)?;
        let (uid, job) = prompt.jobs.first()?;
        copies.contains(uid).then(|| {
            format!(
                "Move {} ({}) to the Recycle Bin? The other copy stays. To undo, restore the \
                 folder from the Recycle Bin.",
                job.name,
                job.path.display()
            )
        })
    }

    /// The selection's question, while it's being asked.
    pub fn asking(&self) -> Option<&Prompt> {
        self.prompt.as_ref().filter(|p| p.from == From::Selection)
    }

    /// Ticks or clears "Don't show this again" on the question being asked.
    pub fn tick(&mut self) {
        if let Some(prompt) = &mut self.prompt {
            prompt.dont_ask = !prompt.dont_ask;
        }
    }
}

/// The removal of `uid`, when it's allowed: an installed local mod in the game's `Mods` folder,
/// outside RimHub's load order and the saved one; for a duplicate `copy`, one with another
/// installed copy.
fn job(s: &App, uid: u32, copy: bool) -> Option<Job> {
    let m = s.mods.get(uid)?;
    let game = s.game.as_ref()?;
    let installed = game.library.get(m.installed?)?;
    if installed.source != Source::Local
        || s.mods.place(uid)?.0 != Side::Inactive
        || (copy && s.copies_of(uid).is_empty())
    {
        return None;
    }
    let package = fold(&installed.about.as_ref().ok()?.package_id);
    // A plain package ID in the saved order is the local copy (a Workshop one is `_steam`).
    if game.saved_ids.iter().any(|id| fold(id) == package) {
        return None;
    }
    let alternatives = copy.then(|| {
        s.copies_of(uid)
            .into_iter()
            .filter_map(|other| {
                let m = s.mods.get(other)?;
                Some(game.library.get(m.installed?)?.path.clone())
            })
            .collect()
    });
    Some(Job {
        game: game.game_dir.clone()?,
        root: game.paths.local_mods()?,
        path: installed.path.clone(),
        workshop: game.paths.workshop.clone(),
        config: game.config.clone(),
        home: game.home.clone(),
        paths: game.paths.clone(),
        package,
        alternatives,
        name: m.name.clone(),
    })
}

/// Whether Details offers "Remove local copy" for `uid`.
pub fn available(s: &App, uid: u32) -> bool {
    !s.copy_removal.busy() && job(s, uid, true).is_some()
}

/// How many of `uids` the selection bar's "Move to the Recycle Bin" would move.
pub fn movable(s: &App, uids: &[u32]) -> usize {
    if s.game.is_none() || s.copy_removal.busy() {
        return 0;
    }
    uids.iter().filter(|&&u| job(s, u, false).is_some()).count()
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::CopyRemoveCancel | Action::RecycleCancel => {
            let from = s.copy_removal.prompt.take().map(|p| p.from);
            Ok(match from {
                Some(From::Selection) => crate::language::tr("Kept the mods.").into(),
                _ => crate::language::tr("Kept the local copy.").into(),
            })
        }
        Action::CopyRemoveAsk { name } => {
            s.copy_removal.prompt = None;
            let uid = s
                .find(name)
                .ok_or_else(|| crate::tr!("No mod is named {}.", format!("{name:?}")))?;
            let candidate = job(s, uid, true).filter(|_| !s.copy_removal.busy()).ok_or(
                "Only a local copy that has another installed copy, and is in neither the load \
                 order nor the saved one, can be moved to the Recycle Bin.",
            )?;
            s.copy_removal.prompt = Some(Prompt {
                from: From::Copy,
                jobs: vec![(uid, candidate)],
                kept: Vec::new(),
                dont_ask: false,
            });
            Ok(
                crate::language::tr("Confirm the move to the Recycle Bin in the Copies section.")
                    .into(),
            )
        }
        Action::RecycleAsk { mods } => {
            s.copy_removal.prompt = None;
            if s.copy_removal.busy() {
                return Err(crate::language::tr(
                    "Wait for the mods being moved to the Recycle Bin.",
                )
                .into());
            }
            let mut uids = Vec::new();
            for name in mods {
                let uid = s
                    .find(name)
                    .ok_or_else(|| crate::tr!("No mod is named {}.", format!("{name:?}")))?;
                if !uids.contains(&uid) {
                    uids.push(uid);
                }
            }
            let (mut jobs, mut kept) = (Vec::new(), Vec::new());
            for uid in uids {
                match job(s, uid, false) {
                    Some(job) => jobs.push((uid, job)),
                    None => kept.extend(s.mods.get(uid).map(|m| m.name.clone())),
                }
            }
            if jobs.is_empty() {
                return Err(
                    "Only inactive local mods in the game's Mods folder can be moved to \
                            the Recycle Bin; Workshop mods are unsubscribed instead."
                        .into(),
                );
            }
            let n = jobs.len();
            s.copy_removal.prompt = Some(Prompt {
                from: From::Selection,
                jobs,
                kept,
                dont_ask: false,
            });
            if !s.settings.prefs.asks(Asked::Recycle) {
                return confirm(s, false);
            }
            Ok(crate::tr_n!(
                n,
                "Confirm moving {} mod to the Recycle Bin.",
                "Confirm moving {} mods to the Recycle Bin."
            ))
        }
        Action::AskFirst { what, on } => {
            if s.settings.prefs.set_asks(*what, *on) {
                s.settings.changed();
            }
            Ok(match (what, on) {
                (Asked::Recycle, true) => "RimHub asks before moving mods to the Recycle Bin",
                (Asked::Recycle, false) => {
                    "RimHub moves mods to the Recycle Bin without asking first"
                }
            }
            .into())
        }
        Action::CopyRemoveConfirm => confirm(s, false),
        Action::RecycleConfirm { dont_ask_again } => confirm(s, *dont_ask_again),
        _ => unreachable!("only Recycle Bin actions reach here"),
    }
}

/// Answers the question asked: checks each mod again, hides them all at once and starts the
/// queue.
fn confirm(s: &mut App, dont_ask_again: bool) -> Result<String, String> {
    let prompt = s
        .copy_removal
        .prompt
        .take()
        .ok_or(crate::language::tr("Choose a local copy to remove first."))?;
    let copy = prompt.from == From::Copy;
    if !copy
        && (dont_ask_again || prompt.dont_ask)
        && s.settings.prefs.set_asks(Asked::Recycle, false)
    {
        s.settings.changed();
    }
    let refused = if copy {
        "The local copy can't be moved right now. Check the Copies section again."
    } else {
        "The mods can't be moved right now. Select them and try again."
    };
    if s.copy_removal.busy() || s.is_saving() {
        return Err(refused.into());
    }
    let total = prompt.jobs.len();
    let jobs: Vec<(u32, Job)> = prompt
        .jobs
        .into_iter()
        .filter(|(uid, chosen)| job(s, *uid, copy).as_ref() == Some(chosen))
        .collect();
    if jobs.is_empty() || (copy && jobs.len() != total) {
        return Err(refused.into());
    }
    // Scripted and headless runs may point at a real install; only a person at the window
    // moves folders.
    let waker = s
        .waker
        .clone()
        .filter(|_| !rune::is_headless())
        .ok_or(if copy {
            "Moving a local copy to the Recycle Bin needs an open RimHub window."
        } else {
            "Moving mods to the Recycle Bin needs an open RimHub window."
        })?;
    let bin = s.copy_removal.bin;
    let (home, paths) = (jobs[0].1.home.clone(), jobs[0].1.paths.clone());
    let uids: Vec<u32> = jobs.iter().map(|(uid, _)| *uid).collect();
    let (send, recv) = mpsc::channel();
    let locale = crate::language::current_locale();
    std::thread::Builder::new()
        .name("recycle-mods".into())
        .spawn(move || {
            crate::language::install(Some(locale));
            for (uid, job) in jobs {
                let result = recycle(&job, bin).map(|_| ());
                let name = job.name;
                if send.send(Said::One { uid, name, result }).is_err() {
                    return;
                }
                waker();
            }
            let fresh = crate::game::Game::load(home, &paths)
                .ok()
                .map(|game| (game.library, game.mod_stamp));
            let _ = send.send(Said::Done(Box::new(fresh)));
            waker();
        })
        .map_err(|err| crate::tr!("Couldn't start moving to the Recycle Bin: {}", err))?;
    // Gone from the lists in this frame; back only if its move fails.
    let mut hidden = s.mods.pending(PENDING);
    hidden.extend(uids.iter().copied());
    s.mods.set_pending(PENDING, hidden);
    s.copy_removal.pending = Some(recv);
    s.copy_removal.progress = (0, uids.len());
    s.copy_removal.results.clear();
    Ok(match uids.as_slice() {
        [_] if copy => crate::language::tr("Moving the local copy to the Recycle Bin…").into(),
        [one] => crate::tr!(
            "Moving {} to the Recycle Bin…",
            s.mods.get(*one).map_or("the mod", |m| m.name.as_str())
        ),
        many => crate::tr!("Moving {} mods to the Recycle Bin…", many.len()),
    })
}

/// Takes what the worker said: each mod's result, then the library read after the moves.
pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    loop {
        let Some(pending) = &s.copy_removal.pending else {
            return changed;
        };
        let said = match pending.try_recv() {
            Ok(said) => said,
            Err(TryRecvError::Empty) => return changed,
            Err(TryRecvError::Disconnected) => {
                s.copy_removal.pending = None;
                s.mods.set_pending(PENDING, Default::default());
                s.notice =
                    crate::language::tr("Moving to the Recycle Bin stopped unexpectedly.").into();
                return true;
            }
        };
        changed = true;
        match said {
            Said::One { uid, name, result } => {
                s.copy_removal.progress.0 += 1;
                let (done, total) = s.copy_removal.progress;
                s.notice = match &result {
                    Err(why) => {
                        // It stays installed: show it again.
                        let mut hidden = s.mods.pending(PENDING);
                        hidden.remove(&uid);
                        s.mods.set_pending(PENDING, hidden);
                        if total == 1 {
                            why.clone()
                        } else {
                            crate::tr!("Couldn't move {} to the Recycle Bin: {}", name, why)
                        }
                    }
                    Ok(()) if total > 1 => {
                        crate::tr!("Moved {} of {} mods to the Recycle Bin…", done, total)
                    }
                    Ok(()) => s.notice.clone(),
                };
                s.copy_removal.results.push((name, result));
            }
            Said::Done(fresh) => {
                s.copy_removal.pending = None;
                if let Some((library, stamp)) = *fresh
                    && s.game.is_some()
                {
                    crate::live::take_library(s, library, stamp);
                    // What the new library still has wasn't moved after all.
                    s.mods.set_pending(PENDING, Default::default());
                }
                s.notice = summary(&s.copy_removal.results);
            }
        }
    }
}

/// The status bar's sentence for a finished queue.
fn summary(results: &[(String, Result<(), String>)]) -> String {
    let failed: Vec<&(String, Result<(), String>)> =
        results.iter().filter(|(_, r)| r.is_err()).collect();
    let moved = results.len() - failed.len();
    match (results, failed.first()) {
        ([(name, Ok(()))], _) => {
            crate::tr!(
                "Moved {} to the Recycle Bin. To undo, restore it from there.",
                name
            )
        }
        ([(_, Err(why))], _) => why.clone(),
        (_, None) => {
            crate::tr!(
                "Moved {} mods to the Recycle Bin. To undo, restore them from there.",
                moved
            )
        }
        (_, Some((name, why))) => {
            let why = why.as_ref().err().map_or("", |w| w.as_str());
            let mut said = crate::tr!(
                "Moved {} of {} mods to the Recycle Bin; {} not moved: {}: {}",
                moved,
                results.len(),
                failed.len(),
                name,
                why
            );
            if failed.len() > 1 {
                said += &crate::tr!(" (and {} more)", failed.len() - 1);
            }
            said
        }
    }
}

/// A real folder: not a symbolic link, nor (on Windows) a junction or other reparse point.
pub(crate) fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return false;
            }
        }
        meta.is_dir() && !meta.file_type().is_symlink()
    })
}

/// The folder to move, canonical, when it's a real folder directly inside the game's own `Mods`
/// folder and overlaps neither the Workshop folder nor the game's config.
fn safe_path(job: &Job) -> Option<PathBuf> {
    if !job.root.is_absolute()
        || job.root != job.game.join("Mods")
        || job.path.parent()? != job.root
        || !plain_dir(&job.path)
    {
        return None;
    }
    let path = job.path.canonicalize().ok()?;
    let root = job.root.canonicalize().ok()?;
    if path.parent()? != root || path == root {
        return None;
    }

    // A custom Workshop or configuration path may overlap the local Mods folder.
    for protected in job.workshop.iter().chain(std::iter::once(&job.config)) {
        if protected.starts_with(&job.path) || job.path.starts_with(protected) {
            return None;
        }
        if let Some(existing) = protected.ancestors().find_map(|p| p.canonicalize().ok())
            && (existing.starts_with(&path)
                || protected.canonicalize().is_ok_and(|p| path.starts_with(p)))
        {
            return None;
        }
    }
    Some(path)
}

/// Checks everything again against the disk, then moves the folder with `bin`.
fn recycle(job: &Job, bin: Bin) -> Result<String, String> {
    let what = job.what();
    if maintenance::game_running(&job.game, &job.home) {
        return Err(crate::tr!("Close RimWorld before moving {}.", what));
    }
    let saved = modsconfig::read(&job.config)
        .map_err(|err| crate::tr!("Couldn't check the saved load order: {}", err))?;
    if saved.active.iter().any(|id| fold(id) == job.package) {
        return Err(if job.alternatives.is_some() {
            crate::language::tr(
                "The local copy is in the saved load order. Choose another copy and save first.",
            )
            .into()
        } else {
            crate::language::tr("The mod is in the saved load order. Remove it and save first.")
                .into()
        });
    }

    let path = safe_path(job).ok_or(crate::tr!(
        "{} must be a real folder directly inside the game's Mods folder.",
        if job.alternatives.is_some() {
            "The local copy"
        } else {
            "The mod"
        }
    ))?;
    if !matches_package(&path, &job.package) {
        return Err(crate::language::tr(
            "The mod's folder has changed. Wait for RimHub to refresh before trying again.",
        )
        .into());
    }
    if let Some(alternatives) = &job.alternatives
        && !alternatives.iter().any(|other| {
            other.canonicalize().is_ok_and(|other| {
                !other.starts_with(&path) && matches_package(&other, &job.package)
            })
        })
    {
        return Err(crate::language::tr(
            "No other installed copy was found, so the local folder was kept.",
        )
        .into());
    }
    bin(&path).map_err(|err| crate::tr!("Couldn't move {} to the Recycle Bin: {}", what, err))?;
    Ok(crate::tr!(
        "Moved {} to the Recycle Bin. To undo, restore it from there.",
        job.name
    ))
}

fn matches_package(path: &Path, package: &str) -> bool {
    about::locate(path)
        .and_then(|file| fs::read(file).ok())
        .and_then(|bytes| about::parse(&bytes).ok())
        .is_some_and(|info| fold(&info.package_id) == package)
}

/// A job naming no real folder, for scenes: confirming it is refused.
fn made_up(name: &str, folder: &str, copy: bool) -> Job {
    Job {
        game: PathBuf::new(),
        root: PathBuf::new(),
        path: PathBuf::from(format!("RimWorld/Mods/{folder}")),
        workshop: None,
        config: PathBuf::new(),
        home: PathBuf::new(),
        paths: Paths::default(),
        package: String::new(),
        alternatives: copy.then(Vec::new),
        name: name.into(),
    }
}

/// Shows the question for a made-up mod, for the `copies-remove` scene.
pub fn preview(s: &mut App, uid: u32) {
    let Some(m) = s.mods.get(uid) else { return };
    s.copy_removal.prompt = Some(Prompt {
        from: From::Copy,
        jobs: vec![(uid, made_up(&m.name, "LocalCopy", true))],
        kept: Vec::new(),
        dont_ask: false,
    });
}

/// Shows the selection's question for made-up mods, `kept` of them staying, for the
/// `multi-select-recycle` scene.
pub fn preview_selection(s: &mut App, uids: &[u32], kept: usize) {
    let (stay, go) = uids.split_at(kept.min(uids.len()));
    let name = |u: &u32| s.mods.get(*u).map(|m| m.name.clone()).unwrap_or_default();
    s.copy_removal.prompt = Some(Prompt {
        from: From::Selection,
        jobs: go
            .iter()
            .map(|u| (*u, made_up(&name(u), &format!("Local{u}"), false)))
            .collect(),
        kept: stay.iter().map(name).collect(),
        dont_ask: false,
    });
}

/// The question and the queue for `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let r = &s.copy_removal;
    serde_json::json!({
        "asking": r.prompt.as_ref().map(|p| serde_json::json!({
            "from": format!("{:?}", p.from), "mods": p.names(), "kept": p.kept, "dont_ask": p.dont_ask,
        })),
        "asks_first": s.settings.prefs.asks(Asked::Recycle),
        "busy": r.busy(),
        "progress": [r.progress.0, r.progress.1],
        "hidden": s.mods.pending(PENDING).len(),
        "results": r.results.iter().map(|(name, result)| serde_json::json!({
            "mod": name, "moved": result.is_ok(), "why": result.as_ref().err(),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{game::Game, model::Mods};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn write_mod(folder: &Path, name: &str, package: &str) {
        fs::create_dir_all(folder.join("About")).unwrap();
        fs::write(
            folder.join("About/About.xml"),
            format!(
                "<ModMetaData><name>{name}</name><packageId>{package}</packageId></ModMetaData>"
            ),
        )
        .unwrap();
    }

    /// A throwaway game with a local copy and a Workshop copy of `test.copy`, neither active.
    fn fixture() -> (tempfile::TempDir, App, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            game: Some(temp.path().join("RimWorld")),
            workshop: Some(temp.path().join("Workshop")),
            config: Some(temp.path().join("Settings")),
            ..Default::default()
        };
        fs::create_dir_all(temp.path().join("RimWorld/Data")).unwrap();
        let local = paths.local_mods().unwrap().join("LocalCopy");
        write_mod(&local, "Local copy", "test.copy");
        write_mod(
            &paths.workshop.as_ref().unwrap().join("123456789"),
            "Workshop copy",
            "test.copy",
        );
        let config = paths.mods_config().unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "<ModsConfigData><activeMods/></ModsConfigData>").unwrap();
        let game = Game::load(temp.path().to_path_buf(), &paths).unwrap();
        let mut app = App::with(
            Mods::new(game.library.active.clone(), game.library.inactive.clone()),
            "fixture",
        );
        app.game = Some(game);
        (temp, app, local)
    }

    fn ask(name: &str) -> Action {
        Action::CopyRemoveAsk { name: name.into() }
    }

    /// Stands in for the Recycle Bin: moves the folder to `<temp>/Bin`, next to the game.
    fn fake_bin(path: &Path) -> Result<(), trash::Error> {
        let bin = path.parent().unwrap().parent().unwrap().parent().unwrap();
        let bin = bin.join("Bin");
        fs::create_dir_all(&bin).unwrap();
        fs::rename(path, bin.join(path.file_name().unwrap())).unwrap();
        Ok(())
    }

    fn no_bin(_: &Path) -> Result<(), trash::Error> {
        panic!("nothing may be moved here")
    }

    #[test]
    fn removal_requires_confirmation_and_a_window() {
        let (_temp, mut app, local) = fixture();
        app.copy_removal.bin = no_bin;
        assert!(
            app.apply(&Action::CopyRemoveConfirm).is_err(),
            "nothing asked"
        );
        assert!(app.apply(&ask("Workshop copy")).is_err(), "Workshop copy");
        app.apply(&ask("Local copy")).unwrap();
        assert!(
            app.copy_removal
                .prompt(&[app.find("Local copy").unwrap()])
                .is_some()
        );
        app.apply(&Action::CopyRemoveCancel).unwrap();
        assert!(app.apply(&Action::CopyRemoveConfirm).is_err(), "cancelled");
        app.apply(&ask("Local copy")).unwrap();
        assert!(app.apply(&Action::CopyRemoveConfirm).is_err(), "no window");
        assert!(local.exists());
    }

    #[test]
    fn a_copy_in_either_load_order_is_refused() {
        let (_temp, mut app, local) = fixture();
        app.copy_removal.bin = no_bin;
        app.apply(&Action::Activate {
            name: "Local copy".into(),
        })
        .unwrap();
        assert!(app.apply(&ask("Local copy")).is_err(), "in RimHub's order");
        app.apply(&Action::Undo).unwrap();
        app.game.as_mut().unwrap().saved_ids = vec!["Test.Copy".into()];
        assert!(app.apply(&ask("Local copy")).is_err(), "in the saved order");
        // Asked before it was activated: confirming notices the change.
        app.game.as_mut().unwrap().saved_ids.clear();
        app.apply(&ask("Local copy")).unwrap();
        app.apply(&Action::Activate {
            name: "Local copy".into(),
        })
        .unwrap();
        app.waker = Some(Arc::new(|| {}));
        assert!(app.apply(&Action::CopyRemoveConfirm).is_err());
        assert!(local.exists());
    }

    #[test]
    fn confirming_moves_only_the_local_copy_and_refreshes_the_library() {
        let (temp, mut app, local) = fixture();
        app.copy_removal.bin = fake_bin;
        app.waker = Some(Arc::new(|| {}));
        let workshop = temp.path().join("Workshop/123456789");
        app.apply(&ask("Local copy")).unwrap();
        app.apply(&Action::CopyRemoveConfirm).unwrap();
        assert!(app.copy_removal.busy());
        assert!(app.find("Local copy").is_none());
        assert!(app.apply(&Action::Save).is_err(), "no save while moving");
        let start = Instant::now();
        while !poll(&mut app) {
            assert!(start.elapsed() < Duration::from_secs(10), "worker answers");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.notice.contains("Recycle Bin"), "{}", app.notice);
        assert!(!local.exists());
        assert!(temp.path().join("Bin/LocalCopy/About/About.xml").exists());
        assert!(workshop.join("About/About.xml").exists());
        assert!(
            app.find("Local copy").is_none(),
            "the library was read again"
        );
        assert!(app.find("Workshop copy").is_some());
    }

    #[test]
    fn the_worker_checks_the_disk_before_moving() {
        let (temp, app, local) = fixture();
        let mut job = job(&app, app.find("Local copy").unwrap(), true).unwrap();
        let fine: Bin = |path| {
            assert!(path.ends_with("LocalCopy"));
            Ok(())
        };
        assert!(recycle(&job, fine).is_ok());

        // Saved by the game or another tool since asking.
        fs::write(
            &job.config,
            "<ModsConfigData><activeMods><li>TEST.COPY</li></activeMods></ModsConfigData>",
        )
        .unwrap();
        assert!(recycle(&job, no_bin).is_err());
        fs::write(
            &job.config,
            "<ModsConfigData><activeMods/></ModsConfigData>",
        )
        .unwrap();

        // The other copy went away since asking.
        let workshop = job.alternatives.clone();
        job.alternatives = Some(vec![temp.path().join("Workshop/gone")]);
        assert!(recycle(&job, no_bin).is_err());
        job.alternatives = workshop;

        // Another mod now sits in the folder.
        write_mod(&local, "Local copy", "someone.else");
        assert!(recycle(&job, no_bin).is_err());
        assert!(local.exists());
    }

    #[test]
    fn only_a_real_folder_directly_inside_mods_is_allowed() {
        let (temp, app, local) = fixture();
        let mut job = job(&app, app.find("Local copy").unwrap(), true).unwrap();
        assert!(safe_path(&job).is_some());
        let root = job.root.clone();
        let refused = |job: &mut Job, path: PathBuf| {
            job.path = path;
            assert!(safe_path(job).is_none(), "{}", job.path.display());
        };
        refused(&mut job, temp.path().join("Workshop/123456789"));
        refused(&mut job, temp.path().join("RimWorld/Data"));
        refused(&mut job, temp.path().join("RimWorld"));
        refused(&mut job, root.clone());
        refused(&mut job, local.join("About"));
        refused(&mut job, root.join("Missing"));
        // `..` names a folder outside Mods while its parent looks like Mods.
        refused(&mut job, root.join("..").join("Data"));
        refused(&mut job, root.join("LocalCopy/../../Data"));
        // A Workshop folder set up inside the local one.
        job.path = local.clone();
        job.workshop = Some(local.join("NestedWorkshop"));
        assert!(safe_path(&job).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_out_of_mods_is_refused() {
        let (temp, app, _local) = fixture();
        let mut job = job(&app, app.find("Local copy").unwrap(), true).unwrap();
        let outside = temp.path().join("Outside");
        write_mod(&outside, "Local copy", "test.copy");
        let linked = job.root.join("Linked");
        // Junctions need no special rights, unlike symbolic links on Windows.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&linked)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        job.path = linked.clone();
        assert!(safe_path(&job).is_none());
        assert!(recycle(&job, no_bin).is_err());
        assert!(outside.join("About/About.xml").exists());
        fs::remove_dir(&linked).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_mods_is_refused() {
        let (temp, app, _local) = fixture();
        let mut job = job(&app, app.find("Local copy").unwrap(), true).unwrap();
        let outside = temp.path().join("Outside");
        write_mod(&outside, "Local copy", "test.copy");
        let linked = job.root.join("Linked");
        std::os::unix::fs::symlink(&outside, &linked).unwrap();
        job.path = linked;
        assert!(safe_path(&job).is_none());
        assert!(recycle(&job, no_bin).is_err());
    }

    /// A throwaway game with three local mods (`Hats`, `Boots`, `Roads`) and a Workshop mod,
    /// none active and none installed twice.
    fn several() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            game: Some(temp.path().join("RimWorld")),
            workshop: Some(temp.path().join("Workshop")),
            config: Some(temp.path().join("Settings")),
            ..Default::default()
        };
        fs::create_dir_all(temp.path().join("RimWorld/Data")).unwrap();
        for name in ["Hats", "Boots", "Roads"] {
            let folder = paths.local_mods().unwrap().join(name);
            write_mod(&folder, name, &format!("test.{}", name.to_lowercase()));
        }
        write_mod(
            &paths.workshop.as_ref().unwrap().join("222222222"),
            "Lamps",
            "test.lamps",
        );
        let config = paths.mods_config().unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "<ModsConfigData><activeMods/></ModsConfigData>").unwrap();
        let game = Game::load(temp.path().to_path_buf(), &paths).unwrap();
        let mut app = App::with(
            Mods::new(game.library.active.clone(), game.library.inactive.clone()),
            "fixture",
        );
        app.game = Some(game);
        app.copy_removal.bin = fake_bin;
        app.waker = Some(Arc::new(|| {}));
        (temp, app)
    }

    fn recycle_ask(names: &[&str]) -> Action {
        Action::RecycleAsk {
            mods: names.iter().map(|n| n.to_string()).collect(),
        }
    }

    fn shown(app: &App, name: &str) -> bool {
        let uid = app
            .mods
            .list(Side::Inactive)
            .iter()
            .copied()
            .find(|&u| app.mods.get(u).is_some_and(|m| m.name == name));
        uid.is_some_and(|u| {
            app.mods
                .rows(Side::Inactive)
                .contains(&crate::model::Row::Mod(u))
        })
    }

    fn finish(app: &mut App) {
        let start = Instant::now();
        while app.copy_removal.busy() {
            poll(app);
            assert!(start.elapsed() < Duration::from_secs(10), "the queue ends");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn selected_local_mods_hide_at_once_and_leave_one_by_one() {
        let (temp, mut app) = several();
        assert!(
            app.apply(&recycle_ask(&["Lamps"])).is_err(),
            "a Workshop mod alone"
        );
        app.apply(&recycle_ask(&["Hats", "Boots", "Lamps"]))
            .unwrap();
        let asking = app.copy_removal.asking().unwrap();
        assert_eq!(asking.names(), ["Hats", "Boots"]);
        assert_eq!(
            asking.kept,
            ["Lamps"],
            "Workshop mods are unsubscribed instead"
        );
        app.apply(&Action::RecycleConfirm {
            dont_ask_again: false,
        })
        .unwrap();
        // Gone from the list and from names in the same frame, before the worker answers.
        assert!(!shown(&app, "Hats") && !shown(&app, "Boots"));
        assert!(app.find("Hats").is_none());
        assert!(shown(&app, "Lamps") && shown(&app, "Roads"));
        finish(&mut app);
        assert!(temp.path().join("Bin/Hats").exists());
        assert!(temp.path().join("Bin/Boots").exists());
        assert!(temp.path().join("RimWorld/Mods/Roads").exists());
        assert_eq!(app.copy_removal.results.len(), 2);
        assert!(app.notice.starts_with("Moved 2 mods"), "{}", app.notice);
        assert!(app.mods.pending(PENDING).is_empty());
        assert!(app.find("Hats").is_none(), "the library was read again");
        assert!(app.find("Roads").is_some());
    }

    #[test]
    fn active_mods_are_never_offered_nor_moved() {
        let (temp, mut app) = several();
        app.apply(&Action::Activate {
            name: "Hats".into(),
        })
        .unwrap();
        assert!(app.apply(&recycle_ask(&["Hats", "Lamps"])).is_err());
        let hats = app.find("Hats").unwrap();
        assert_eq!(movable(&app, &[hats]), 0);
        // Asked while inactive, activated before confirming: the check again refuses.
        app.apply(&Action::Undo).unwrap();
        app.apply(&recycle_ask(&["Hats"])).unwrap();
        app.apply(&Action::Activate {
            name: "Hats".into(),
        })
        .unwrap();
        assert!(
            app.apply(&Action::RecycleConfirm {
                dont_ask_again: false
            })
            .is_err()
        );
        assert!(shown(&app, "Boots"));
        assert!(temp.path().join("RimWorld/Mods/Hats").exists());
    }

    /// Fails for `Boots` and moves the rest to the stand-in bin.
    fn picky_bin(path: &Path) -> Result<(), trash::Error> {
        if path.ends_with("Boots") {
            return Err(trash::Error::Unknown {
                description: "the folder is in use".into(),
            });
        }
        fake_bin(path)
    }

    #[test]
    fn a_failed_move_brings_its_mod_back_and_says_so() {
        let (temp, mut app) = several();
        app.copy_removal.bin = picky_bin;
        app.apply(&recycle_ask(&["Hats", "Boots", "Roads"]))
            .unwrap();
        app.apply(&Action::RecycleConfirm {
            dont_ask_again: false,
        })
        .unwrap();
        assert!(!shown(&app, "Boots"));
        finish(&mut app);
        assert!(shown(&app, "Boots"), "back in the list");
        assert!(app.find("Boots").is_some());
        assert!(temp.path().join("RimWorld/Mods/Boots").exists());
        assert!(app.notice.contains("Boots"), "{}", app.notice);
        assert!(app.notice.contains("1 not moved"), "{}", app.notice);
        let failed: Vec<_> = app
            .copy_removal
            .results
            .iter()
            .filter(|(_, r)| r.is_err())
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(failed, ["Boots"]);
    }

    static OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// Waits for `OPEN` before moving anything, so a rescan can land in between.
    fn gated_bin(path: &Path) -> Result<(), trash::Error> {
        let start = Instant::now();
        while !OPEN.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        fake_bin(path)
    }

    #[test]
    fn hidden_mods_stay_hidden_through_a_rescan_until_their_folder_is_gone() {
        let (_temp, mut app) = several();
        app.copy_removal.bin = gated_bin;
        app.apply(&recycle_ask(&["Hats"])).unwrap();
        app.apply(&Action::RecycleConfirm {
            dont_ask_again: false,
        })
        .unwrap();
        let game = app.game.as_ref().unwrap();
        let again = Game::load(game.home.clone(), &game.paths).unwrap();
        assert!(
            again.library.ids().any(|(_, m)| m.folder == "Hats"),
            "still on disk"
        );
        crate::live::take_library(&mut app, again.library, again.mod_stamp);
        assert!(
            !shown(&app, "Hats"),
            "the rescan found it, and it stays hidden"
        );
        assert!(app.find("Hats").is_none());
        OPEN.store(true, std::sync::atomic::Ordering::SeqCst);
        finish(&mut app);
        assert!(app.find("Hats").is_none());
        assert!(app.mods.pending(PENDING).is_empty());
    }

    #[test]
    fn dont_show_again_skips_the_question_and_settings_bring_it_back() {
        let (_temp, mut app) = several();
        assert!(
            app.settings.path.is_none(),
            "tests never write the player's settings"
        );
        app.apply(&recycle_ask(&["Hats"])).unwrap();
        app.copy_removal.tick();
        assert!(app.copy_removal.asking().unwrap().dont_ask);
        app.apply(&Action::RecycleConfirm {
            dont_ask_again: false,
        })
        .unwrap();
        assert!(
            !app.settings.prefs.asks(Asked::Recycle),
            "the tick was kept"
        );
        finish(&mut app);
        // Straight to the move, still hidden at once.
        app.apply(&recycle_ask(&["Boots"])).unwrap();
        assert!(app.copy_removal.asking().is_none());
        assert!(app.copy_removal.busy());
        assert!(!shown(&app, "Boots"));
        finish(&mut app);
        assert!(app.find("Boots").is_none());
        app.apply(&Action::AskFirst {
            what: Asked::Recycle,
            on: true,
        })
        .unwrap();
        app.apply(&recycle_ask(&["Roads"])).unwrap();
        assert!(app.copy_removal.asking().is_some(), "asked again");
        app.apply(&Action::RecycleCancel).unwrap();
        assert!(shown(&app, "Roads"));
    }

    /// Uses the real Recycle Bin, on the throwaway fixture only, and restores it from there.
    #[cfg(windows)]
    #[test]
    #[ignore = "uses the system Recycle Bin"]
    fn system_recycle_bin_takes_only_the_local_fixture() {
        let (temp, app, local) = fixture();
        let job = job(&app, app.find("Local copy").unwrap(), true).unwrap();
        let workshop = job.alternatives.as_ref().unwrap()[0].clone();
        recycle(&job, |path| trash::delete(path)).unwrap();
        assert!(!local.exists());
        assert!(workshop.join("About/About.xml").exists());
        let unique = temp
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let item = trash::os_limited::list()
            .unwrap()
            .into_iter()
            .find(|item| {
                item.name == "LocalCopy" && item.original_parent.to_string_lossy().contains(&unique)
            })
            .expect("the throwaway local mod is in the Recycle Bin");
        trash::os_limited::restore_all([item]).unwrap();
        assert!(local.join("About/About.xml").exists());
    }
}
