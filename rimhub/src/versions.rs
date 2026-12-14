//! Opt-in local version snapshots of local mods, and rollback into a separate local copy.
//!
//! # What it does, and what it never does
//!
//! - Off until the player opts in. The opt-in is a marker file in the store, which is RimHub's
//!   own folder (`<data>/RimHub/versions`), never the game's or Steam's.
//! - Only local mods (the game's `Mods` folder) are archived; Workshop and official folders are
//!   Steam-managed and refused. Archiving only reads the mod folder.
//! - Any symbolic link, junction or other reparse point in the mod refuses the whole snapshot.
//! - Every file is hashed (SHA-256) while it is copied. The folder is listed again afterwards;
//!   a file that changed, appeared or vanished abandons the archive. Archives are built in a
//!   temporary folder beside their final place and renamed in only when complete, so a full
//!   disk or a crash leaves no half archive.
//! - Restore never overwrites: it builds a new, separately named folder beside the original in
//!   the local Mods folder, checking each archived file against its hash, and renames it in
//!   whole. Both copies then share a package ID; the player picks one in Mods as for any other
//!   duplicate. Undo removes that restored folder only while it still matches the archive.
//! - One job at a time on a worker thread. Snapshots are capped by file count and bytes, and
//!   only the newest `KEEP` per package are kept.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::app::{Action, App};
use crate::language::tr;
use crate::tr;

/// Files in one snapshot, at most.
pub const MAX_FILES: usize = 20_000;
/// Bytes in one snapshot, at most.
pub const MAX_BYTES: u64 = 4 << 30;
/// Snapshots kept per package ID; the oldest beyond this go after a new one is complete.
pub const KEEP: usize = 3;
/// Snapshots read when listing the store, at most.
const MAX_LISTED: usize = 500;
const MANIFEST: &str = "manifest.json";
const RESTORED: &str = "restored.json";
const FILES: &str = "files";
const OPTED_IN: &str = "enabled";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Relative to the mod folder, `/`-separated.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub id: String,
    pub package_id: String,
    pub name: String,
    /// Where the archived copy came from, such as "Local".
    pub source: String,
    pub mod_version: String,
    pub game_version: String,
    /// The original folder's name in the local Mods folder.
    pub folder: String,
    /// Seconds since 1970.
    pub created: u64,
    pub bytes: u64,
    pub files: Vec<Entry>,
}

/// What a listing keeps of a snapshot: its manifest without the file list.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub dir: PathBuf,
    pub id: String,
    pub package_id: String,
    pub mod_version: String,
    pub game_version: String,
    pub created: u64,
    pub bytes: u64,
    pub files: usize,
    /// Restored copies made from it that haven't been undone.
    pub restored: Vec<PathBuf>,
}

/// What the worker sends back: the message for the status bar, the store as it now is, and a
/// fresh library when a restore or undo changed the Mods folder.
pub struct Outcome {
    pub message: Result<String, String>,
    pub opted_in: bool,
    pub list: Vec<Summary>,
    pub fresh: Option<(rimstack_core::mods::library::Library, u64)>,
}

pub type Pending = Receiver<Outcome>;

#[derive(Default)]
pub struct State {
    /// The store; `None` turns the feature off entirely (headless runs, tests by default).
    pub root: Option<PathBuf>,
    pub opted_in: bool,
    pub list: Vec<Summary>,
    pub pending: Option<Pending>,
}

impl State {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Bytes the store holds.
    pub fn usage(&self) -> u64 {
        self.list.iter().map(|s| s.bytes).sum()
    }

    pub fn of(&self, package_id: &str) -> impl Iterator<Item = &Summary> {
        let key = package_id.to_ascii_lowercase();
        self.list
            .iter()
            .filter(move |s| s.package_id.to_ascii_lowercase() == key)
    }
}

/// A mod RimHub may archive: a readable local mod, with the paths its jobs need.
struct Target {
    name: String,
    package_id: String,
    mod_version: String,
    game_version: String,
    source: PathBuf,
    local: PathBuf,
    workshop: Option<PathBuf>,
    home: PathBuf,
    paths: rimstack_core::rimworld::paths::Paths,
}

fn target(app: &App, uid: u32) -> Option<Target> {
    use rimstack_core::rimworld::paths::Source;
    let game = app.game.as_ref()?;
    let m = app.mods.get(uid)?;
    let installed = game.library.get(m.installed?)?;
    if installed.source != Source::Local || m.id.is_empty() {
        return None;
    }
    Some(Target {
        name: m.name.clone(),
        package_id: m.id.clone(),
        mod_version: m.version.clone(),
        game_version: game.library.game_version.clone(),
        source: installed.path.clone(),
        local: game.paths.local_mods()?,
        workshop: game.paths.workshop.clone(),
        home: game.home.clone(),
        paths: game.paths.clone(),
    })
}

