//! Timelapse (design/timelapse.md): Progress Renderer takes the pictures while the player plays;
//! everything after that is RimHub's own, with the game closed. This is the state and the
//! actions; `detect` finds the mod, `setup` works out what its settings file should say, and
//! the screen is `ui::timelapse`.
//!
//! Disk work (reading Progress Renderer's settings file, RimHub's own list of folders) happens
//! on a thread that `poll` lands. The settings file is written only by
//! `mod_settings::write::import`: backed up, journalled, taken back from History.

pub mod cache;
pub mod compose;
pub mod detect;
pub mod editor;
pub mod export;
pub mod ffmpeg;
pub mod frames;
pub mod playback;
pub mod project;
pub mod setup;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use serde_json::{Value, json};

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Screen;
use crate::mod_settings::Source;
use crate::mod_settings::scan::MOST_BYTES;
use crate::mod_settings::write::{self, Before};
use crate::model::Side;
use crate::tr;
use detect::Pr;
use setup::{Current, Preset, Setup};

/// What reading Progress Renderer's settings file found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    /// The game writes it only once the player has closed the mod's settings page.
    Absent,
    Found {
        sha: String,
        bytes: Vec<u8>,
        /// What it says now, or why RimHub can't tell.
        current: Result<Current, String>,
    },
    Failed(String),
}

/// Everything one scan on a thread brings back.
struct Scanned {
    name: String,
    file: Read,
    folders: Vec<PathBuf>,
}

/// What the Timelapse screen keeps.
pub struct Timelapse {
    /// The fields being edited; its `folder` is unused (see [`folder`]).
    pub setup: Setup,
    /// A folder the player chose for new pictures; else RimHub's own.
    pub chosen: Option<PathBuf>,
    /// The settings file as last read, under its name.
    pub file: Option<(String, Read)>,
    /// Folders pictures were going to before, kept so old colonies still show.
    pub folders: Vec<PathBuf>,
    /// The journal entry of the last setup that landed, for its Take back.
    pub applied: Option<u64>,
    /// What the last scan of the picture folders found, and the switches over it.
    pub found: Option<frames::Found>,
    /// Pictures of a run the player reloaded away from are used too.
    pub keep_reloaded: bool,
    /// The `manually/` folders are scanned too.
    pub include_manual: bool,
    /// The player's projects, newest first, and the one open in the editor.
    pub projects: Vec<project::Project>,
    pub editor: Option<editor::Editor>,
    /// The encoder for MP4 and WebM: where it is, and the one-click download.
    pub ffmpeg: ffmpeg::State,
    /// Making the video: progress, the last result, and where videos go.
    pub export: export::State,
    /// The project deleted last, for its Undo.
    pub removed: Option<project::Project>,
    projects_loaded: bool,
    /// The one thread that writes project files, for the folder it was made for.
    writer: Option<project::Writer>,
    loading_projects: Option<Receiver<Vec<project::Project>>>,
    scanning: Option<Receiver<Scanned>>,
    looking: Option<Receiver<frames::Found>>,
    /// The newest journal entry before the write in flight, and whether one is.
    mark: u64,
    applying: bool,
}

impl Default for Timelapse {
    fn default() -> Self {
        Timelapse {
            setup: Setup::of(Preset::SmoothDaily, PathBuf::new()),
            chosen: None,
            file: None,
            folders: Vec::new(),
            applied: None,
            found: None,
            keep_reloaded: false,
            include_manual: false,
            projects: Vec::new(),
            editor: None,
            ffmpeg: ffmpeg::State::default(),
            export: export::State::default(),
            removed: None,
            projects_loaded: false,
            writer: None,
            loading_projects: None,
            scanning: None,
            looking: None,
            mark: 0,
            applying: false,
        }
    }
}

impl Timelapse {
    pub fn is_scanning(&self) -> bool {
        self.scanning.is_some() || self.looking.is_some()
    }
}

/// Where new pictures will go: the player's choice, else RimHub's own folder.
pub fn folder(s: &App) -> PathBuf {
    s.timelapse
        .chosen
        .clone()
        .unwrap_or_else(|| setup::default_folder(s.mod_settings.own.as_deref()))
}

/// The fields as they would be written now.
pub fn current_setup(s: &App) -> Setup {
    Setup {
        folder: folder(s),
        ..s.timelapse.setup.clone()
    }
}

/// The settings file's state if it is the one Progress Renderer has now.
pub fn read_of<'a>(s: &'a App, pr: &Pr) -> Option<&'a Read> {
    let (name, read) = s.timelapse.file.as_ref()?;
    (pr.found()?.settings_file() == *name).then_some(read)
}

