//! The write path for mod settings files: **the only code that creates, replaces or removes a
//! file in the game's `Config` folder, apart from `modsconfig::write`** (the design test
//! `only_the_write_path_touches_config` fails the build otherwise). The editor, set aside, pack
//! import and take-back all build a [`Change`] and hand it to [`Change::run`].
//!
//! `run` blocks: call it on a thread and wake the window (`start`). Its steps, in order, each
//! refusing with a sentence and writing nothing:
//!
//! 1. the name must be a mod settings file's (`Mod_<folder>_<Class>.xml`, no path in it), and the
//!    target a plain file inside `Config`, not a link out of it;
//! 2. the game must not be running (checked again just before the move);
//! 3. the file must hold what the caller read (its SHA-256), or not exist if it didn't;
//! 4. the bytes it holds now are kept first, in `<data>/RimHub/mod-settings/backups/<unix>-<n>/`,
//!    with a line in `index.json`;
//! 5. one atomic replace (core's `atomic_file::replace_if`), or a remove, re-comparing first;
//! 6. the file is read back and compared;
//! 7. the caller notes it in the journal (History), whose take-back is a reverse `Change`
//!    through this same path, so a file changed since is refused again.
//!
//! Backups are kept 90 days and up to 500 MB, the oldest dropped first (`prune`). A file over
//! 4 MiB is never changed here. Nothing is retried: a Windows sharing violation is reported as
//! it is.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};

use rimstack_core::base::atomic_file;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::scan::MOST_BYTES;
use crate::app::App;
use crate::history::Entry;
use crate::language::tr;
use crate::tr;

/// The journal kind the take-back is registered for (`journal_writers` in `app.rs`).
pub const JOURNAL: &str = "mod-settings";

/// Backup sets older than this are dropped.
pub const KEEP_SECS: u64 = 90 * 24 * 3600;
/// The oldest sets beyond this many bytes are dropped.
pub const KEEP_BYTES: u64 = 500 * 1024 * 1024;

/// `<own>/mod-settings/backups`, with `own` RimHub's folder in the data folder.
pub fn backups_in(own: &Path) -> PathBuf {
    own.join("mod-settings").join("backups")
}

/// `<own>/mod-settings/aside`: the copies of files set aside.
pub fn aside_in(own: &Path) -> PathBuf {
    own.join("mod-settings").join("aside")
}

/// Lower-case hex SHA-256.
pub fn sha256(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// What the caller last read of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Before {
    /// The file wasn't there.
    Absent,
    /// The SHA-256 of its bytes.
    Bytes(String),
}

/// What the file becomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    /// Written as given: no byte-order mark, line-ending or encoding change.
    Bytes(Vec<u8>),
    /// Removed.
    Absent,
}

#[derive(Clone)]
pub struct Change {
    /// The game's `Config` folder (the one that holds `Mod_*.xml`).
    pub config: PathBuf,
    pub name: String,
    pub expected: Before,
    pub after: After,
    /// The journal's line.
    pub what: String,
    pub game_dir: Option<PathBuf>,
    pub home: PathBuf,
    /// Tests stub this; the app uses `maintenance::game_running`.
    pub running: fn(&Path, &Path) -> bool,
    /// RimHub's folder in the data folder (backups go under it).
    pub own: PathBuf,
    /// Also keep a copy of what's replaced or removed in `<own>/mod-settings/aside/`.
    pub aside: bool,
}

/// What a change did, and what taking it back needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undo {
    pub backup_id: String,
    pub name: String,
    /// The hash of what the file became; `None` when it was removed.
    pub sha_after: Option<String>,
    /// The `Config` folder the change was made in.
    pub config: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub undo: Undo,
    pub what: String,
}

/// A line of `index.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    id: String,
    at: u64,
    name: String,
    sha_before: Option<String>,
    sha_after: Option<String>,
    bytes: u64,
}

/// One writer of the index at a time: it's read, changed and written back whole.
static INDEX: Mutex<()> = Mutex::new(());

const ABSENT: &str = "absent";

/// Whether `name` is a mod settings file's: `Mod_<folder>_<Class>.xml`, in no folder, and never
/// `Prefs.xml`, `KeyPrefs.xml` or `ModsConfig.xml`.
pub fn check_name(name: &str) -> Result<(), String> {
    let bad = || tr!("{} isn't a mod settings file's name", format!("{name:?}"));
    let lower = name.to_ascii_lowercase();
    if name.len() > 200
        || name.contains(['/', '\\', ':', '\0'])
        || name.contains("..")
        || name.starts_with('.')
        || ["prefs.xml", "keyprefs.xml", "modsconfig.xml"].contains(&lower.as_str())
        || !lower.starts_with("mod_")
        || !lower.ends_with(".xml")
        || lower.len() < 8
    {
        return Err(bad());
    }
    // `Mod_` + one character that isn't `_` + anything + `_` + a class of letters, digits, `_`
    // and `.`: some underscore after the first character must start such a tail.
    let rest = &name[4..name.len() - 4];
    let mut chars = rest.char_indices();
    match chars.next() {
        Some((_, first)) if first != '_' => {}
        _ => return Err(bad()),
    }
    let class_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    let fits = chars.any(|(at, c)| {
        let tail = &rest[at + c.len_utf8()..];
        c == '_' && !tail.is_empty() && tail.chars().all(class_char)
    });
    fits.then_some(()).ok_or_else(bad)
}