/// The mod can be archived now: opted in, idle, and a local mod.
pub fn can_snapshot(app: &App, uid: u32) -> bool {
    app.versions.opted_in && !app.versions.busy() && target(app, uid).is_some()
}

/// The mod is local, so snapshots apply to it at all (whether or not the player opted in).
pub fn applies(app: &App, uid: u32) -> bool {
    app.versions.root.is_some() && target(app, uid).is_some()
}

/// Lists the store on the worker, when idle. Harmless before opt-in: it reads only the store.
pub fn refresh(app: &mut App) {
    if let Some(root) = app.versions.root.clone()
        && !app.versions.busy()
    {
        let _ = spawn(app, move || Ok(String::new()), root, None);
    }
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    let root = app
        .versions
        .root
        .clone()
        .ok_or_else(|| tr("Local versions are available in the window"))?;
    let own_confirm = |app: &App| {
        app.confirm
            .as_ref()
            .is_some_and(|ask| matches!(ask.go, Action::VersionRestoreConfirm { .. }))
    };
    if matches!(action, Action::VersionRestoreCancel) {
        if own_confirm(&*app) {
            app.confirm = None;
        }
        return Ok(tr("Restore cancelled").into());
    }
    if app.versions.busy() {
        return Err(tr("Another local version job is still running").into());
    }
    let snapshot_of = |app: &App, name: &str, id: &str| -> Result<(u32, Summary), String> {
        let uid = app
            .find(name)
            .ok_or_else(|| tr!("no mod is named {}", name))?;
        let m = app
            .mods
            .get(uid)
            .ok_or_else(|| tr!("no mod is named {}", name))?;
        let found = app
            .versions
            .of(&m.id)
            .find(|s| s.id == id)
            .cloned()
            .ok_or_else(|| tr("That local version is no longer there"))?;
        Ok((uid, found))
    };
    match action {
        Action::VersionsOptIn { on } => {
            let on = *on;
            let store = root.clone();
            spawn(
                app,
                move || {
                    let marker = root.join(OPTED_IN);
                    if on {
                        fs::create_dir_all(&root)
                            .and_then(|_| fs::write(&marker, b"1"))
                            .map_err(|why| tr!("Could not turn on local versions: {}", why))?;
                        Ok(tr("Local versions are on").into())
                    } else {
                        match fs::remove_file(&marker) {
                            Err(why) if why.kind() != io::ErrorKind::NotFound => {
                                Err(tr!("Could not turn off local versions: {}", why))
                            }
                            _ => Ok(tr("Local versions are off; archives are kept").into()),
                        }
                    }
                },
                store,
                None,
            )?;
            Ok(tr("Updating local versions…").into())
        }
        Action::VersionSnapshot { name } => {
            if !app.versions.opted_in {
                return Err(tr("Turn on local versions first").into());
            }
            let uid = app
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", name))?;
            let t = target(app, uid)
                .ok_or_else(|| tr("Only mods in the game's Mods folder can be archived"))?;
            let store = root.clone();
            spawn(
                app,
                move || {
                    let folder = t
                        .source
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let meta = Meta {
                        package_id: t.package_id,
                        name: t.name.clone(),
                        source: "Local".into(),
                        mod_version: t.mod_version,
                        game_version: t.game_version,
                        folder,
                    };
                    take(&t.source, &t.local, &store, meta, KEEP)
                        .map(|_| tr!("Saved a local version of {}", t.name))
                },
                root,
                None,
            )?;
            Ok(tr("Saving a local version…").into())
        }
        Action::VersionRestore { name, id } => {
            let (uid, found) = snapshot_of(&*app, name, id)?;
            let t = target(app, uid)
                .ok_or_else(|| tr("Only mods in the game's Mods folder can be restored"))?;
            let dest = t.local.join(restored_name(&t.source, &found.id));
            app.confirm = Some(crate::confirm::Ask {
                setting: None,
                title: tr!(
                    "Restore {} {} as a separate copy",
                    t.name,
                    found.mod_version
                ),
                lines: vec![
                    dest.display().to_string(),
                    tr("The current copy is left as it is. Choose which copy to use in Mods.")
                        .into(),
                ],
                go_label: "Restore",
                danger: false,
                go: Action::VersionRestoreConfirm {
                    name: format!("#{uid}"),
                    id: found.id,
                },
                cancel: Action::VersionRestoreCancel,
                dont_ask: false,
            });
            Ok(tr("Confirm restoring a local version").into())
        }
        Action::VersionRestoreConfirm { name, id } => {
            if own_confirm(&*app) {
                app.confirm = None;
            }
            let (uid, found) = snapshot_of(&*app, name, id)?;
            let t = target(app, uid)
                .ok_or_else(|| tr("Only mods in the game's Mods folder can be restored"))?;
            let reload = (t.home.clone(), t.paths.clone());
            let folder = restored_name(&t.source, &found.id);
            spawn(
                app,
                move || {
                    let forbidden: Vec<PathBuf> = t.workshop.into_iter().collect();
                    restore(&found.dir, &t.local, &folder, &forbidden)
                        .map(|_| tr!("Restored {} as {}", t.name, folder))
                },
                root,
                Some(reload),
            )?;
            Ok(tr("Restoring a local version…").into())
        }
        Action::VersionRestoreUndo { name, id } => {
            let (uid, found) = snapshot_of(&*app, name, id)?;
            let t = target(app, uid)
                .ok_or_else(|| tr("Only mods in the game's Mods folder can be restored"))?;
            if found.restored.iter().any(|path| {
                path.parent() != Some(t.local.as_path())
                    || !path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|name| name.ends_with(&format!("-v{}", found.id)))
                    || app
                        .mods
                        .list(crate::model::Side::Active)
                        .iter()
                        .filter_map(|&id| target(app, id))
                        .any(|active| active.source == *path)
            }) {
                return Err(tr("Only inactive restored copies can be removed").into());
            }
            let reload = (t.home.clone(), t.paths.clone());
            spawn(
                app,
                move || {
                    let mut undone = 0;
                    for dest in &found.restored {
                        undo(&found.dir, &t.local, dest)?;
                        undone += 1;
                    }
                    Ok(crate::tr_n!(
                        undone,
                        "Removed {} restored copy",
                        "Removed {} restored copies"
                    ))
                },
                root,
                Some(reload),
            )?;
            Ok(tr("Undoing the restore…").into())
        }
        Action::VersionDelete { name, id } => {
            let (_, found) = snapshot_of(&*app, name, id)?;
            let store = root.clone();
            spawn(
                app,
                move || delete(&found.dir, &store).map(|_| tr("Deleted the local version").into()),
                root,
                None,
            )?;
            Ok(tr("Deleting a local version…").into())
        }
        _ => Err(tr("Not a local version action").into()),
    }
}