/// The list of folders RimHub remembers, in its own folder.
fn folders_file(own: &Path) -> PathBuf {
    own.join("timelapse").join("folders.json")
}

fn load_folders(own: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(folders_file(own)) else {
        return Vec::new();
    };
    let listed: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
    listed.into_iter().map(PathBuf::from).collect()
}

/// Writes the folder list; blocks on the disk.
fn save_folders(own: &Path, folders: &[PathBuf]) {
    let file = folders_file(own);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let listed: Vec<String> = folders.iter().map(|f| f.display().to_string()).collect();
    if let Ok(json) = serde_json::to_string_pretty(&listed) {
        let _ = std::fs::write(file, json);
    }
}

fn read_file(config: &Path, name: &str) -> Read {
    let path = config.join(name);
    match std::fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Absent,
        Err(e) => return Read::Failed(e.to_string()),
        Ok(about) if about.len() > MOST_BYTES => {
            return Read::Failed(tr!("{} is too large to change here", name));
        }
        Ok(_) => {}
    }
    match std::fs::read(&path) {
        Ok(bytes) => Read::Found {
            sha: write::sha256(&bytes),
            current: setup::read_current(&bytes),
            bytes,
        },
        Err(e) => Read::Failed(e.to_string()),
    }
}

fn scan(config: Option<PathBuf>, name: String, own: Option<PathBuf>) -> Scanned {
    Scanned {
        file: config.map_or(Read::Absent, |c| read_file(&c, &name)),
        folders: own.as_deref().map(load_folders).unwrap_or_default(),
        name,
    }
}

/// Reads Progress Renderer's settings file and the folder list on a thread (in place when
/// there is no window to wake). Nothing to read for made-up mods.
fn start_scan(s: &mut App) {
    if s.timelapse.scanning.is_some() {
        return;
    }
    let pr = detect::pr(s);
    let (Some(found), Source::Folder(config)) = (pr.found(), &s.mod_settings.source) else {
        // Nothing to read of the mod's, but pictures may be there all the same.
        return start_frames(s);
    };
    let (config, name, own) = (
        Some(config.clone()),
        found.settings_file(),
        s.mod_settings.own.clone(),
    );
    match s.waker.clone() {
        None => land(s, scan(config, name, own)),
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(scan(config, name, own));
                waker();
            });
            s.timelapse.scanning = Some(receive);
        }
    }
}

fn land(s: &mut App, scanned: Scanned) {
    s.timelapse.file = Some((scanned.name, scanned.file));
    s.timelapse.folders = scanned.folders;
    // Where the pictures are depends on what the file says.
    start_frames(s);
}

/// The folders to look for pictures in: RimHub's own, the one chosen, the one Progress
/// Renderer's file names, and those remembered. Each once.
fn roots(s: &App, own: &Path) -> Vec<PathBuf> {
    let mut roots = vec![setup::default_folder(Some(own))];
    roots.extend(s.timelapse.chosen.clone());
    if let Some((_, Read::Found { current: Ok(c), .. })) = &s.timelapse.file {
        roots.extend(c.export_path.clone().map(PathBuf::from));
    }
    roots.extend(s.timelapse.folders.clone());
    let mut once: Vec<PathBuf> = Vec::new();
    for root in roots {
        if !once.contains(&root) {
            once.push(root);
        }
    }
    once
}

/// Looks for pictures on a thread (in place when there is no window to wake). Made-up mods get
/// made-up pictures; a window without a folder of its own looks nowhere.
fn start_frames(s: &mut App) {
    if s.timelapse.looking.is_some() {
        return;
    }
    let Some(own) = s.mod_settings.own.clone() else {
        if s.mod_settings.source == Source::MadeUp && detect::pr(s).found().is_some() {
            s.timelapse.found = Some(frames::made_up());
        }
        return;
    };
    if !matches!(s.mod_settings.source, Source::Folder(_)) {
        return;
    }
    let (roots, manual) = (roots(s, &own), s.timelapse.include_manual);
    let work = move || {
        let mut index = frames::Index::load(&own);
        let found = frames::scan(&roots, manual, &mut index, frames::Limits::default());
        index.save(&own);
        found
    };
    match s.waker.clone() {
        None => s.timelapse.found = Some(work()),
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(work());
                waker();
            });
            s.timelapse.looking = Some(receive);
        }
    }
}

/// Saves only needs the index. Do not open an editor or start encoder discovery.
pub fn gallery_scan(s: &mut App) {
    if !s.timelapse.is_scanning() {
        start_scan(s);
    }
}