fn outside() -> String {
    tr("That file is outside the game's Config folder").into()
}

pub fn running_says() -> String {
    tr("Close RimWorld first: it writes mod settings when it quits").into()
}

impl Change {
    fn target(&self) -> Result<PathBuf, String> {
        check_name(&self.name)?;
        let target = self.config.join(&self.name);
        match std::fs::symlink_metadata(&target) {
            Ok(about) if about.file_type().is_symlink() || !about.is_file() => {
                return Err(outside());
            }
            Ok(_) => {
                let folder = std::fs::canonicalize(&self.config).map_err(|_| outside())?;
                let real = std::fs::canonicalize(&target).map_err(|_| outside())?;
                if real.parent() != Some(folder.as_path()) {
                    return Err(outside());
                }
            }
            Err(_) => {}
        }
        Ok(target)
    }

    fn game_running(&self) -> bool {
        self.game_dir
            .as_deref()
            .is_some_and(|dir| (self.running)(dir, &self.home))
    }

    /// Steps 1 to 3 without writing anything: the target and the bytes it holds now. A set of
    /// changes is all checked before the first is run.
    fn check(&self) -> Result<(PathBuf, Option<Vec<u8>>), String> {
        // 1. The name.
        let target = self.target()?;
        // 2. The game.
        if self.game_running() {
            return Err(running_says());
        }
        // 3. Unchanged since read.
        let current = match std::fs::read(&target) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(tr!("{} can't be read: {}", self.name, e)),
        };
        match (&self.expected, &current) {
            (Before::Absent, None) => {}
            (Before::Bytes(hash), Some(bytes)) if hash.eq_ignore_ascii_case(&sha256(bytes)) => {}
            _ => return Err(self.changed()),
        }
        let too_large = || tr!("{} is too large to change here", self.name);
        let most = usize::try_from(MOST_BYTES).unwrap_or(usize::MAX);
        let new_len = match &self.after {
            After::Bytes(bytes) => bytes.len(),
            After::Absent => 0,
        };
        if current.as_ref().is_some_and(|c| c.len() > most) || new_len > most {
            return Err(too_large());
        }
        if self.after == After::Absent && current.is_none() {
            return Err(tr!("{} isn't there to remove", self.name));
        }
        Ok((target, current))
    }

    fn changed(&self) -> String {
        tr!(
            "{} changed outside RimHub since it was read; read the settings again",
            self.name
        )
    }

    /// Blocks on the disk: call it on a thread.
    pub fn run(self) -> Result<Done, String> {
        let (target, current) = self.check()?;
        let changed = || self.changed();
        // 4. The backup.
        let sha_after = match &self.after {
            After::Bytes(bytes) => Some(sha256(bytes)),
            After::Absent => None,
        };
        let id = self.back_up(current.as_deref(), sha_after.clone())?;
        // 2 again: the game may have started while the backup was written.
        if self.game_running() {
            return Err(running_says());
        }
        // 5. The replace.
        let at = |e: rimstack_core::base::error::Error| match e.kind() {
            rimstack_core::base::error::Kind::Refused => changed(),
            _ => tr!("{} couldn't be written: {}", self.name, e),
        };
        match (&self.after, &current) {
            (After::Bytes(new), Some(old)) => {
                atomic_file::replace_if(&target, old, new).map_err(at)?
            }
            (After::Bytes(new), None) => atomic_file::create_if_absent(&target, new).map_err(at)?,
            (After::Absent, Some(old)) => {
                // The same compare, then the remove.
                if std::fs::read(&target).ok().as_deref() != Some(old.as_slice()) {
                    return Err(changed());
                }
                std::fs::remove_file(&target)
                    .map_err(|e| tr!("{} couldn't be removed: {}", self.name, e))?;
            }
            (After::Absent, None) => {}
        }
        // 6. Verify.
        let now = std::fs::read(&target).ok();
        let right = match &self.after {
            After::Bytes(new) => now.as_deref() == Some(new.as_slice()),
            After::Absent => now.is_none() && !target.exists(),
        };
        if !right {
            return Err(tr!(
                "{} doesn't read back as written; the backup of it is kept",
                self.name
            ));
        }
        // Pruning is housekeeping: a failure to do it doesn't undo the change.
        prune(
            &backups_in(&self.own),
            crate::launches::now(),
            KEEP_SECS,
            KEEP_BYTES,
        );
        Ok(Done {
            undo: Undo {
                backup_id: id,
                name: self.name,
                sha_after,
                config: self.config,
            },
            what: self.what,
        })
    }

    /// Step 4: the bytes the file holds now, or a marker that there were none, and an index line.
    /// Nothing is left behind when it fails.
    fn back_up(&self, current: Option<&[u8]>, sha_after: Option<String>) -> Result<String, String> {
        let failed = |e: &dyn std::fmt::Display| {
            tr!(
                "The backup of {} couldn't be kept, so nothing was changed: {}",
                self.name,
                e
            )
        };
        let root = backups_in(&self.own);
        std::fs::create_dir_all(&root).map_err(|e| failed(&e))?;
        let at = crate::launches::now();
        let (id, folder) = (0..)
            .map(|n| format!("{at}-{n}"))
            .find_map(|id| {
                let folder = root.join(&id);
                // `create_dir` is exclusive, so two writers can't share an id.
                match std::fs::create_dir(&folder) {
                    Ok(()) => Some(Ok((id, folder))),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                    Err(e) => Some(Err(e)),
                }
            })
            .expect("the ids don't run out")
            .map_err(|e| failed(&e))?;
        let kept = (|| -> Result<(), String> {
            let file = match current {
                Some(_) => self.name.as_str(),
                None => ABSENT,
            };
            let bytes = current.unwrap_or_default();
            atomic_file::write(&folder.join(file), bytes).map_err(|e| failed(&e))?;
            if self.aside && current.is_some() {
                let copy = aside_in(&self.own).join(&id).join(&self.name);
                atomic_file::write(&copy, bytes).map_err(|e| failed(&e))?;
            }
            let _one = INDEX.lock().unwrap_or_else(|e| e.into_inner());
            let mut index = read_index(&root);
            index.push(Kept {
                id: id.clone(),
                at,
                name: self.name.clone(),
                sha_before: current.map(sha256),
                sha_after,
                bytes: bytes.len() as u64,
            });
            atomic_file::write_json(&root.join("index.json"), &index).map_err(|e| failed(&e))
        })();
        if let Err(why) = kept {
            let _ = std::fs::remove_dir_all(&folder);
            let _ = std::fs::remove_dir_all(aside_in(&self.own).join(&id));
            return Err(why);
        }
        Ok(id)
    }
}