type Reload = (PathBuf, rimstack_core::rimworld::paths::Paths);

fn spawn(
    app: &mut App,
    work: impl FnOnce() -> Result<String, String> + Send + 'static,
    root: PathBuf,
    reload: Option<Reload>,
) -> Result<(), String> {
    let waker = app
        .waker
        .clone()
        .ok_or_else(|| tr("Local versions are available in the window"))?;
    let locale = crate::language::current_locale();
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("local-versions".into())
        .spawn(move || {
            crate::language::install(Some(locale));
            let message = work();
            let fresh = reload
                .filter(|_| message.is_ok())
                .and_then(|(home, paths)| crate::game::Game::load(home, &paths).ok())
                .map(|game| (game.library, game.mod_stamp));
            let _ = tx.send(Outcome {
                message,
                opted_in: root.join(OPTED_IN).is_file(),
                list: scan(&root),
                fresh,
            });
            waker();
        })
        .map_err(|why| tr!("Could not start the local version job: {}", why))?;
    app.versions.pending = Some(rx);
    Ok(())
}

pub fn poll(app: &mut App) -> bool {
    let Some(rx) = &app.versions.pending else {
        return false;
    };
    let outcome = match rx.try_recv() {
        Ok(outcome) => outcome,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => {
            app.versions.pending = None;
            app.notice = tr("The local version job stopped").into();
            return true;
        }
    };
    app.versions.pending = None;
    app.versions.opted_in = outcome.opted_in;
    app.versions.list = outcome.list;
    if let Some((library, stamp)) = outcome.fresh
        && app.game.is_some()
    {
        crate::live::take_library(app, library, stamp);
    }
    match outcome.message {
        Ok(m) if m.is_empty() => {}
        Ok(m) | Err(m) => app.notice = m,
    }
    true
}

// ---- The file work: plain functions over paths, so tests drive them on temp folders. ----

pub struct Meta {
    pub package_id: String,
    pub name: String,
    pub source: String,
    pub mod_version: String,
    pub game_version: String,
    pub folder: String,
}

/// A symbolic link, junction or other reparse point: never followed, never archived.
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// What a file looked like when listed, to notice it changing while it's copied.
#[derive(PartialEq, Debug)]
struct Seen {
    path: String,
    size: u64,
    modified: Option<std::time::SystemTime>,
}