/// The screen has come into view: read what it needs once.
pub fn wanted(s: &mut App) {
    if s.timelapse.file.is_none() {
        start_scan(s);
    }
    editor::load_projects(s);
    ffmpeg::wanted(s);
    export::wanted(s);
}

/// Lands a finished scan, and notices that a setup write has finished.
pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    if let Some(receive) = &s.timelapse.scanning {
        match receive.try_recv() {
            Ok(scanned) => {
                s.timelapse.scanning = None;
                land(s, scanned);
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => s.timelapse.scanning = None,
        }
    }
    if let Some(receive) = &s.timelapse.looking {
        match receive.try_recv() {
            Ok(found) => {
                s.timelapse.looking = None;
                s.timelapse.found = Some(found);
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => s.timelapse.looking = None,
        }
    }
    changed |= editor::poll_projects(s) | editor::poll(s) | ffmpeg::poll(s) | export::poll(s);
    if s.timelapse.applying && s.mod_settings.writing.is_none() {
        wrote(s);
        changed = true;
    }
    changed
}

/// A setup write has finished (or failed): note its journal entry and read the file again.
fn wrote(s: &mut App) {
    s.timelapse.applying = false;
    let mark = s.timelapse.mark;
    s.timelapse.applied = s
        .history
        .kept
        .journal
        .iter()
        .rev()
        .find(|e| e.id > mark && e.kind == write::JOURNAL)
        .map(|e| e.id);
    start_scan(s);
}

/// Handles the timelapse actions. `App::run` hands them over.
pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::TimelapseScan => {
            s.show(Screen::Timelapse);
            start_scan(s);
            Ok(said(&detect::pr(s)))
        }
        Action::TimelapseGet => get(s),
        Action::TimelapsePreset { preset } => {
            if *preset == Preset::Custom {
                return Err(tr("Custom is what editing a field makes it").into());
            }
            s.timelapse.setup = Setup::of(*preset, PathBuf::new());
            Ok(tr!(
                "{}: {}",
                tr(preset.label()),
                s.timelapse.setup.summary()
            ))
        }
        Action::TimelapseField { key, value } => {
            s.timelapse.setup.set(key, value)?;
            Ok(s.timelapse.setup.summary())
        }
        Action::TimelapseFramesFolder { path } => choose_folder(s, path),
        Action::TimelapseOpenFramesFolder => open_frames_folder(s),
        Action::TimelapseApply => apply(s),
        Action::TimelapseKeepReloaded { on } => {
            s.timelapse.keep_reloaded = *on;
            Ok(match on {
                true => tr("Pictures of a reloaded run are used too"),
                false => tr("Pictures of a reloaded run are left out"),
            }
            .into())
        }
        Action::TimelapseIncludeManual { on } => {
            s.timelapse.include_manual = *on;
            start_frames(s);
            Ok(match on {
                true => tr("Looking in the manually folders too"),
                false => tr("Leaving the manually folders out"),
            }
            .into())
        }
        Action::TimelapseFfmpegFind
        | Action::TimelapseFfmpegPath { .. }
        | Action::TimelapseFfmpegGet
        | Action::TimelapseFfmpegCancel
        | Action::TimelapseFfmpegRemove => ffmpeg::run(s, action),
        Action::TimelapseOut { .. }
        | Action::TimelapseExport
        | Action::TimelapseExportCancel
        | Action::TimelapseMadeOpen
        | Action::TimelapseMadeShow => export::run(s, action),
        _ => editor::run(s, action),
    }
}

/// One line on where Progress Renderer stands.
fn said(pr: &Pr) -> String {
    match pr {
        Pr::Missing => tr("Progress Renderer isn't installed").into(),
        Pr::Original { .. } => tr("Only the original Progress Renderer is installed").into(),
        Pr::Off(_) => tr("Progress Renderer is installed but not turned on").into(),
        Pr::On(_) => tr("Progress Renderer is on").into(),
    }
}

/// Queues Progress Renderer and Harmony, which it needs, as Steam subscriptions on Downloads.
/// The first is the answer; Harmony is skipped when it's installed or queued already.
fn get(s: &mut App) -> Result<String, String> {
    if detect::pr(s).found().is_some() {
        return Err(tr("Progress Renderer is installed already").into());
    }
    crate::downloads::run(
        s,
        &Action::DownloadsSubscribe {
            id: detect::PR_ID.into(),
        },
    )?;
    let harmony = crate::downloads::can_subscribe(s, detect::HARMONY_ID)
        && crate::downloads::run(
            s,
            &Action::DownloadsSubscribe {
                id: detect::HARMONY_ID.into(),
            },
        )
        .is_ok();
    Ok(match harmony {
        true => tr("Queued Progress Renderer and Harmony: press Download"),
        false => tr("Queued Progress Renderer: press Download"),
    }
    .into())
}

