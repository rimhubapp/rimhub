//! Moving a local copy of a mod to the Recycle Bin, from Copies in Details.
//!
//! This is the one place RimHub removes anything from the game's folders, so it is narrow on
//! purpose: only a copy in the game's own `Mods` folder, only when another installed copy of the
//! same package stays, only when neither RimHub's load order nor the saved `ModsConfig.xml` uses
//! it, and only after the player confirms. The folder goes to the system Recycle Bin (the `trash`
//! crate, as RimStack does it), never deleted outright, so restoring it there is the undo.
//!
//! Everything is checked twice: when asked (to show the button and the question) and again on
//! the worker thread right before the move, against the disk, since the folder or the saved load
//! order may have changed meanwhile. The path must be a real folder (no link or junction) whose
//! canonical parent is the canonical `Mods` folder, and must not overlap the Workshop folder or
//! the game's config. Afterwards the library is read again on the same thread and taken in
//! `poll`, so the copy disappears from the lists at once.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use rimstack_core::mods::library::Library;
use rimstack_core::rimworld::paths::{Paths, Source};
use rimstack_core::rimworld::{about, id::fold, modsconfig};
use rimstack_core::sources::maintenance;

use crate::app::{Action, App};
use crate::model::Side;

/// What moves a folder to the bin: the system's Recycle Bin, or a stand-in in tests.
type Bin = fn(&Path) -> Result<(), trash::Error>;

/// The worker's answer: the sentence for the status bar, and the library read afterwards with
/// its stamp.
type Done = Result<(String, Option<(Library, u64)>), String>;

pub struct Removal {
    /// The copy the player was asked about, with what was checked when asking.
    prompt: Option<(u32, Job)>,
    pending: Option<Receiver<Done>>,
    bin: Bin,
}