fn read_index(root: &Path) -> Vec<Kept> {
    atomic_file::read_json(&root.join("index.json"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

/// Drops backup sets older than `max_age` seconds, then the oldest until what's left is at most
/// `max_bytes`. The newest set always stays. Returns how many sets went.
pub fn prune(root: &Path, now: u64, max_age: u64, max_bytes: u64) -> usize {
    let _one = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    let index = read_index(root);
    // Sets in the order they were made; a set's age is its newest line's.
    let mut sets: Vec<(String, u64, u64)> = Vec::new();
    for line in &index {
        match sets.iter_mut().find(|(id, ..)| *id == line.id) {
            Some((_, at, bytes)) => {
                *at = (*at).max(line.at);
                *bytes += line.bytes;
            }
            None => sets.push((line.id.clone(), line.at, line.bytes)),
        }
    }
    let newest = sets.len().saturating_sub(1);
    let old = |at: u64| now.saturating_sub(at) > max_age;
    let mut doomed: Vec<bool> = sets
        .iter()
        .enumerate()
        .map(|(n, (_, at, _))| n != newest && old(*at))
        .collect();
    let mut total: u64 = sets
        .iter()
        .zip(&doomed)
        .filter(|(_, gone)| !**gone)
        .map(|((_, _, bytes), _)| *bytes)
        .sum();
    for (n, (_, _, bytes)) in sets.iter().enumerate().take(newest) {
        if total <= max_bytes {
            break;
        }
        if !doomed[n] {
            doomed[n] = true;
            total -= bytes;
        }
    }
    let gone: Vec<&str> = sets
        .iter()
        .zip(&doomed)
        .filter(|(_, gone)| **gone)
        .map(|((id, ..), _)| id.as_str())
        .collect();
    if gone.is_empty() {
        return 0;
    }
    for id in &gone {
        let _ = std::fs::remove_dir_all(root.join(id));
    }
    let left: Vec<&Kept> = index
        .iter()
        .filter(|k| !gone.contains(&k.id.as_str()))
        .collect();
    let _ = atomic_file::write_json(&root.join("index.json"), &left);
    gone.len()
}

/// A kept backup's bytes: `Some` for a file, `None` when the file wasn't there.
fn read_backup(root: &Path, undo: &Undo) -> Result<Option<Vec<u8>>, String> {
    let folder = root.join(&undo.backup_id);
    let gone = || tr("The backup of this change is no longer kept").to_owned();
    if check_name(&undo.name).is_err()
        || undo.backup_id.contains(['/', '\\', ':'])
        || undo.backup_id.contains("..")
        || !folder.is_dir()
    {
        return Err(gone());
    }
    match std::fs::read(folder.join(&undo.name)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(_) if folder.join(ABSENT).is_file() => Ok(None),
        Err(_) => Err(gone()),
    }
}

// ---- The app's side: a thread, the journal, the take-back. ----

/// What a thread working on a change found.
pub struct Landed {
    job: Job,
    result: Result<Vec<Done>, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Job {
    SetAside,
    /// The editor's save, for this mod.
    Edit(String),
    /// Taking back this journal entry.
    Back(u64),
    /// Several files as one entry (a modpack's settings); what the status bar says when it lands.
    Many(String),
}

/// A change in flight: the window asks for the answer through `poll`.
pub type Writing = Receiver<Landed>;

/// What a journal entry's `undo` holds for a change of several files: one [`Undo`] each, in the
/// order they were written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Undos {
    many: Vec<Undo>,
}

fn undo_value(dones: &[Done]) -> serde_json::Value {
    match dones {
        [one] => serde_json::to_value(&one.undo).unwrap_or_default(),
        many => serde_json::to_value(Undos {
            many: many.iter().map(|d| d.undo.clone()).collect(),
        })
        .unwrap_or_default(),
    }
}

fn undos_of(value: &serde_json::Value) -> Result<Vec<Undo>, String> {
    let unreadable = || tr("This change can't be read, so it can't be taken back").to_owned();
    if value.get("many").is_some() {
        let many: Undos = serde_json::from_value(value.clone()).map_err(|_| unreadable())?;
        Ok(many.many)
    } else {
        serde_json::from_value(value.clone())
            .map(|one| vec![one])
            .map_err(|_| unreadable())
    }
}

/// Runs the changes in order, each through [`Change::run`]. All are checked first (the name,
/// the game, the hash of what each file holds now), so one that can't go refuses the lot before
/// any file is touched. If one still fails after the first has been written (the disk, a race),
/// those already written are put back from their backups.
pub fn run_all(changes: Vec<Change>) -> Result<Vec<Done>, String> {
    for change in &changes {
        change.check()?;
    }
    let templates = changes.clone();
    let mut done: Vec<Done> = Vec::with_capacity(changes.len());
    for change in changes {
        match change.run() {
            Ok(d) => done.push(d),
            Err(why) => {
                let before = done.len();
                for (d, template) in done.iter().zip(&templates).rev() {
                    let _ = put_back(template, &d.undo);
                }
                return Err(match before {
                    0 => why,
                    n => tr!(
                        "{} Nothing was changed: the {} files written before it were put back",
                        why,
                        n
                    ),
                });
            }
        }
    }
    Ok(done)
}

/// The reverse of one landed change, through the same path.
fn reverse(template: &Change, undo: &Undo, backup: Option<Vec<u8>>) -> Change {
    Change {
        name: undo.name.clone(),
        expected: match &undo.sha_after {
            Some(hash) => Before::Bytes(hash.clone()),
            None => Before::Absent,
        },
        after: match backup {
            Some(bytes) => After::Bytes(bytes),
            None => After::Absent,
        },
        what: String::new(),
        aside: false,
        ..template.clone()
    }
}

fn put_back(template: &Change, undo: &Undo) -> Result<(), String> {
    let backup = read_backup(&backups_in(&template.own), undo)?;
    reverse(template, undo, backup).run().map(|_| ())
}

fn change_for(app: &App, name: &str, what: String) -> Result<Change, String> {
    let config = match &app.mod_settings.source {
        super::Source::Folder(dir) => dir.clone(),
        super::Source::MadeUp => {
            return Err(tr("Made-up settings have no folder: start with --installed").into());
        }
        super::Source::Off => return Err(super::Failed::Off.said()),
    };
    let own = app
        .mod_settings
        .own
        .clone()
        .ok_or(tr("RimHub has no folder of its own to keep backups in"))?;
    let (game_dir, home) = match &app.game {
        Some(game) => (game.game_dir.clone(), game.home.clone()),
        None => (None, PathBuf::new()),
    };
    Ok(Change {
        config,
        name: name.into(),
        expected: Before::Absent,
        after: After::Absent,
        what,
        game_dir,
        home,
        running: app.options.running,
        own,
        aside: false,
    })
}

/// Sets `name` aside: the file leaves `Config`, a copy is kept in the backups and in the aside
/// folder, and the journal can put it back. `hash` is what the listing read.
pub fn set_aside(app: &mut App, name: &str, hash: Option<String>) -> Result<String, String> {
    if app.live.running {
        return Err(running_says());
    }
    let hash = hash.ok_or_else(|| tr!("{} is too large to change here", name))?;
    let mut change = change_for(app, name, tr!("Set aside {}", name))?;
    change.expected = Before::Bytes(hash);
    change.aside = true;
    start(
        app,
        vec![change],
        Job::SetAside,
        tr!("Setting {} aside…", name),
    )
}

/// Saves the editor's changes to `name`: `bytes` replace what `hash` names, through the same
/// backup and journal as any other change.
pub fn save(
    app: &mut App,
    name: &str,
    hash: String,
    bytes: Vec<u8>,
    mod_name: String,
) -> Result<String, String> {
    if app.live.running {
        return Err(running_says());
    }
    let mut change = change_for(app, name, tr!("Changed the settings of {}", mod_name))?;
    change.expected = Before::Bytes(hash);
    change.after = After::Bytes(bytes);
    let working = tr!("Saving the settings of {}…", mod_name);
    start(app, vec![change], Job::Edit(mod_name), working)
}

/// A modpack's settings files: `files` are (name, what the file held when read, new bytes).
/// One journal entry, `what`, whose take-back restores every file; `said` is the status bar's
/// line when they have landed, `working` while they are written.
pub fn import(
    app: &mut App,
    files: Vec<(String, Before, Vec<u8>)>,
    what: String,
    working: String,
    said: String,
) -> Result<String, String> {
    if app.live.running {
        return Err(running_says());
    }
    let changes = files
        .into_iter()
        .map(|(name, expected, bytes)| {
            let mut change = change_for(app, &name, what.clone())?;
            change.expected = expected;
            change.after = After::Bytes(bytes);
            Ok(change)
        })
        .collect::<Result<Vec<_>, String>>()?;
    start(app, changes, Job::Many(said), working)
}

fn start(app: &mut App, changes: Vec<Change>, job: Job, working: String) -> Result<String, String> {
    if app.mod_settings.writing.is_some() {
        return Err(tr("Still changing a settings file").into());
    }
    let Some(waker) = app.waker.clone() else {
        let result = run_all(changes);
        return land(app, Landed { job, result });
    };
    let (send, receive) = channel();
    let locale = crate::language::current_locale();
    std::thread::spawn(move || {
        crate::language::install(Some(locale));
        let _ = send.send(Landed {
            job,
            result: run_all(changes),
        });
        waker();
    });
    app.mod_settings.writing = Some(receive);
    Ok(working)
}

/// Lands a finished thread: the journal, a fresh listing, and what the status bar says.
pub fn poll(app: &mut App) -> bool {
    let Some(receive) = &app.mod_settings.writing else {
        return false;
    };
    let landed = match receive.try_recv() {
        Ok(landed) => landed,
        Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Landed {
            job: Job::SetAside,
            result: Err(tr("The change stopped before it finished").into()),
        },
    };
    app.mod_settings.writing = None;
    app.notice = land(app, landed).unwrap_or_else(|why| why);
    true
}

fn land(app: &mut App, landed: Landed) -> Result<String, String> {
    let dones = landed.result?;
    let undo = undo_value(&dones);
    let what = dones.first().map(|d| d.what.clone()).unwrap_or_default();
    let said = match landed.job {
        Job::SetAside => {
            let name = dones
                .first()
                .map(|d| d.undo.name.clone())
                .unwrap_or_default();
            let said = tr!("Set aside {}; History can put it back", name);
            app.history.note(JOURNAL, "sliders", what, undo);
            said
        }
        Job::Edit(mod_name) => {
            let said = tr!("Saved the settings of {}. Take back in History", mod_name);
            app.history.note(JOURNAL, "sliders", what, undo);
            app.mod_settings.edit = None;
            app.mod_settings.field = None;
            app.mod_settings.field_error = None;
            said
        }
        Job::Many(said) => {
            app.history.note(JOURNAL, "sliders", what, undo);
            said
        }
        Job::Back(id) => {
            app.history.took_back(id);
            // `what` already reads "Took back: …".
            let said = what.clone();
            // The take-back is a change like any other: backed up, and itself in the journal.
            app.history.note(JOURNAL, "sliders", what, undo);
            said
        }
    };
    // The folder has changed: read it again.
    super::refresh(app);
    Ok(said)
}

/// The journal's take-back: a reverse change through the same path. An entry of several files
/// is taken back newest first, all checked before the first is written.
pub fn take_back(app: &mut App, entry: &Entry) -> Result<String, String> {
    let undos = undos_of(&entry.undo)?;
    let folder = match &app.mod_settings.source {
        super::Source::Folder(dir) => Some(dir.clone()),
        _ => None,
    };
    if undos.is_empty()
        || undos
            .iter()
            .any(|u| folder.as_deref() != Some(u.config.as_path()))
    {
        return Err(tr("Those settings were set aside from another game folder").into());
    }
    if app.live.running {
        return Err(running_says());
    }
    let what = tr!("Took back: {}", entry.what);
    let mut changes = Vec::with_capacity(undos.len());
    for undo in undos.iter().rev() {
        let template = change_for(app, &undo.name, what.clone())?;
        // The backups are checked here, before anything is asked of a thread.
        let backup = read_backup(&backups_in(&template.own), undo)?;
        let mut change = reverse(&template, undo, backup);
        change.what = what.clone();
        changes.push(change);
    }
    start(
        app,
        changes,
        Job::Back(entry.id),
        tr("Taking back the change…").into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    const NAME: &str = "Mod_MadeUpFolder_Settings.xml";
    /// A byte-order mark and Windows line endings: all must come back as they were.
    const TEXT: &[u8] = b"\xEF\xBB\xBF<SettingsBlock>\r\n\t<a>1</a>\r\n</SettingsBlock>";

    fn change(p: &Place, name: &str, expected: Before, after: After) -> Change {
        Change {
            config: p.config.clone(),
            name: name.into(),
            expected,
            after,
            what: "Changed it".into(),
            game_dir: Some(p.config.clone()),
            home: p.config.clone(),
            running: |_, _| false,
            own: p.own.clone(),
            aside: false,
        }
    }

    fn put(p: &Place, bytes: &[u8]) -> PathBuf {
        let path = p.config.join(NAME);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn replace(p: &Place, new: &[u8]) -> Change {
        change(
            p,
            NAME,
            Before::Bytes(sha256(TEXT)),
            After::Bytes(new.to_vec()),
        )
    }

    fn sets(p: &Place) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(backups_in(&p.own))
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        found.sort();
        found
    }

    #[test]
    fn names_are_mod_settings_files_and_nothing_else() {
        for good in [
            "Mod_123_Settings.xml",
            "Mod_a_b_Settings.xml",
            "MOD_x_Y.XML",
            "Mod_My Mod_Settings.xml",
            "Mod_x_Settings.v2.xml",
        ] {
            assert_eq!(check_name(good), Ok(()), "{good}");
        }
        for bad in [
            "Prefs.xml",
            "KeyPrefs.xml",
            "ModsConfig.xml",
            "..\\x.xml",
            "Mod_a/../b.xml",
            "Mod_a/b_c.xml",
            "Mod_a\\b_c.xml",
            "Mod_a_c.txt",
            "Mod__a_b.xml",
            "Mod_a.xml",
            "Mod_a_.xml",
            ".Mod_a_b.xml",
            "Mod_a_b.xml:stream",
            "Mod_a_b..xml",
            "Mod_a_b\0.xml",
            "",
            "xml",
        ] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        assert!(check_name(&format!("Mod_{}_a.xml", "x".repeat(200))).is_err());
        // Nothing a bad name asks for is written.
        let p = place();
        let refused = change(&p, "Prefs.xml", Before::Absent, After::Bytes(b"x".to_vec()));
        assert!(refused.run().is_err());
        assert!(!p.config.join("Prefs.xml").exists() && sets(&p).is_empty());
    }

    #[test]
    fn a_running_game_refuses_and_so_does_one_that_starts_before_the_move() {
        let p = place();
        let path = put(&p, TEXT);
        let mut c = replace(&p, b"new");
        c.running = |_, _| true;
        let why = c.run().unwrap_err();
        assert!(why.contains("Close RimWorld"), "{why}");
        assert!(sets(&p).is_empty(), "no backup is made for a refusal");

        // Not running at the first look, running at the second (after the backup).
        static LOOKS: AtomicUsize = AtomicUsize::new(0);
        let mut c = replace(&p, b"new");
        c.running = |_, _| LOOKS.fetch_add(1, Ordering::SeqCst) >= 1;
        let why = c.run().unwrap_err();
        assert!(why.contains("Close RimWorld"), "{why}");
        assert_eq!(LOOKS.load(Ordering::SeqCst), 2);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            TEXT,
            "the target is as it was"
        );
        let kept = sets(&p);
        assert_eq!(kept.len(), 1, "the backup was made first");
        assert_eq!(
            std::fs::read(backups_in(&p.own).join(&kept[0]).join(NAME)).unwrap(),
            TEXT
        );
    }

    #[test]
    fn a_file_changed_since_it_was_read_is_left_alone() {
        let p = place();
        let path = put(&p, TEXT);
        let stale = change(&p, NAME, Before::Bytes(sha256(b"older")), After::Absent);
        assert!(stale.run().unwrap_err().contains("changed outside RimHub"));
        let there = change(&p, NAME, Before::Absent, After::Bytes(b"x".to_vec()));
        assert!(there.run().unwrap_err().contains("changed outside RimHub"));
        let gone = change(
            &p,
            "Mod_Nope_Settings.xml",
            Before::Bytes(sha256(TEXT)),
            After::Absent,
        );
        assert!(gone.run().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), TEXT);
        assert!(sets(&p).is_empty());
    }

    #[test]
    fn a_file_over_the_limit_is_refused() {
        let p = place();
        let big = vec![b'x'; usize::try_from(MOST_BYTES).unwrap() + 1];
        let path = put(&p, &big);
        let c = change(
            &p,
            NAME,
            Before::Bytes(sha256(&big)),
            After::Bytes(b"x".to_vec()),
        );
        assert!(c.run().unwrap_err().contains("too large"));
        assert_eq!(std::fs::read(&path).unwrap(), big);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_link_out_of_config_is_not_followed() {
        let p = place();
        let outside = p.config.parent().unwrap().join("elsewhere.xml");
        std::fs::write(&outside, TEXT).unwrap();
        let link = p.config.join(NAME);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, &link);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&outside, &link);
        if made.is_err() {
            // Windows without the privilege to make links: nothing to check here.
            return;
        }
        let why = replace(&p, b"new").run().unwrap_err();
        assert!(why.contains("outside the game's Config"), "{why}");
        assert_eq!(std::fs::read(&outside).unwrap(), TEXT);
        assert!(sets(&p).is_empty());
    }

    #[test]
    fn the_backup_is_made_before_the_replace_and_bytes_are_kept_exactly() {
        let p = place();
        let path = put(&p, TEXT);
        let new: &[u8] = b"\xEF\xBB\xBF<SettingsBlock>\r\n\t<a>2</a>\r\n</SettingsBlock>\r\n";
        let done = replace(&p, new).run().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), new);
        assert_eq!(done.undo.sha_after, Some(sha256(new)));
        let folder = backups_in(&p.own).join(&done.undo.backup_id);
        assert_eq!(std::fs::read(folder.join(NAME)).unwrap(), TEXT);
        let index = read_index(&backups_in(&p.own));
        assert_eq!(index.len(), 1);
        assert_eq!(index[0].sha_before, Some(sha256(TEXT)));
        assert_eq!(index[0].sha_after, Some(sha256(new)));
        assert_eq!(index[0].bytes, TEXT.len() as u64);
        // Only the file is in Config: no partial.
        assert_eq!(std::fs::read_dir(&p.config).unwrap().count(), 1);
    }

    #[test]
    fn a_backup_that_cannot_be_made_stops_everything() {
        let p = place();
        let path = put(&p, TEXT);
        // A file where the backups folder should be.
        std::fs::create_dir_all(&p.own).unwrap();
        std::fs::write(p.own.join("mod-settings"), "in the way").unwrap();
        let why = replace(&p, b"new").run().unwrap_err();
        assert!(why.contains("nothing was changed"), "{why}");
        assert_eq!(std::fs::read(&path).unwrap(), TEXT);
    }

    #[test]
    fn a_file_is_removed_and_made_again_and_the_backup_says_when_there_was_none() {
        let p = place();
        let path = put(&p, TEXT);
        let mut aside = change(&p, NAME, Before::Bytes(sha256(TEXT)), After::Absent);
        aside.aside = true;
        let gone = aside.run().unwrap();
        assert!(!path.exists());
        assert_eq!(gone.undo.sha_after, None);
        let copy = aside_in(&p.own).join(&gone.undo.backup_id).join(NAME);
        assert_eq!(std::fs::read(copy).unwrap(), TEXT);

        let made = change(&p, NAME, Before::Absent, After::Bytes(TEXT.to_vec()))
            .run()
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), TEXT);
        let folder = backups_in(&p.own).join(&made.undo.backup_id);
        assert!(folder.join(ABSENT).is_file() && !folder.join(NAME).exists());
        assert_eq!(read_backup(&backups_in(&p.own), &made.undo), Ok(None));
        assert_eq!(
            read_backup(&backups_in(&p.own), &gone.undo),
            Ok(Some(TEXT.to_vec()))
        );
    }

    fn line(id: &str, at: u64, bytes: u64) -> Kept {
        Kept {
            id: id.into(),
            at,
            name: NAME.into(),
            sha_before: None,
            sha_after: None,
            bytes,
        }
    }

    fn seeded(p: &Place, lines: &[Kept]) -> PathBuf {
        let root = backups_in(&p.own);
        for l in lines {
            let folder = root.join(&l.id);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(NAME), vec![b'x'; l.bytes as usize]).unwrap();
        }
        atomic_file::write_json(&root.join("index.json"), &lines).unwrap();
        root
    }

    #[test]
    fn backups_are_pruned_by_age_and_by_total_size_oldest_first() {
        let day = 24 * 3600;
        let p = place();
        let root = seeded(
            &p,
            &[
                line("1-0", 0, 10),
                line("2-0", 40 * day, 10),
                line("3-0", 100 * day, 10),
            ],
        );
        // Day 100: the first is 100 days old, the second 60.
        assert_eq!(prune(&root, 100 * day, 90 * day, 1000), 1);
        assert!(!root.join("1-0").exists() && root.join("2-0").exists());
        let index = read_index(&root);
        assert_eq!(
            index.iter().map(|k| k.id.as_str()).collect::<Vec<_>>(),
            ["2-0", "3-0"]
        );

        // By bytes: 30 in three sets, room for 20.
        let p = place();
        let root = seeded(
            &p,
            &[line("1-0", 1, 10), line("2-0", 2, 10), line("3-0", 3, 10)],
        );
        assert_eq!(prune(&root, 3, 90 * day, 20), 1);
        assert!(!root.join("1-0").exists() && root.join("3-0").exists());
        // The newest set stays even when it alone is over.
        assert_eq!(prune(&root, 3, 90 * day, 5), 1);
        assert!(!root.join("2-0").exists() && root.join("3-0").exists());
        assert_eq!(prune(&root, 3, 90 * day, 5), 0);
    }

    #[test]
    fn a_pruned_backup_says_so_when_a_take_back_needs_it() {
        let p = place();
        put(&p, TEXT);
        let done = replace(&p, b"new").run().unwrap();
        let root = backups_in(&p.own);
        assert_eq!(prune(&root, u64::MAX / 2, 0, 0), 0, "the newest set stays");
        std::fs::remove_dir_all(root.join(&done.undo.backup_id)).unwrap();
        let why = read_backup(&root, &done.undo).unwrap_err();
        assert!(why.contains("no longer kept"), "{why}");
    }

    // The take-back, through the app's journal.

    fn app(p: &Place) -> App {
        let mut app = App::demo();
        app.mod_settings =
            super::super::ModSettings::at(super::super::Source::Folder(p.config.clone()));
        app.mod_settings.own = Some(p.own.clone());
        app.options.running = |_, _| false;
        app
    }

    fn journal_entry(app: &App) -> Entry {
        app.history.kept.journal.last().cloned().unwrap()
    }

    #[test]
    fn a_take_back_puts_the_bytes_back_and_is_itself_kept_and_logged() {
        let p = place();
        let path = put(&p, TEXT);
        let mut a = app(&p);
        let new: &[u8] = b"<SettingsBlock/>\n";
        let done = replace(&p, new).run().unwrap();
        land(
            &mut a,
            Landed {
                job: Job::SetAside,
                result: Ok(vec![done]),
            },
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), new);
        let entry = journal_entry(&a);
        assert!(a.history.takes_back(&entry));

        take_back(&mut a, &entry).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), TEXT, "byte for byte");
        assert!(a.history.entry(entry.id).unwrap().taken_back);
        // Two backups now (the change's and the take-back's) and a second journal entry.
        assert_eq!(sets(&p).len(), 2);
        assert_eq!(a.history.kept.journal.len(), 2);
        // The take-back can itself be taken back.
        let again = journal_entry(&a);
        take_back(&mut a, &again).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), new);
    }

    #[test]
    fn a_take_back_after_an_outside_change_is_refused_and_changes_nothing() {
        let p = place();
        let path = put(&p, TEXT);
        let mut a = app(&p);
        let done = replace(&p, b"new").run().unwrap();
        land(
            &mut a,
            Landed {
                job: Job::SetAside,
                result: Ok(vec![done]),
            },
        )
        .unwrap();
        std::fs::write(&path, b"the game wrote this").unwrap();
        let entry = journal_entry(&a);
        let why = take_back(&mut a, &entry).unwrap_err();
        assert!(why.contains("changed outside RimHub"), "{why}");
        assert_eq!(std::fs::read(&path).unwrap(), b"the game wrote this");
        assert!(!a.history.entry(entry.id).unwrap().taken_back);

        // A running game refuses it too.
        std::fs::write(&path, b"new").unwrap();
        a.live.running = true;
        assert!(
            take_back(&mut a, &entry)
                .unwrap_err()
                .contains("Close RimWorld")
        );
        a.live.running = false;
    }

    #[test]
    fn a_window_writes_on_a_thread_and_poll_lands_it() {
        let p = place();
        put(&p, TEXT);
        let mut a = app(&p);
        let (woke, waited) = channel();
        a.waker = Some(std::sync::Arc::new(move || {
            let _ = woke.send(());
        }));
        let hash = Some(sha256(TEXT));
        set_aside(&mut a, NAME, hash.clone()).unwrap();
        assert!(p.config.join(NAME).exists() || a.mod_settings.writing.is_some());
        assert!(set_aside(&mut a, NAME, hash).is_err(), "one at a time");
        waited.recv().unwrap();
        assert!(poll(&mut a));
        assert!(!p.config.join(NAME).exists());
        assert!(a.notice.contains("Set aside"));
        assert_eq!(a.history.kept.journal.len(), 1);
    }
}