/// Picks where new pictures go. The folder they went to until now is remembered and still
/// scanned: pictures already taken are never moved or copied.
fn choose_folder(s: &mut App, path: &str) -> Result<String, String> {
    let path = PathBuf::from(path.trim());
    if !path.is_absolute() || path.components().any(|c| c.as_os_str() == "..") {
        return Err(tr("Choose a folder by its full path").into());
    }
    let pr = detect::pr(s);
    let before = match read_of(s, &pr) {
        Some(Read::Found {
            current: Ok(current),
            ..
        }) => current.export_path.clone().map(PathBuf::from),
        _ => Some(folder(s)),
    };
    if let Some(old) = before
        && old != path
        && !s.timelapse.folders.contains(&old)
    {
        s.timelapse.folders.push(old);
        remember(s);
    }
    s.timelapse.chosen = Some(path.clone());
    start_frames(s);
    Ok(tr!("Pictures will go to {}", path.display()))
}

/// Opens the pictures' folder. RimHub's own one may not exist before the first picture, so it is
/// made (it is under RimHub's folder); a folder the player chose has to be there already.
fn open_frames_folder(s: &mut App) -> Result<String, String> {
    if s.mod_settings.own.is_none() {
        return Err(tr("The made-up pictures have no folder to open").into());
    }
    let path = folder(s);
    if s.timelapse.chosen.is_none() {
        std::fs::create_dir_all(&path)
            .map_err(|e| tr!("Couldn't make {}: {}", path.display(), e))?;
    } else if !path.is_dir() {
        return Err(tr!("{} isn't there any more", path.display()));
    }
    s.opening.push(crate::info::Opening::Folder(path.clone()));
    Ok(tr!("Opened {}", path.display()))
}

/// Keeps the folder list in RimHub's own folder, off the window's thread.
fn remember(s: &App) {
    let Some(own) = s.mod_settings.own.clone() else {
        return;
    };
    let folders = s.timelapse.folders.clone();
    match s.waker {
        None => save_folders(&own, &folders),
        Some(_) => {
            std::thread::spawn(move || save_folders(&own, &folders));
        }
    }
}

/// Writes the setup into Progress Renderer's settings file, through the backed-up, journalled
/// write path.
fn apply(s: &mut App) -> Result<String, String> {
    let pr = detect::pr(s);
    let found = pr
        .found()
        .ok_or_else(|| tr("Progress Renderer isn't installed"))?;
    let (before, existing) = match read_of(s, &pr) {
        Some(Read::Absent) => (Before::Absent, None),
        Some(Read::Found { sha, bytes, .. }) => (Before::Bytes(sha.clone()), Some(bytes.clone())),
        Some(Read::Failed(why)) => return Err(why.clone()),
        None => return Err(tr("Progress Renderer's settings haven't been read yet").into()),
    };
    let setup = current_setup(s);
    let bytes = setup::edit(existing.as_deref(), &setup)?;
    let label = tr(setup.preset.label());
    s.timelapse.mark = s.history.kept.journal.last().map_or(0, |e| e.id);
    s.timelapse.applying = true;
    let said = write::import(
        s,
        vec![(found.settings_file(), before, bytes)],
        tr!("Set up Progress Renderer: {}", label),
        tr("Setting up Progress Renderer…").into(),
        tr!("Set up Progress Renderer: {}. Take back in History", label),
    );
    // A write on the spot has landed already.
    match &said {
        Ok(_) if s.mod_settings.writing.is_none() => wrote(s),
        Ok(_) => {}
        Err(_) => s.timelapse.applying = false,
    }
    make_folder(s);
    said
}

/// RimHub makes its own frames folder, and only that one; Progress Renderer makes the rest.
fn make_folder(s: &App) {
    let Some(own) = s.mod_settings.own.clone() else {
        return;
    };
    if s.timelapse.chosen.is_some() {
        return;
    }
    let top = setup::default_folder(Some(&own));
    match s.waker {
        None => {
            let _ = std::fs::create_dir_all(top);
        }
        Some(_) => {
            std::thread::spawn(move || {
                let _ = std::fs::create_dir_all(top);
            });
        }
    }
}