impl Default for Removal {
    fn default() -> Self {
        Removal {
            prompt: None,
            pending: None,
            bin: |path| trash::delete(path),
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
    /// The other installed copies' folders: one must still be there with the same package.
    alternatives: Vec<PathBuf>,
    name: String,
}

impl Removal {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// The question to show in the Copies block of one of `copies`, while it's being asked.
    pub fn prompt(&self, copies: &[u32]) -> Option<String> {
        let (uid, job) = self.prompt.as_ref()?;
        copies.contains(uid).then(|| {
            format!(
                "Move {} ({}) to the Recycle Bin? The other copy stays. To undo, restore the \
                 folder from the Recycle Bin.",
                job.name,
                job.path.display()
            )
        })
    }
}

/// The removal of `uid`, when it's allowed: an installed local copy with another installed copy,
/// outside RimHub's load order and the saved one.
fn job(s: &App, uid: u32) -> Option<Job> {
    let m = s.mods.get(uid)?;
    let game = s.game.as_ref()?;
    let installed = game.library.get(m.installed?)?;
    if installed.source != Source::Local
        || s.mods.place(uid)?.0 != Side::Inactive
        || s.copies_of(uid).is_empty()
    {
        return None;
    }
    let package = fold(&installed.about.as_ref().ok()?.package_id);
    // A plain package ID in the saved order is the local copy (a Workshop one is `_steam`).
    if game.saved_ids.iter().any(|id| fold(id) == package) {
        return None;
    }
    Some(Job {
        game: game.game_dir.clone()?,
        root: game.paths.local_mods()?,
        path: installed.path.clone(),
        workshop: game.paths.workshop.clone(),
        config: game.config.clone(),
        home: game.home.clone(),
        paths: game.paths.clone(),
        package,
        alternatives: s
            .copies_of(uid)
            .into_iter()
            .filter_map(|other| {
                let m = s.mods.get(other)?;
                Some(game.library.get(m.installed?)?.path.clone())
            })
            .collect(),
        name: m.name.clone(),
    })
}

/// Whether Details offers "Remove local copy" for `uid`.
pub fn available(s: &App, uid: u32) -> bool {
    !s.copy_removal.busy() && job(s, uid).is_some()
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::CopyRemoveCancel => {
            s.copy_removal.prompt = None;
            return Ok("Kept the local copy.".into());
        }
        Action::CopyRemoveAsk { name } => {
            s.copy_removal.prompt = None;
            let uid = s
                .find(name)
                .ok_or_else(|| format!("No mod is named {name:?}."))?;
            let candidate = job(s, uid).filter(|_| !s.copy_removal.busy()).ok_or(
                "Only a local copy that has another installed copy, and is in neither the load \
                 order nor the saved one, can be moved to the Recycle Bin.",
            )?;
            s.copy_removal.prompt = Some((uid, candidate));
            return Ok("Confirm the move to the Recycle Bin in the Copies section.".into());
        }
        Action::CopyRemoveConfirm => {}
        _ => unreachable!("only copy removal actions reach here"),
    }

    let (uid, chosen) = s
        .copy_removal
        .prompt
        .take()
        .ok_or("Choose a local copy to remove first.")?;
    if s.copy_removal.busy() || s.is_saving() || job(s, uid).as_ref() != Some(&chosen) {
        return Err(
            "The local copy can't be moved right now. Check the Copies section again.".into(),
        );
    }
    // Scripted and headless runs may point at a real install; only a person at the window
    // moves folders.
    let waker = s
        .waker
        .clone()
        .filter(|_| !rune::is_headless())
        .ok_or("Moving a local copy to the Recycle Bin needs an open RimHub window.")?;
    let bin = s.copy_removal.bin;
    let (send, recv) = mpsc::channel();
    std::thread::Builder::new()
        .name("recycle-local-copy".into())
        .spawn(move || {
            let done = recycle(&chosen, bin).map(|said| {
                let fresh = crate::game::Game::load(chosen.home.clone(), &chosen.paths)
                    .ok()
                    .map(|game| (game.library, game.mod_stamp));
                (said, fresh)
            });
            let _ = send.send(done);
            waker();
        })
        .map_err(|err| format!("Couldn't start moving the local copy: {err}"))?;
    s.copy_removal.pending = Some(recv);
    Ok("Moving the local copy to the Recycle Bin…".into())
}

/// Takes the worker's answer, and the library read after the move.
pub fn poll(s: &mut App) -> bool {
    let Some(pending) = &s.copy_removal.pending else {
        return false;
    };
    let done = match pending.try_recv() {
        Ok(done) => done,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => {
            Err("Moving the local copy to the Recycle Bin stopped unexpectedly.".into())
        }
    };
    s.copy_removal.pending = None;
    s.notice = match done {
        Ok((said, fresh)) => {
            if let Some((library, stamp)) = fresh
                && s.game.is_some()
            {
                crate::live::take_library(s, library, stamp);
            }
            said
        }
        Err(err) => err,
    };
    true
}

/// A real folder: not a symbolic link, nor (on Windows) a junction or other reparse point.
fn plain_dir(path: &Path) -> bool {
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
    if maintenance::game_running(&job.game, &job.home) {
        return Err("Close RimWorld before moving the local copy.".into());
    }
    let saved = modsconfig::read(&job.config)
        .map_err(|err| format!("Couldn't check the saved load order: {err}"))?;
    if saved.active.iter().any(|id| fold(id) == job.package) {
        return Err(
            "The local copy is in the saved load order. Choose another copy and save first.".into(),
        );
    }

    let path = safe_path(job)
        .ok_or("The local copy must be a real folder directly inside the game's Mods folder.")?;
    if !matches_package(&path, &job.package) {
        return Err(
            "The mod's folder has changed. Wait for RimHub to refresh before trying again.".into(),
        );
    }
    if !job.alternatives.iter().any(|other| {
        other
            .canonicalize()
            .is_ok_and(|other| !other.starts_with(&path) && matches_package(&other, &job.package))
    }) {
        return Err("No other installed copy was found, so the local folder was kept.".into());
    }
    bin(&path).map_err(|err| format!("Couldn't move the local copy to the Recycle Bin: {err}"))?;
    Ok(format!(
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

/// Shows the question for a made-up mod, for the `copies-remove` scene. Its job names no real
/// folder, so confirming it is refused.
pub fn preview(s: &mut App, uid: u32) {
    let Some(m) = s.mods.get(uid) else { return };
    s.copy_removal.prompt = Some((
        uid,
        Job {
            game: PathBuf::new(),
            root: PathBuf::new(),
            path: PathBuf::from("RimWorld/Mods/LocalCopy"),
            workshop: None,
            config: PathBuf::new(),
            home: PathBuf::new(),
            paths: Paths::default(),
            package: String::new(),
            alternatives: Vec::new(),
            name: m.name.clone(),
        },
    ));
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
        assert!(!available(&app, app.find("Local copy").unwrap()));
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
        let mut job = job(&app, app.find("Local copy").unwrap()).unwrap();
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
        job.alternatives = vec![temp.path().join("Workshop/gone")];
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
        let mut job = job(&app, app.find("Local copy").unwrap()).unwrap();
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
        let mut job = job(&app, app.find("Local copy").unwrap()).unwrap();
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
        let mut job = job(&app, app.find("Local copy").unwrap()).unwrap();
        let outside = temp.path().join("Outside");
        write_mod(&outside, "Local copy", "test.copy");
        let linked = job.root.join("Linked");
        std::os::unix::fs::symlink(&outside, &linked).unwrap();
        job.path = linked;
        assert!(safe_path(&job).is_none());
        assert!(recycle(&job, no_bin).is_err());
    }

    /// Uses the real Recycle Bin, on the throwaway fixture only, and restores it from there.
    #[cfg(windows)]
    #[test]
    #[ignore = "uses the system Recycle Bin"]
    fn system_recycle_bin_takes_only_the_local_fixture() {
        let (temp, app, local) = fixture();
        let job = job(&app, app.find("Local copy").unwrap()).unwrap();
        let workshop = job.alternatives[0].clone();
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