/// Every file under `root`, sorted, refusing links and anything past the caps.
fn list(root: &Path) -> Result<Vec<Seen>, String> {
    let meta = fs::symlink_metadata(root).map_err(|why| tr!("Could not open the mod: {}", why))?;
    if is_link(&meta) || !meta.is_dir() {
        return Err(tr("The mod folder is a link, which is never archived").into());
    }
    let mut out = Vec::new();
    let mut bytes = 0u64;
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = root.join(&rel);
        let entries = fs::read_dir(&dir).map_err(|why| tr!("Could not read the mod: {}", why))?;
        for entry in entries {
            let entry = entry.map_err(|why| tr!("Could not read the mod: {}", why))?;
            let meta = fs::symlink_metadata(entry.path())
                .map_err(|why| tr!("Could not read the mod: {}", why))?;
            let child = rel.join(entry.file_name());
            if is_link(&meta) {
                return Err(tr!(
                    "{} is a link; mods with links are never archived",
                    child.display()
                ));
            }
            if meta.is_dir() {
                stack.push(child);
            } else if meta.is_file() {
                let path = slash(&child)
                    .ok_or_else(|| tr!("{} has a name that can't be archived", child.display()))?;
                bytes += meta.len();
                out.push(Seen {
                    path,
                    size: meta.len(),
                    modified: meta.modified().ok(),
                });
                if out.len() > MAX_FILES || bytes > MAX_BYTES {
                    return Err(tr("The mod is too large to archive").into());
                }
            } else {
                return Err(tr!("{} is not a plain file", child.display()));
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn slash(rel: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = rel
        .components()
        .map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    Some(parts?.join("/"))
}

/// A manifest path, checked to stay inside the folder it's joined to.
fn safe_rel(path: &str) -> Option<PathBuf> {
    let rel = PathBuf::from(path);
    (!path.is_empty()
        && !path.contains(['\\', ':'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
        && rel.components().all(|c| matches!(c, Component::Normal(_))))
    .then_some(rel)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Copies one file, hashing exactly the bytes written. `create_new` never replaces anything.
fn copy_hashed(from: &Path, to: &Path) -> io::Result<(u64, String)> {
    let mut reader = File::open(from)?;
    let mut writer = File::create_new(to)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
        size += n as u64;
    }
    writer.sync_all()?;
    Ok((size, hex(&hash.finalize())))
}

fn hash_file(path: &Path) -> io::Result<(u64, String)> {
    let mut reader = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex(&hash.finalize())))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A package ID as a folder name.
fn folder_key(package_id: &str) -> String {
    let key: String = package_id
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    if key.chars().all(|c| c == '.') {
        format!("_{key}")
    } else {
        key
    }
}

fn restored_name(source: &Path, id: &str) -> String {
    let base = source
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mod".into());
    format!("{base}-v{id}")
}

/// `a` is `b` or inside it, once both are resolved.
fn within(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a.starts_with(b),
        _ => false,
    }
}

// Windows scanners may briefly hold new files open without delete sharing.
// Retry on the worker only, always rechecking that the destination is unused.
fn publish_dir(from: &Path, to: &Path) -> io::Result<()> {
    for delay in [0, 20, 50, 100, 200, 400] {
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        match to.symlink_metadata() {
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        match fs::rename(from, to) {
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(5 | 32 | 33))
                    && delay < 400 =>
            {
                continue;
            }
            result => return result,
        }
    }
    unreachable!()
}

/// Archives `source` (a folder directly in `local`) into `store`, then keeps the newest `keep`.
pub fn take(
    source: &Path,
    local: &Path,
    store: &Path,
    meta: Meta,
    keep: usize,
) -> Result<Summary, String> {
    take_with(source, local, store, meta, keep, &|| {})
}

fn take_with(
    source: &Path,
    local: &Path,
    store: &Path,
    meta: Meta,
    keep: usize,
    after_copy: &dyn Fn(),
) -> Result<Summary, String> {
    if meta.package_id.trim().is_empty() {
        return Err(tr("The mod has no package ID").into());
    }
    let (Ok(src), Ok(loc)) = (source.canonicalize(), local.canonicalize()) else {
        return Err(tr("The mod folder is no longer available").into());
    };
    if src.parent() != Some(loc.as_path()) {
        return Err(tr("Only mods in the game's Mods folder can be archived").into());
    }
    if store.starts_with(local) || within(store, &loc) || within(&loc, store) {
        return Err(tr("The archive folder must be outside the game's Mods folder").into());
    }
    let before = list(source)?;
    let parent = store.join(folder_key(&meta.package_id));
    fs::create_dir_all(&parent).map_err(|why| tr!("Could not prepare the archive: {}", why))?;
    if !within(&parent, store)
        || within(&parent, &loc)
        || parent.symlink_metadata().is_ok_and(|m| is_link(&m))
    {
        return Err(tr("The archive folder must be outside the game's Mods folder").into());
    }
    // Built beside its final place; dropped (and so removed) on any failure.
    let temp = tempfile::Builder::new()
        .prefix(".partial-")
        .tempdir_in(&parent)
        .map_err(|why| tr!("Could not prepare the archive: {}", why))?;
    let files_dir = temp.path().join(FILES);
    let mut files = Vec::with_capacity(before.len());
    let mut bytes = 0u64;
    for seen in &before {
        let rel = safe_rel(&seen.path).ok_or_else(|| tr("A file name can't be archived"))?;
        let to = files_dir.join(&rel);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir).map_err(|why| tr!("Could not write the archive: {}", why))?;
        }
        let (size, sha256) = copy_hashed(&source.join(&rel), &to)
            .map_err(|why| tr!("Could not write the archive: {}", why))?;
        if size != seen.size {
            return Err(tr("The mod changed while it was archived; nothing was kept").into());
        }
        bytes += size;
        files.push(Entry {
            path: seen.path.clone(),
            size,
            sha256,
        });
    }
    after_copy();
    if list(source)? != before {
        return Err(tr("The mod changed while it was archived; nothing was kept").into());
    }
    // Ids sort by time: a stamp in milliseconds, kept above every existing one in this package
    // so two snapshots in the same instant still order newest last.
    let last = fs::read_dir(&parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .split('-')
                .next()?
                .parse::<u64>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    let stamp = now_ms().max(last.saturating_add(1));
    let created = stamp / 1000;
    let mut digest = Sha256::new();
    for f in &files {
        digest.update(f.path.as_bytes());
        digest.update(f.sha256.as_bytes());
    }
    let id = format!("{stamp:013}-{}", &hex(&digest.finalize())[..8]);
    let manifest = Manifest {
        format: 1,
        id: id.clone(),
        package_id: meta.package_id,
        name: meta.name,
        source: meta.source,
        mod_version: meta.mod_version,
        game_version: meta.game_version,
        folder: meta.folder,
        created,
        bytes,
        files,
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(|why| why.to_string())?;
    fs::write(temp.path().join(MANIFEST), json)
        .map_err(|why| tr!("Could not write the archive: {}", why))?;
    let dir = parent.join(&id);
    if dir.symlink_metadata().is_ok() {
        return Err(tr("This version is archived already").into());
    }
    let kept = temp.keep();
    publish_dir(&kept, &dir).map_err(|why| {
        let _ = fs::remove_dir_all(&kept);
        tr!("Could not finish the archive: {}", why)
    })?;
    prune(&parent, keep);
    read_summary(&dir).ok_or_else(|| tr("Could not read the archive back").into())
}

/// Removes the oldest snapshots in one package's folder beyond `keep`, and stale partials.
fn prune(parent: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut done: Vec<Summary> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(s) = read_summary(&path) {
            done.push(s);
        }
    }
    done.sort_by(|a, b| b.id.cmp(&a.id));
    for old in done.into_iter().skip(keep.max(1)) {
        // Archives with live restored copies stay, so their undo keeps working.
        if old.restored.is_empty() {
            let _ = fs::remove_dir_all(&old.dir);
        }
    }
}

fn read_manifest(dir: &Path) -> Option<Manifest> {
    let meta = fs::symlink_metadata(dir).ok()?;
    if is_link(&meta) || !meta.is_dir() {
        return None;
    }
    let manifest = dir.join(MANIFEST);
    let info = manifest.symlink_metadata().ok()?;
    if !info.is_file() || is_link(&info) || info.len() > 32 * 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(manifest).ok()?;
    let m: Manifest = serde_json::from_slice(&bytes).ok()?;
    (m.format == 1
        && m.files.len() <= MAX_FILES
        && dir.file_name()?.to_str()? == m.id
        && m.files
            .iter()
            .try_fold(0u64, |total, e| total.checked_add(e.size))
            == Some(m.bytes)
        && m.bytes <= MAX_BYTES)
        .then_some(m)
}

fn read_restored(dir: &Path) -> Vec<PathBuf> {
    fs::read(dir.join(RESTORED))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<PathBuf>>(&b).ok())
        .unwrap_or_default()
}

fn write_restored(dir: &Path, list: &[PathBuf]) -> Result<(), String> {
    let path = dir.join(RESTORED);
    if list.is_empty() {
        return match fs::remove_file(&path) {
            Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why.to_string()),
            _ => Ok(()),
        };
    }
    let json = serde_json::to_vec_pretty(list).map_err(|why| why.to_string())?;
    fs::write(path, json).map_err(|why| why.to_string())
}