/// What the disk estimate goes by: the size of the player's own pictures when they were made
/// at this height (their real size), else a guess from the shape of their last pictures.
pub fn estimate_basis(s: &App, setup: &Setup) -> (setup::Basis, bool) {
    let newest = s
        .timelapse
        .found
        .as_ref()
        .and_then(|f| frames::newest(&f.colonies, 20));
    match newest {
        Some((bytes, height, _)) if height == setup.height => (setup::Basis::Frames(bytes), true),
        Some((_, _, aspect)) => (setup::Basis::Aspect(aspect), true),
        None => (setup::Basis::Aspect(1.0), false),
    }
}

/// The Take back of the last setup, when it can still be taken back.
pub fn takeable(s: &App) -> Option<u64> {
    let entry = s.history.entry(s.timelapse.applied?)?;
    s.history.takes_back(entry).then_some(entry.id)
}

/// For `--describe`.
pub fn describe(s: &App) -> Value {
    let pr = detect::pr(s);
    let setup = current_setup(s);
    let estimate = setup::estimate(&setup, estimate_basis(s, &setup).0);
    json!({
        "progress_renderer": pr.key(),
        "found": pr.found().map(|f| json!({
            "name": f.name, "uid": f.uid, "settings_file": f.settings_file(),
            "fit": format!("{:?}", f.fit),
        })),
        "file": match read_of(s, &pr) {
            None => "unread",
            Some(Read::Absent) => "absent",
            Some(Read::Found { current: Ok(_), .. }) => "read",
            Some(Read::Found { current: Err(_), .. }) => "unknown_class",
            Some(Read::Failed(_)) => "failed",
        },
        "setup": {
            "preset": setup.preset, "summary": setup.summary(), "folder": setup.folder,
            "per_frame": estimate.per_frame, "per_year": estimate.per_year,
            "frames_per_year": estimate.frames_per_year,
        },
        "folders": s.timelapse.folders,
        "scanning": s.timelapse.is_scanning(),
        "keep_reloaded": s.timelapse.keep_reloaded,
        "include_manual": s.timelapse.include_manual,
        "pictures": s.timelapse.found.as_ref().map(|f| json!({
            "looked_in": f.looked_in, "missing": f.missing, "dropped_colonies": f.dropped,
            "colonies": f.colonies.iter().map(|c| json!({
                "id": c.id, "seed": c.seed, "map": c.map, "name": c.name, "tile": c.tile,
                "folder": c.folder,
                "frames": c.shown(s.timelapse.keep_reloaded).count(),
                "older_re_renders_ignored": c.older, "from_a_reloaded_run": c.reloaded(),
                "without_a_date": c.undated, "over_the_limit": c.over_cap,
                "first": c.first(s.timelapse.keep_reloaded).map(|d| d.said()),
                "last": c.last(s.timelapse.keep_reloaded).map(|d| d.said()),
                "bytes": c.bytes(s.timelapse.keep_reloaded),
            })).collect::<Vec<_>>(),
        })),
        "can_take_back": takeable(s),
    })
}

/// A made-up Progress Renderer for scenes and tests, in the load order or not. A made-up mod
/// is cloned and renamed; the game isn't asked.
pub fn made_up_pr(s: &mut App, on: bool) -> Option<u32> {
    let original = *s.mods.list(Side::Active).get(11)?;
    let mut copy = s.mods.get(original)?.clone();
    copy.name = "Progress Renderer".into();
    copy.id = detect::PR_PACKAGE.into();
    copy.author = "Neptimus7".into();
    copy.workshop = true;
    copy.local = false;
    copy.latest_game = s.mods.current_game();
    let uid = s.mods.add_installed(copy);
    if on {
        s.mods.toggle(uid);
    }
    Some(uid)
}

impl Drop for Timelapse {
    /// A throwaway data folder (no folder of its own) goes with the run.
    fn drop(&mut self) {
        if let Some(r) = &self.export.running {
            r.progress.cancel();
        }
        self.editor = None;
        self.writer = None;
        editor::remove_fallback();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lanilors(s: &mut App) -> u32 {
        let uid = made_up_pr(s, false).unwrap();
        let mut m = s.mods.get(uid).unwrap().clone();
        m.id = "lanilor.progressrenderer".into();
        m.name = "Progress Renderer (original)".into();
        s.mods.forget(&[uid]);
        s.mods.add_installed(m)
    }

    #[test]
    fn progress_renderer_is_missing_off_or_on() {
        let mut s = App::demo();
        assert_eq!(detect::pr(&s), Pr::Missing);
        let uid = made_up_pr(&mut s, false).unwrap();
        let Pr::Off(found) = detect::pr(&s) else {
            panic!("installed but not in the load order")
        };
        assert_eq!(found.uid, uid);
        assert_eq!(found.settings_file(), "Mod_2010777010_PrMod.xml");
        s.mods.toggle(uid);
        assert!(matches!(detect::pr(&s), Pr::On(_)));
    }

    #[test]
    fn the_original_counts_only_when_the_current_one_is_absent() {
        let mut s = App::demo();
        lanilors(&mut s);
        assert!(matches!(detect::pr(&s), Pr::Original { .. }));
        let uid = made_up_pr(&mut s, true).unwrap();
        assert!(matches!(detect::pr(&s), Pr::On(f) if f.uid == uid));
    }

    #[test]
    fn the_version_fit_is_what_the_mod_lists() {
        let mut s = App::demo();
        let uid = made_up_pr(&mut s, true).unwrap();
        let fit = |s: &App| detect::pr(s).found().unwrap().fit.clone();
        assert!(matches!(fit(&s), detect::Fit::Lists(_)));
        // Made-up mods keep their lists in the model: change a copy and put it in.
        let mut older = s.mods.get(uid).unwrap().clone();
        older.latest_game = "1.0".into();
        s.mods.forget(&[uid]);
        s.mods.add_installed(older);
        assert!(matches!(fit(&s), detect::Fit::Older(v) if v == "1.0"));
    }

    #[test]
    fn get_queues_progress_renderer_and_harmony_and_refuses_when_installed() {
        let mut s = App::demo();
        s.apply(&Action::TimelapseGet).unwrap();
        assert!(s.downloads.is_queued(detect::PR_ID));
        assert!(s.downloads.is_queued(detect::HARMONY_ID));
        assert_eq!(s.screen, Screen::Downloads);
        // Asking again has nothing new to queue.
        assert!(s.apply(&Action::TimelapseGet).is_err());
        let mut installed = App::demo();
        made_up_pr(&mut installed, false);
        assert!(installed.apply(&Action::TimelapseGet).is_err());
        assert!(!installed.downloads.is_queued(detect::PR_ID));
    }

    #[test]
    fn the_screen_is_always_there() {
        let mut s = App::demo();
        assert!(Screen::TABS.contains(&Screen::Timelapse));
        s.apply(&Action::TimelapseScan).unwrap();
        assert_eq!(s.screen, Screen::Timelapse);
    }

    // Setup, against a throwaway `Config` folder.

    const NAME: &str = "Mod_2010777010_PrMod.xml";

    struct Place {
        _dir: tempfile::TempDir,
        config: PathBuf,
        own: PathBuf,
    }

    fn place() -> Place {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("Config");
        std::fs::create_dir_all(&config).unwrap();
        let own = dir.path().join("RimHub");
        Place {
            config,
            own,
            _dir: dir,
        }
    }

    fn app(p: &Place) -> App {
        let mut s = App::demo();
        s.mod_settings = crate::mod_settings::ModSettings::at(Source::Folder(p.config.clone()));
        s.mod_settings.own = Some(p.own.clone());
        s.options.running = |_, _| false;
        made_up_pr(&mut s, true).unwrap();
        s.apply(&Action::TimelapseScan).unwrap();
        s
    }

    fn six_keys() -> Vec<u8> {
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(
            concat!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<SettingsBlock>\r\n",
                "\t<ModSettings Class=\"ProgressRenderer.PrModSettings\">\r\n",
                "\t\t<renderModdedFog>true</renderModdedFog>\r\n",
                "\t\t<exportPath>C:\\Pictures\\Greenhaven</exportPath>\r\n",
                "\t\t<createSubdirs>true</createSubdirs>\r\n",
                "\t\t<useMapNameInstead>true</useMapNameInstead>\r\n",
                "\t\t<migratedOutputImageSettings>true</migratedOutputImageSettings>\r\n",
                "\t\t<migratedInterval>true</migratedInterval>\r\n",
                "\t</ModSettings>\r\n</SettingsBlock>"
            )
            .as_bytes(),
        );
        bytes
    }