fn read_summary(dir: &Path) -> Option<Summary> {
    let m = read_manifest(dir)?;
    Some(Summary {
        dir: dir.to_path_buf(),
        id: m.id,
        package_id: m.package_id,
        mod_version: m.mod_version,
        game_version: m.game_version,
        created: m.created,
        bytes: m.bytes,
        files: m.files.len(),
        restored: read_restored(dir),
    })
}

/// Every complete snapshot in the store, newest first, at most `MAX_LISTED`.
pub fn scan(store: &Path) -> Vec<Summary> {
    let mut out = Vec::new();
    let Ok(packages) = fs::read_dir(store) else {
        return out;
    };
    'outer: for package in packages.flatten() {
        let Ok(snaps) = fs::read_dir(package.path()) else {
            continue;
        };
        for snap in snaps.flatten() {
            if out.len() >= MAX_LISTED {
                break 'outer;
            }
            if let Some(s) = read_summary(&snap.path()) {
                out.push(s);
            }
        }
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// Restores the snapshot at `snapshot` as `local/<folder>`, a new folder, verifying every hash.
/// `forbidden` are Steam-managed roots the destination must never be inside.
pub fn restore(
    snapshot: &Path,
    local: &Path,
    folder: &str,
    forbidden: &[PathBuf],
) -> Result<PathBuf, String> {
    let m = read_manifest(snapshot).ok_or_else(|| tr("The local version can't be read"))?;
    if folder.is_empty() || safe_rel(folder).is_none_or(|r| r.components().count() != 1) {
        return Err(tr("The restored folder name is not usable").into());
    }
    let meta = fs::symlink_metadata(local)
        .map_err(|why| tr!("Could not open {}: {}", local.display(), why))?;
    if is_link(&meta) || !meta.is_dir() {
        return Err(tr!(
            "Could not open {}: {}",
            local.display(),
            "not a folder"
        ));
    }
    if forbidden
        .iter()
        .any(|f| within(local, f) || within(f, local))
    {
        return Err(tr("Restoring into Steam's folders is not allowed").into());
    }
    let dest = local.join(folder);
    if dest.symlink_metadata().is_ok() {
        return Err(tr!("{} is there already", dest.display()));
    }
    let temp = tempfile::Builder::new()
        .prefix(".rimhub-restore-")
        .tempdir_in(local)
        .map_err(|why| tr!("Could not prepare the restore: {}", why))?;
    let built = temp.path().join("mod");
    fs::create_dir(&built).map_err(|why| tr!("Could not prepare the restore: {}", why))?;
    let from_root = snapshot.join(FILES);
    if !within(&from_root, snapshot) || list(&from_root)?.len() != m.files.len() {
        return Err(tr("The local version is damaged").into());
    }
    for e in &m.files {
        let rel = safe_rel(&e.path).ok_or_else(|| tr("The local version is damaged"))?;
        let from = from_root.join(&rel);
        let fm = fs::symlink_metadata(&from).map_err(|_| tr("The local version is damaged"))?;
        if is_link(&fm) || !fm.is_file() || fm.len() != e.size || !within(&from, &from_root) {
            return Err(tr("The local version is damaged").into());
        }
        let to = built.join(&rel);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir).map_err(|why| tr!("Could not restore: {}", why))?;
        }
        let (size, sha) =
            copy_hashed(&from, &to).map_err(|why| tr!("Could not restore: {}", why))?;
        if size != e.size || sha != e.sha256 {
            return Err(tr("The local version is damaged; nothing was restored").into());
        }
    }
    // Recorded before the rename, so a crash between the two never leaves an untracked copy.
    let mut restored = read_restored(snapshot);
    restored.push(dest.clone());
    write_restored(snapshot, &restored).map_err(|why| tr!("Could not restore: {}", why))?;
    if let Err(why) = publish_dir(&built, &dest) {
        restored.pop();
        let _ = write_restored(snapshot, &restored);
        return Err(tr!("Could not finish restoring: {}", why));
    }
    Ok(dest)
}

/// Removes a restored copy, only while it is exactly the archived version (no file added,
/// removed or changed), and only from inside `local`.
pub fn undo(snapshot: &Path, local: &Path, dest: &Path) -> Result<(), String> {
    let m = read_manifest(snapshot).ok_or_else(|| tr("The local version can't be read"))?;
    let mut restored = read_restored(snapshot);
    if !restored.iter().any(|p| p == dest) {
        return Err(tr("That copy was not restored by RimHub").into());
    }
    let forget = |restored: &mut Vec<PathBuf>| {
        restored.retain(|p| p != dest);
        write_restored(snapshot, restored).map_err(|why| tr!("Could not undo: {}", why))
    };
    if dest.symlink_metadata().is_err() {
        // Already gone: the player removed it. Nothing to delete.
        return forget(&mut restored);
    }
    let (Ok(d), Ok(l)) = (dest.canonicalize(), local.canonicalize()) else {
        return Err(tr("The restored copy can't be checked").into());
    };
    if d.parent() != Some(l.as_path()) {
        return Err(tr("The restored copy is not in the game's Mods folder").into());
    }
    let now = list(dest)?;
    let same_files = now.len() == m.files.len()
        && now
            .iter()
            .zip(&m.files)
            .all(|(n, e)| n.path == e.path && n.size == e.size);
    let unchanged = same_files
        && m.files.iter().all(|e| {
            safe_rel(&e.path)
                .and_then(|rel| hash_file(&dest.join(rel)).ok())
                .is_some_and(|(_, sha)| sha == e.sha256)
        });
    if !unchanged {
        return Err(tr(
            "The restored copy was changed since it was restored, so it was kept; remove it from Inactive",
        )
        .into());
    }
    fs::remove_dir_all(dest).map_err(|why| tr!("Could not undo: {}", why))?;
    forget(&mut restored)
}