    #[test]
    fn setup_creates_an_absent_file_and_only_the_top_frames_folder() {
        let p = place();
        let mut s = app(&p);
        assert!(matches!(read_of(&s, &detect::pr(&s)), Some(Read::Absent)));
        s.apply(&Action::TimelapseApply).unwrap();
        let bytes = std::fs::read(p.config.join(NAME)).unwrap();
        let current = setup::read_current(&bytes).unwrap();
        // The default frames folder is RimHub's own, and is what the file says.
        let frames = p.own.join("timelapse").join("frames");
        assert_eq!(
            current.export_path.as_deref(),
            Some(frames.display().to_string().as_str())
        );
        assert!(frames.is_dir(), "RimHub makes its own top folder");
        assert_eq!(
            std::fs::read_dir(&frames).unwrap().count(),
            0,
            "and nothing under it"
        );
        // Journalled, with a take back, and the file reads back as set up.
        assert_eq!(s.history.kept.journal.len(), 1);
        assert!(takeable(&s).is_some());
        assert!(matches!(
            read_of(&s, &detect::pr(&s)),
            Some(Read::Found { current: Ok(c), .. }) if c.quality == 88
        ));
    }

    #[test]
    fn setup_inserts_what_is_missing_keeps_the_rest_and_takes_back() {
        let p = place();
        let before = six_keys();
        std::fs::write(p.config.join(NAME), &before).unwrap();
        let mut s = app(&p);
        s.apply(&Action::TimelapsePreset {
            preset: Preset::Detailed,
        })
        .unwrap();
        s.apply(&Action::TimelapseApply).unwrap();
        let after = String::from_utf8(std::fs::read(p.config.join(NAME)).unwrap()).unwrap();
        assert!(after.contains("\t\t<whichInterval>10</whichInterval>\r\n"));
        assert!(after.contains("\t\t<migratedInterval>true</migratedInterval>\r\n"));
        assert!(after.contains("<renderModdedFog>true</renderModdedFog>"));
        // Take it back: byte for byte what was there.
        let id = takeable(&s).unwrap();
        s.apply(&Action::HistoryTakeBack { id }).unwrap();
        assert_eq!(std::fs::read(p.config.join(NAME)).unwrap(), before);
    }

    #[test]
    fn setup_is_refused_while_the_game_runs_and_when_the_file_changed_since_it_was_read() {
        let p = place();
        std::fs::write(p.config.join(NAME), six_keys()).unwrap();
        let mut s = app(&p);
        s.live.running = true;
        let why = s.apply(&Action::TimelapseApply).unwrap_err();
        assert!(why.contains("Close RimWorld"), "{why}");
        assert_eq!(std::fs::read(p.config.join(NAME)).unwrap(), six_keys());
        s.live.running = false;
        // The game wrote the file after RimHub read it.
        let mut changed = six_keys();
        changed.extend_from_slice(b"\r\n");
        std::fs::write(p.config.join(NAME), &changed).unwrap();
        let why = s.apply(&Action::TimelapseApply).unwrap_err();
        assert!(why.contains("changed outside RimHub"), "{why}");
        assert_eq!(std::fs::read(p.config.join(NAME)).unwrap(), changed);
    }

    #[test]
    fn a_made_up_window_or_a_missing_mod_writes_nothing() {
        let mut s = App::demo();
        assert!(s.apply(&Action::TimelapseApply).is_err());
        made_up_pr(&mut s, true);
        s.apply(&Action::TimelapseScan).unwrap();
        assert!(s.apply(&Action::TimelapseApply).is_err());
    }

    #[test]
    fn opening_the_pictures_folder_makes_rimhubs_own_one_but_not_a_missing_chosen_one() {
        let p = place();
        let mut s = app(&p);
        s.apply(&Action::TimelapseOpenFramesFolder).unwrap();
        assert!(folder(&s).is_dir());
        assert!(matches!(
            s.opening.last(),
            Some(crate::info::Opening::Folder(f)) if *f == folder(&s)
        ));
        s.timelapse.chosen = Some(p.own.parent().unwrap().join("Gone"));
        assert!(s.apply(&Action::TimelapseOpenFramesFolder).is_err());
        assert!(
            App::demo()
                .apply(&Action::TimelapseOpenFramesFolder)
                .is_err()
        );
    }