/// Deletes one snapshot from the store, refusing while a restored copy of it remains.
pub fn delete(snapshot: &Path, store: &Path) -> Result<(), String> {
    if !within(snapshot, store) || read_manifest(snapshot).is_none() {
        return Err(tr("That local version is no longer there").into());
    }
    if !read_restored(snapshot).is_empty() {
        return Err(tr("Undo its restored copy first").into());
    }
    fs::remove_dir_all(snapshot).map_err(|why| tr!("Could not delete: {}", why))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fixture {
        _tmp: tempfile::TempDir,
        local: PathBuf,
        store: PathBuf,
        source: PathBuf,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("Game/Mods");
        let store = tmp.path().join("Data/RimHub/versions");
        let source = local.join("Fake");
        fs::create_dir_all(source.join("About")).unwrap();
        fs::create_dir_all(source.join("Defs/Sub")).unwrap();
        fs::write(
            source.join("About/About.xml"),
            "<ModMetaData><packageId>made.up.fake</packageId></ModMetaData>",
        )
        .unwrap();
        fs::write(source.join("Defs/Sub/a.xml"), "one").unwrap();
        Fixture {
            _tmp: tmp,
            local,
            store,
            source,
        }
    }

    fn meta() -> Meta {
        Meta {
            package_id: "Made.Up.Fake".into(),
            name: "Fake".into(),
            source: "Local".into(),
            mod_version: "1.0".into(),
            game_version: "1.6".into(),
            folder: "Fake".into(),
        }
    }

    fn snapshot_dirs(store: &Path) -> Vec<PathBuf> {
        scan(store).into_iter().map(|s| s.dir).collect()
    }

    #[test]
    fn snapshot_then_restore_round_trips_into_a_separate_copy() {
        let f = fixture();
        let s = take(&f.source, &f.local, &f.store, meta(), KEEP).unwrap();
        assert_eq!(s.files, 2);
        let about = fs::metadata(f.source.join("About/About.xml"))
            .unwrap()
            .len();
        assert_eq!(s.bytes, 3 + about);
        fs::write(f.source.join("Defs/Sub/a.xml"), "two").unwrap();

        let dest = restore(&s.dir, &f.local, "Fake-vold", &[]).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("Defs/Sub/a.xml")).unwrap(),
            "one"
        );
        // The live copy is untouched.
        assert_eq!(
            fs::read_to_string(f.source.join("Defs/Sub/a.xml")).unwrap(),
            "two"
        );
        assert_eq!(scan(&f.store)[0].restored, vec![dest.clone()]);
        // Never over an existing folder.
        assert!(restore(&s.dir, &f.local, "Fake-vold", &[]).is_err());

        undo(&s.dir, &f.local, &dest).unwrap();
        assert!(!dest.exists());
        assert!(scan(&f.store)[0].restored.is_empty());
        assert!(f.source.exists());
        // No temporary folders are left behind.
        let left: Vec<_> = fs::read_dir(&f.local).unwrap().flatten().collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn a_damaged_archive_restores_nothing() {
        let f = fixture();
        let s = take(&f.source, &f.local, &f.store, meta(), KEEP).unwrap();
        fs::write(s.dir.join("files/Defs/Sub/a.xml"), "evil").unwrap();
        assert!(restore(&s.dir, &f.local, "Fake-v1", &[]).is_err());
        assert!(!f.local.join("Fake-v1").exists());
        assert_eq!(fs::read_dir(&f.local).unwrap().count(), 1);
        assert!(scan(&f.store)[0].restored.is_empty());
    }

    #[test]
    fn a_manifest_path_that_escapes_is_refused() {
        let f = fixture();
        let s = take(&f.source, &f.local, &f.store, meta(), KEEP).unwrap();
        let mut m = read_manifest(&s.dir).unwrap();
        m.files[0].path = "../../outside.txt".into();
        fs::write(s.dir.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
        assert!(restore(&s.dir, &f.local, "Fake-v1", &[]).is_err());
        assert!(!f.local.join("Fake-v1").exists());
        assert!(restore(&s.dir, &f.local, "../escape", &[]).is_err());
    }

    #[test]
    fn a_change_during_copying_abandons_the_archive() {
        let f = fixture();
        let touched = Cell::new(false);
        let poke = || {
            fs::write(f.source.join("Defs/new.xml"), "late").unwrap();
            touched.set(true);
        };
        let got = take_with(&f.source, &f.local, &f.store, meta(), KEEP, &poke);
        assert!(touched.get());
        assert!(got.is_err());
        assert!(scan(&f.store).is_empty());
        // The partial folder went with it.
        let parent = f.store.join("made.up.fake");
        assert_eq!(fs::read_dir(parent).unwrap().count(), 0);
    }

    #[test]
    fn undo_keeps_a_restored_copy_the_player_changed() {
        let f = fixture();
        let s = take(&f.source, &f.local, &f.store, meta(), KEEP).unwrap();
        let dest = restore(&s.dir, &f.local, "Fake-v1", &[]).unwrap();
        fs::write(dest.join("Defs/mine.xml"), "edit").unwrap();
        assert!(undo(&s.dir, &f.local, &dest).is_err());
        assert!(dest.join("Defs/mine.xml").exists());
        // Deleting the archive is refused while its restored copy remains.
        assert!(delete(&s.dir, &f.store).is_err());
        // Once the player removes it themselves, undo just forgets it.
        fs::remove_dir_all(&dest).unwrap();
        undo(&s.dir, &f.local, &dest).unwrap();
        delete(&s.dir, &f.store).unwrap();
        assert!(scan(&f.store).is_empty());
    }

    #[test]
    fn only_mods_directly_in_the_local_folder_are_archived() {
        let f = fixture();
        let elsewhere = f.local.parent().unwrap().join("Workshop/123");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("x"), "x").unwrap();
        assert!(take(&elsewhere, &f.local, &f.store, meta(), KEEP).is_err());
        // The store may not sit inside the Mods folder.
        let inside = f.local.join("store");
        assert!(take(&f.source, &f.local, &inside, meta(), KEEP).is_err());
    }

    #[test]
    fn restore_refuses_steam_managed_roots() {
        let f = fixture();
        let s = take(&f.source, &f.local, &f.store, meta(), KEEP).unwrap();
        let steam = f.local.clone();
        assert!(restore(&s.dir, &f.local, "Fake-v1", &[steam]).is_err());
        assert!(!f.local.join("Fake-v1").exists());
    }

    #[test]
    fn retention_keeps_the_newest_and_those_with_restored_copies() {
        let f = fixture();
        let first = take(&f.source, &f.local, &f.store, meta(), 1).unwrap();
        let dest = restore(&first.dir, &f.local, "Fake-v1", &[]).unwrap();
        fs::write(f.source.join("Defs/Sub/a.xml"), "two").unwrap();
        let second = take(&f.source, &f.local, &f.store, meta(), 1).unwrap();
        // The first is kept: undoing its restore still needs it.
        assert_eq!(snapshot_dirs(&f.store).len(), 2);
        undo(&first.dir, &f.local, &dest).unwrap();
        fs::write(f.source.join("Defs/Sub/a.xml"), "three").unwrap();
        let third = take(&f.source, &f.local, &f.store, meta(), 1).unwrap();
        let left = snapshot_dirs(&f.store);
        assert_eq!(left, vec![third.dir]);
        assert!(!second.dir.exists());
    }

    #[test]
    fn links_inside_a_mod_refuse_the_snapshot() {
        let f = fixture();
        let target = f.local.parent().unwrap().join("secret");
        fs::create_dir_all(&target).unwrap();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&target, f.source.join("link")).is_ok();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, f.source.join("link")).is_ok();
        if !made {
            // Creating links needs a privilege some Windows accounts lack.
            return;
        }
        assert!(take(&f.source, &f.local, &f.store, meta(), KEEP).is_err());
        assert!(scan(&f.store).is_empty());
    }

    #[test]
    fn folder_keys_and_relative_paths_are_safe() {
        assert_eq!(folder_key("Some/Thing\\..x"), "some_thing_..x");
        assert!(safe_rel("a/b.xml").is_some());
        assert!(safe_rel("../a").is_none());
        assert!(safe_rel("/a").is_none());
        assert!(safe_rel("a\\..\\b").is_none());
        assert!(safe_rel("").is_none());
        assert_eq!(folder_key(".."), "_..");
    }
}