    #[test]
    fn choosing_a_folder_keeps_the_old_one_scanned_and_remembered() {
        let p = place();
        std::fs::write(p.config.join(NAME), six_keys()).unwrap();
        let mut s = app(&p);
        let new = p.own.parent().unwrap().join("Elsewhere");
        s.apply(&Action::TimelapseFramesFolder {
            path: new.display().to_string(),
        })
        .unwrap();
        assert_eq!(folder(&s), new);
        assert_eq!(
            s.timelapse.folders,
            [PathBuf::from("C:\\Pictures\\Greenhaven")]
        );
        // Kept on disk in RimHub's own folder, and read back by the next scan.
        let kept = load_folders(&p.own);
        assert_eq!(kept, s.timelapse.folders);
        s.timelapse.folders.clear();
        s.apply(&Action::TimelapseScan).unwrap();
        s.timelapse.file = None;
        start_scan(&mut s);
        assert_eq!(s.timelapse.folders, kept);
        // A relative path is not a folder to choose.
        assert!(
            s.apply(&Action::TimelapseFramesFolder {
                path: "frames".into()
            })
            .is_err()
        );
        // Applying writes the chosen folder, and doesn't create it.
        s.apply(&Action::TimelapseApply).unwrap();
        let bytes = std::fs::read(p.config.join(NAME)).unwrap();
        let current = setup::read_current(&bytes).unwrap();
        assert_eq!(
            current.export_path.as_deref(),
            Some(new.display().to_string().as_str())
        );
        assert!(!new.exists() && !p.own.join("timelapse").join("frames").exists());
    }

    #[test]
    fn a_progress_renderer_newer_than_rimhub_knows_is_left_alone() {
        let p = place();
        let other = b"<SettingsBlock><ModSettings Class=\"ProgressRenderer.Later\"><a>1</a></ModSettings></SettingsBlock>";
        std::fs::write(p.config.join(NAME), other).unwrap();
        let mut s = app(&p);
        let why = s.apply(&Action::TimelapseApply).unwrap_err();
        assert!(why.contains("newer than RimHub knows"), "{why}");
        assert_eq!(std::fs::read(p.config.join(NAME)).unwrap(), other);
    }

    #[test]
    fn a_scan_lists_the_pictures_of_every_folder_it_knows_and_never_touches_them() {
        let p = place();
        std::fs::write(p.config.join(NAME), six_keys()).unwrap();
        let old = p.own.parent().unwrap().join("Desktop");
        let make = |dir: &Path, day: u8, secs: u64| {
            std::fs::create_dir_all(dir).unwrap();
            let file = dir.join(format!("rimworld-Greenseed-5500-1-{day:02}-08-12345.jpg"));
            std::fs::write(&file, b"x").unwrap();
            let f = std::fs::File::options().write(true).open(&file).unwrap();
            f.set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + secs),
            )
            .unwrap();
        };
        // RimHub's own folder, and the folder the file names (C:\Pictures\Greenhaven here is
        // not there: it is reported missing), and a remembered one.
        make(&p.own.join("timelapse/frames/Greenseed/tile-0,1"), 1, 1);
        make(&old.join("Windseed/tile-0,2"), 1, 2);
        save_folders(&p.own, std::slice::from_ref(&old));
        let s = app(&p);
        let found = s.timelapse.found.clone().unwrap();
        assert_eq!(found.colonies.len(), 2);
        assert!(found.missing.iter().any(|m| m.ends_with("Greenhaven")));
        // Only the index was written, and only under RimHub's own folder.
        assert!(frames::index_file(&p.own).is_file());
        assert_eq!(
            std::fs::read_dir(old.join("Windseed/tile-0,2"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn the_switches_change_what_is_shown_and_a_made_up_window_shows_made_up_colonies() {
        let mut s = App::demo();
        made_up_pr(&mut s, true);
        s.apply(&Action::TimelapseScan).unwrap();
        let found = s.timelapse.found.clone().unwrap();
        let green = &found.colonies[0];
        assert!(green.reloaded() > 0);
        let shown = |s: &App| green.shown(s.timelapse.keep_reloaded).count();
        let before = shown(&s);
        s.apply(&Action::TimelapseKeepReloaded { on: true })
            .unwrap();
        assert_eq!(shown(&s), before + green.reloaded());
        // Without the mod there are no made-up pictures to show.
        let mut none = App::demo();
        none.apply(&Action::TimelapseScan).unwrap();
        assert!(none.timelapse.found.is_none());
    }

    #[test]
    fn the_estimate_uses_the_players_pictures_when_they_were_made_at_this_height() {
        let mut s = App::demo();
        made_up_pr(&mut s, true);
        s.apply(&Action::TimelapseScan).unwrap();
        let mut setup = current_setup(&s);
        setup.height = 1080;
        assert!(matches!(
            estimate_basis(&s, &setup),
            (setup::Basis::Frames(_), true)
        ));
        setup.height = 2160;
        assert!(matches!(
            estimate_basis(&s, &setup),
            (setup::Basis::Aspect(_), true)
        ));
        assert!(matches!(
            estimate_basis(&App::demo(), &setup),
            (setup::Basis::Aspect(_), false)
        ));
    }
}
