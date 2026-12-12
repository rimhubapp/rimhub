//! The Stats screen's state: playtime and colony facts read from the game's saves, grouped into
//! worlds, plus which mods the saves have used.
//!
//! **Smart counting.** A colony leaves many files (autosaves, quicksaves, manual saves), so the
//! unit here is a *world*: the saves that share a `Facts::world_key` (see `read`). A world's
//! facts and hours come from its **newest** save (by file time, then game ticks), never summed.
//! The mods a world used are the newest save's. "Mods no save has used" looks at every
//! non-excluded save, so a mod dropped since is still counted as used once.
//!
//! **Exclusions.** A save or a whole world can be left out; it then counts nowhere (not in hours,
//! most-used mods or unused mods) until put back. Both are kept in `stats.json`.
//!
//! **Where it lives.** `<data>/RimHub/stats.json` (`brand::FOLDER`): the exclusions and a cache
//! of what each save said, keyed by path + size + modified time so a save is only read again
//! when it changed. The cache is bounded by count and bytes, and holds only saves still in the
//! folder. RimHub never writes a save.
//!
//! Reading runs on a thread (saves are big) and lands in `App::poll`; headless runs read in
//! place. Made-up mods get made-up saves, so the screen can be seen without a game.

pub mod read;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};

use rimstack_core::rimworld::id;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Screen;
use crate::model::Side;
use crate::{tr, tr_n};
use read::{Facts, Limits};

/// The cache keeps this many saves and at most this many bytes of JSON.
pub const CACHE_SAVES: usize = 400;
pub const CACHE_BYTES: usize = 6 * 1024 * 1024;
/// Mods listed before "Show all".
pub const LISTED: usize = 12;
/// "Most used" shows this many.
pub const TOP: usize = 8;

/// One save as read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The file's name, `.rws` included: what an exclusion names.
    pub file: String,
    pub path: String,
    pub bytes: u64,
    /// Seconds since 1970.
    pub modified: u64,
    pub facts: Result<Facts, String>,
}

impl Entry {
    pub fn name(&self) -> &str {
        self.file.strip_suffix(".rws").unwrap_or(&self.file)
    }
}

/// What one read found, newest first.
#[derive(Debug, Default)]
pub struct Read {
    pub entries: Vec<Entry>,
    /// The saves folder; `None` for made-up saves.
    pub dir: Option<PathBuf>,
    /// Saves answered from the cache rather than read.
    pub cached: usize,
}

/// `stats.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    version: u32,
    excluded_saves: BTreeSet<String>,
    excluded_worlds: BTreeSet<String>,
    entries: Vec<Entry>,
}

impl Stored {
    fn load(path: &Path) -> Stored {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Stored>(&b).ok())
            .unwrap_or_default()
    }

    /// The JSON to write, with the cache cut to its bounds: readable saves only, newest kept.
    fn json(
        excluded_saves: &BTreeSet<String>,
        excluded_worlds: &BTreeSet<String>,
        entries: &[Entry],
    ) -> Vec<u8> {
        let mut keep: Vec<Entry> = entries
            .iter()
            .filter(|e| e.facts.is_ok())
            .take(CACHE_SAVES)
            .cloned()
            .collect();
        loop {
            let stored = Stored {
                version: 1,
                excluded_saves: excluded_saves.clone(),
                excluded_worlds: excluded_worlds.clone(),
                entries: std::mem::take(&mut keep),
            };
            let json = serde_json::to_vec(&stored).unwrap_or_default();
            keep = stored.entries;
            if json.len() <= CACHE_BYTES || keep.is_empty() {
                return json;
            }
            keep.truncate(keep.len() * 9 / 10);
        }
    }
}

/// Writes `json` beside its final place and renames it, so a crash leaves the old file. The
/// temporary name is unique per write, so no two writes ever share one.
fn write_file(path: &Path, json: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static WRITES: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let n = WRITES.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{n}.tmp", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

type WriteJob = Box<dyn FnOnce() -> Vec<u8> + Send>;

/// Writes waiting for their turn, newest per file, and the files a writer thread is working on.
/// One thread per file at a time, writing only the newest pending job: an earlier change can
/// never land after a later one, and a burst of changes costs one write.
#[derive(Default)]
struct Pending {
    jobs: std::collections::HashMap<PathBuf, WriteJob>,
    running: std::collections::HashSet<PathBuf>,
}

static WRITER: std::sync::Mutex<Option<Pending>> = std::sync::Mutex::new(None);

/// Queues `job` (which makes the file's bytes) to be written to `path` on a writer thread.
fn write_in_background(path: PathBuf, job: WriteJob) {
    let mut guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let pending = guard.get_or_insert_with(Pending::default);
    pending.jobs.insert(path.clone(), job);
    if !pending.running.insert(path.clone()) {
        return;
    }
    std::thread::spawn(move || {
        loop {
            let job = {
                let mut guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
                let pending = guard.get_or_insert_with(Pending::default);
                match pending.jobs.remove(&path) {
                    Some(job) => job,
                    None => {
                        pending.running.remove(&path);
                        return;
                    }
                }
            };
            if let Err(why) = write_file(&path, &job()) {
                eprintln!("rimhub: the stats record wasn't kept: {why}");
            }
        }
    });
}

/// A save is a candidate: its place and what the folder says of it.
struct Candidate {
    path: PathBuf,
    file: String,
    bytes: u64,
    modified: u64,
}

fn candidates(dir: &Path) -> Vec<Candidate> {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Candidate> = listing
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rws")))
        .filter_map(|path| {
            let meta = std::fs::metadata(&path).ok()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            Some(Candidate {
                file: path.file_name()?.to_string_lossy().into_owned(),
                bytes: meta.len(),
                modified,
                path,
            })
        })
        .collect();
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.file.cmp(&b.file)));
    out
}

/// Progress a worker shares with the screen.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub stop: AtomicBool,
}

/// Reads the saves in `dir`, answering from `cache` (path + size + time) where it can. Blocks
/// on the disk: not for the window's thread.
pub fn scan(dir: &Path, cache: &[Entry], limits: Limits, progress: &Progress) -> Read {
    let found = candidates(dir);
    progress.total.store(found.len(), Ordering::Relaxed);
    let cached: HashMap<(&str, u64, u64), &Entry> = cache
        .iter()
        .map(|e| ((e.path.as_str(), e.bytes, e.modified), e))
        .collect();
    let mut read = Read {
        dir: Some(dir.to_path_buf()),
        ..Read::default()
    };
    for c in found {
        if progress.stop.load(Ordering::Relaxed) {
            break;
        }
        let path = c.path.to_string_lossy().into_owned();
        let hit = cached.get(&(path.as_str(), c.bytes, c.modified));
        let facts = match hit {
            Some(e) => {
                read.cached += 1;
                e.facts.clone()
            }
            None => read::read_save(&c.path, limits),
        };
        read.entries.push(Entry {
            file: c.file,
            path,
            bytes: c.bytes,
            modified: c.modified,
            facts,
        });
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    read
}

/// A world: the saves of one colony.
#[derive(Clone, Debug, PartialEq)]
pub struct World {
    pub key: String,
    /// Indices into `Read::entries`, newest first.
    pub saves: Vec<usize>,
    /// The newest save not excluded: the world's truth. `None` when every save is excluded.
    pub newest: Option<usize>,
    /// The newest of all, for naming a world that counts nowhere.
    pub shown: usize,
    pub world_excluded: bool,
}

impl World {
    /// The world counts in the totals.
    pub fn counted(&self) -> bool {
        !self.world_excluded && self.newest.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopMod {
    pub id: String,
    pub name: String,
    pub worlds: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unused {
    pub uid: u32,
    pub name: String,
    pub active: bool,
}

/// An installed mod, as the totals see it.
#[derive(Clone, Debug)]
pub struct Installed {
    pub uid: u32,
    pub id: String,
    pub name: String,
    pub active: bool,
}

/// Everything the screen shows, worked out from the saves and the exclusions.
#[derive(Debug, Default, PartialEq)]
pub struct Totals {
    /// Newest played first.
    pub worlds: Vec<World>,
    /// Hours across the worlds that count.
    pub hours: f64,
    pub counted: usize,
    pub excluded_worlds: usize,
    pub excluded_saves: usize,
    pub unreadable: Vec<usize>,
    pub top: Vec<TopMod>,
    pub unused: Vec<Unused>,
}

fn used_ids(f: &Facts) -> impl Iterator<Item = String> + '_ {
    f.mod_ids.iter().flat_map(|saved| {
        let folded = id::fold(saved);
        let (base, _) = id::split_steam(saved);
        [folded, base]
    })
}

/// Groups the saves into worlds and adds them up.
pub fn work_out(
    entries: &[Entry],
    excluded_saves: &BTreeSet<String>,
    excluded_worlds: &BTreeSet<String>,
    installed: &[Installed],
) -> Totals {
    let mut totals = Totals::default();
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (at, e) in entries.iter().enumerate() {
        match &e.facts {
            Err(_) => totals.unreadable.push(at),
            Ok(f) => {
                // A save with no identity stands alone, under its own file.
                let key = f.world_key().unwrap_or_else(|| format!("file:{}", e.file));
                if !groups.contains_key(&key) {
                    order.push(key.clone());
                }
                groups.entry(key).or_default().push(at);
            }
        }
    }
    // Newest first: file time, then game ticks, then the name, so ties are the same every time.
    let rank = |at: &usize| {
        let e = &entries[*at];
        let ticks = e.facts.as_ref().ok().and_then(|f| f.ticks_game);
        (
            std::cmp::Reverse(e.modified),
            std::cmp::Reverse(ticks),
            e.file.clone(),
        )
    };
    for key in order {
        let mut saves = groups.remove(&key).unwrap_or_default();
        saves.sort_by_key(rank);
        let newest = saves
            .iter()
            .copied()
            .find(|&at| !excluded_saves.contains(&entries[at].file));
        totals.worlds.push(World {
            world_excluded: excluded_worlds.contains(&key),
            shown: saves[0],
            key,
            saves,
            newest,
        });
    }
    totals
        .worlds
        .sort_by_key(|w| (std::cmp::Reverse(entries[w.shown].modified), w.key.clone()));

    let mut uses: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for w in &totals.worlds {
        totals.excluded_saves += w
            .saves
            .iter()
            .filter(|&&at| excluded_saves.contains(&entries[at].file))
            .count();
        if w.world_excluded {
            totals.excluded_worlds += 1;
        }
        let Some(at) = w.newest.filter(|_| !w.world_excluded) else {
            continue;
        };
        let Ok(f) = &entries[at].facts else { continue };
        totals.counted += 1;
        totals.hours += f.play_seconds.unwrap_or(0.0) / 3600.0;
        let mut seen = HashSet::new();
        for (n, saved) in f.mod_ids.iter().enumerate() {
            let key = id::split_steam(saved).0;
            if !seen.insert(key.clone()) || is_official(&key) {
                continue;
            }
            let name = f.mod_names.get(n).filter(|n| !n.is_empty());
            let slot = uses
                .entry(key)
                .or_insert_with(|| (name.cloned().unwrap_or_else(|| saved.clone()), 0));
            slot.1 += 1;
        }
    }
    let by_name: HashMap<&str, &str> = installed
        .iter()
        .map(|m| (m.id.as_str(), m.name.as_str()))
        .collect();
    let mut top: Vec<TopMod> = uses
        .into_iter()
        .map(|(id, (saved_name, worlds))| TopMod {
            name: by_name
                .get(id.as_str())
                .map_or(saved_name, |n| (*n).to_owned()),
            id,
            worlds,
        })
        .collect();
    top.sort_by(|a, b| {
        b.worlds
            .cmp(&a.worlds)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    top.truncate(TOP);
    totals.top = top;

    // Every save not excluded counts for "used": the mod may have been dropped since.
    let mut used: HashSet<String> = HashSet::new();
    for (at, e) in entries.iter().enumerate() {
        let in_excluded_world = totals
            .worlds
            .iter()
            .any(|w| w.world_excluded && w.saves.contains(&at));
        if excluded_saves.contains(&e.file) || in_excluded_world {
            continue;
        }
        if let Ok(f) = &e.facts {
            used.extend(used_ids(f));
        }
    }
    totals.unused = installed
        .iter()
        .filter(|m| !is_official(&m.id) && !used.contains(&m.id))
        .map(|m| Unused {
            uid: m.uid,
            name: m.name.clone(),
            active: m.active,
        })
        .collect();
    totals
        .unused
        .sort_by_key(|u| (std::cmp::Reverse(u.active), u.name.to_lowercase()));
    totals
}

/// The game and its expansions: always in a save, never worth cleaning up.
fn is_official(id: &str) -> bool {
    id.starts_with("ludeon.")
}

/// Totals worked out for `(Stats::revision, Mods::revision)`.
type Worked = ((u64, u64), Rc<Totals>);

/// A running read.
struct Job {
    rx: Receiver<Read>,
    progress: Arc<Progress>,
}

/// The screen's state.
#[derive(Default)]
pub struct Stats {
    pub read: Option<Read>,
    /// `stats.json`; `None` keeps everything in memory (headless, made-up mods).
    pub path: Option<PathBuf>,
    pub excluded_saves: BTreeSet<String>,
    pub excluded_worlds: BTreeSet<String>,
    /// What was cached for the saves, so a read can skip the unchanged.
    cache: Vec<Entry>,
    pub show_excluded: bool,
    /// The full lists of mods rather than the first few.
    pub all_mods: bool,
    /// Every save of the selected world is listed, not the newest few and the earliest. Reset
    /// when another world is selected.
    pub saves_expanded: bool,
    /// The selected world's key.
    pub selected: Option<String>,
    /// Bumped when what's read or excluded changes.
    pub revision: u64,
    job: Option<Job>,
    worked: RefCell<Option<Worked>>,
}

impl Stats {
    /// A record at `path`, read now (small; the cache is the bulk of it).
    pub fn at(path: PathBuf) -> Stats {
        let stored = Stored::load(&path);
        Stats {
            excluded_saves: stored.excluded_saves,
            excluded_worlds: stored.excluded_worlds,
            cache: stored.entries,
            path: Some(path),
            ..Stats::default()
        }
    }

    pub fn is_reading(&self) -> bool {
        self.job.is_some()
    }

    /// (saves read so far, saves to read) while reading.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let p = &self.job.as_ref()?.progress;
        Some((
            p.done.load(Ordering::Relaxed),
            p.total.load(Ordering::Relaxed),
        ))
    }

    /// Lands a read: keeps it, keeps the selection if the world is still there, and writes the
    /// record.
    fn landed(&mut self, read: Read, mods: &crate::model::Mods) -> String {
        let n = read.entries.len();
        self.cache = read.entries.clone();
        self.read = Some(read);
        self.revision += 1;
        let totals = self.totals(mods);
        let still = self
            .selected
            .as_ref()
            .is_some_and(|k| totals.worlds.iter().any(|w| &w.key == k));
        if !still {
            self.selected = totals
                .worlds
                .iter()
                .find(|w| w.counted())
                .or(totals.worlds.first())
                .map(|w| w.key.clone());
            self.saves_expanded = false;
        }
        self.persist(true);
        tr_n!(n, "{} save read", "{} saves read")
    }

    /// Writes `stats.json` (on a thread with a window). The cache is rewritten only after a read.
    fn persist(&self, with_cache: bool) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let entries: Vec<Entry> = match (with_cache, &self.read) {
            (true, Some(read)) => read.entries.clone(),
            _ => self.cache.clone(),
        };
        let (saves, worlds) = (self.excluded_saves.clone(), self.excluded_worlds.clone());
        // Exclusions are tiny and the player waits on nothing, but the cache may be megabytes.
        write_in_background(
            path,
            Box::new(move || Stored::json(&saves, &worlds, &entries)),
        );
    }

    /// The worlds and sums for what's read, worked out again only when the saves, exclusions or
    /// installed mods change.
    pub fn totals(&self, mods: &crate::model::Mods) -> Rc<Totals> {
        let key = (self.revision, mods.revision());
        if let Some((k, t)) = &*self.worked.borrow()
            && *k == key
        {
            return t.clone();
        }
        let installed = installed_of(mods);
        let entries = self.read.as_ref().map_or(&[][..], |r| &r.entries);
        let totals = Rc::new(work_out(
            entries,
            &self.excluded_saves,
            &self.excluded_worlds,
            &installed,
        ));
        *self.worked.borrow_mut() = Some((key, totals.clone()));
        totals
    }

    pub fn entries(&self) -> &[Entry] {
        self.read.as_ref().map_or(&[], |r| &r.entries)
    }

    /// Lands a finished job; the sentence for the status bar when one landed.
    pub fn poll(&mut self, mods: &crate::model::Mods) -> Option<String> {
        let read = self.job.as_ref()?.rx.try_recv().ok()?;
        self.job = None;
        Some(self.landed(read, mods))
    }

    /// The world a name or key points at: its colony's name (case-blind) or its key.
    fn find(&self, mods: &crate::model::Mods, name: &str) -> Result<World, String> {
        let totals = self.totals(mods);
        let wanted = name.trim().to_lowercase();
        let entries = self.entries();
        totals
            .worlds
            .iter()
            .find(|w| w.key.to_lowercase() == wanted)
            .or_else(|| {
                totals
                    .worlds
                    .iter()
                    .find(|w| colony_of(&entries[w.shown]).to_lowercase() == wanted)
            })
            .cloned()
            .ok_or_else(|| tr!("No world is named {}", format!("{name:?}")))
    }
}

/// A world's name as the screen shows it: the colony's, else the world's, else the file's.
pub fn colony_of(e: &Entry) -> String {
    let Ok(f) = &e.facts else {
        return e.name().to_owned();
    };
    f.colony
        .clone()
        .or_else(|| f.world_name.clone())
        .unwrap_or_else(|| e.name().to_owned())
}

fn installed_of(mods: &crate::model::Mods) -> Vec<Installed> {
    let mut out = Vec::new();
    for side in [Side::Active, Side::Inactive] {
        for &uid in mods.list(side) {
            if let Some(m) = mods.get(uid) {
                out.push(Installed {
                    uid,
                    id: crate::lists::id_of(m),
                    name: m.name.clone(),
                    active: side == Side::Active,
                });
            }
        }
    }
    out
}

/// "Camel Case" for a def's name as the game writes it (`VeryHard`, `Cassandra`).
pub fn spaced(def: &str) -> String {
    let mut out = String::new();
    let mut last_lower = false;
    for c in def.chars() {
        if c == '_' {
            out.push(' ');
            last_lower = false;
            continue;
        }
        if c.is_uppercase() && last_lower {
            out.push(' ');
        }
        last_lower = c.is_lowercase();
        out.push(c);
    }
    out
}

/// `Aprimay 11, 5500`: the quadrums' names are the game's own.
pub fn date_said(f: &Facts) -> Option<String> {
    const QUADRUMS: [&str; 4] = ["Aprimay", "Jugust", "Septober", "Decembary"];
    let (year, quadrum, day) = f.date()?;
    Some(tr!("{} {}, {}", QUADRUMS[quadrum.min(3)], day, year))
}

/// A world with more saves than this lists the newest few, a gap, and the earliest.
pub const SAVES_SHOWN: usize = 5;
/// Saves listed at the top of a collapsed list.
const SAVES_NEWEST: usize = 3;

/// Which saves of a world the detail card lists.
#[derive(Debug, PartialEq)]
pub struct SavesView {
    /// Newest first; the whole list when nothing is folded away.
    pub head: Vec<usize>,
    /// Saves left out of the list, between `head` and `tail`.
    pub hidden: usize,
    /// The earliest save, when the list is folded.
    pub tail: Option<usize>,
}

/// Saves of `saves` (indices into `entries`) newest first by file time then game ticks, whatever
/// order they came in.
fn newest_first(entries: &[Entry], saves: &[usize]) -> Vec<usize> {
    let mut sorted = saves.to_vec();
    sorted.sort_by_key(|&at| {
        let e = &entries[at];
        let ticks = e.facts.as_ref().ok().and_then(|f| f.ticks_game);
        (std::cmp::Reverse(e.modified), std::cmp::Reverse(ticks))
    });
    sorted
}

/// Folds a long list of saves to the newest three, a gap and the earliest.
pub fn saves_view(entries: &[Entry], saves: &[usize], expanded: bool) -> SavesView {
    let sorted = newest_first(entries, saves);
    if expanded || sorted.len() <= SAVES_SHOWN {
        return SavesView {
            head: sorted,
            hidden: 0,
            tail: None,
        };
    }
    let tail = sorted.last().copied();
    SavesView {
        hidden: sorted.len() - SAVES_NEWEST - 1,
        head: sorted[..SAVES_NEWEST].to_vec(),
        tail,
    }
}

/// The mods a world gained and lost between its earliest and newest save (names).
#[derive(Debug, Default, PartialEq)]
pub struct ModChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// Compares the mods of the earliest and newest readable save that count. `None` with fewer than
/// two such saves. The official expansions don't count as changes.
pub fn mod_changes(
    entries: &[Entry],
    saves: &[usize],
    excluded: &BTreeSet<String>,
) -> Option<ModChanges> {
    let facts: Vec<&Facts> = newest_first(entries, saves)
        .into_iter()
        .filter(|&at| !excluded.contains(&entries[at].file))
        .filter_map(|at| entries[at].facts.as_ref().ok())
        .collect();
    let (newest, earliest) = (facts.first()?, facts.last()?);
    if facts.len() < 2 {
        return None;
    }
    let keyed = |f: &Facts| -> Vec<(String, String)> {
        let mut seen = HashSet::new();
        f.mod_ids
            .iter()
            .enumerate()
            .filter_map(|(n, saved)| {
                let key = id::split_steam(saved).0;
                if is_official(&key) || !seen.insert(key.clone()) {
                    return None;
                }
                let name = f.mod_names.get(n).filter(|n| !n.is_empty());
                Some((key, name.cloned().unwrap_or_else(|| saved.clone())))
            })
            .collect()
    };
    let (then, now) = (keyed(earliest), keyed(newest));
    let has = |list: &[(String, String)], key: &str| list.iter().any(|(k, _)| k == key);
    let only = |list: &[(String, String)], other: &[(String, String)]| -> Vec<String> {
        list.iter()
            .filter(|(k, _)| !has(other, k))
            .map(|(_, n)| n.clone())
            .collect()
    };
    Some(ModChanges {
        added: only(&now, &then),
        removed: only(&then, &now),
    })
}

/// Whole in-game days the colony has lasted, from the game ticks (60,000 a day).
pub fn days_survived(f: &Facts) -> Option<u64> {
    f.ticks_game.map(|t| t / 60_000)
}

/// Hours as the screen says them: `1,234 h` over ten, one decimal under.
pub fn hours_said(hours: f64) -> String {
    if hours >= 10.0 {
        let whole = hours.round() as u64;
        let digits = whole.to_string();
        let mut grouped = String::new();
        for (n, c) in digits.chars().enumerate() {
            if n > 0 && (digits.len() - n).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(c);
        }
        tr!("{} h", grouped)
    } else {
        tr!("{} h", format!("{hours:.1}"))
    }
}

/// Starts reading if nothing is read or reading: when the screen shows.
pub fn wanted(app: &mut App) {
    if app.stats.read.is_none() && !app.stats.is_reading() {
        let _ = start(app);
    }
}

/// Lands a finished read from `App::poll`.
pub fn poll(app: &mut App) -> bool {
    match app.stats.poll(&app.mods) {
        Some(said) => {
            app.notice = said;
            true
        }
        None => false,
    }
}

/// A real window on the installed game keeps a record under the data folder; headless runs and
/// tests keep none.
pub fn attach(app: &mut App, headless: bool) {
    if app.game.is_none() || headless {
        return;
    }
    let (own, _) = crate::lists::default_dirs();
    if let Some(file) = own.and_then(|d| Some(d.parent()?.join("stats.json"))) {
        app.stats = Stats::at(file);
    }
}

fn start(app: &mut App) -> Result<String, String> {
    if app.stats.is_reading() {
        return Err(tr("Already reading the saves").into());
    }
    let Some(game) = &app.game else {
        let made_up = made_up(app);
        return Ok(app.stats.landed(made_up, &app.mods));
    };
    let dir = game.settings_dir().join("Saves");
    let cache = app.stats.cache.clone();
    match &app.waker {
        Some(waker) => {
            let (tx, rx) = channel();
            let progress = Arc::new(Progress::default());
            let (shared, waker) = (progress.clone(), waker.clone());
            std::thread::spawn(move || {
                let _ = tx.send(scan(&dir, &cache, Limits::default(), &shared));
                waker();
            });
            app.stats.job = Some(Job { rx, progress });
            Ok(tr("Reading the saves…").into())
        }
        None => {
            let read = scan(&dir, &cache, Limits::default(), &Progress::default());
            Ok(app.stats.landed(read, &app.mods))
        }
    }
}

/// Handles the Stats actions for `App::run`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    if !matches!(action, Action::StatsRead) {
        wanted(app);
    }
    Ok(match action {
        Action::StatsRead => {
            app.show(Screen::Stats);
            return start(app);
        }
        Action::StatsStop => {
            let job = app
                .stats
                .job
                .as_ref()
                .ok_or_else(|| tr("Nothing is being read"))?;
            job.progress.stop.store(true, Ordering::Relaxed);
            tr("Stopping after this save").into()
        }
        Action::StatsSelect { world } => {
            let found = app.stats.find(&app.mods, world)?;
            app.show(Screen::Stats);
            if app.stats.selected.as_ref() != Some(&found.key) {
                app.stats.saves_expanded = false;
            }
            app.stats.selected = Some(found.key.clone());
            // A world left out is shown again so the selection can be seen.
            if !found.counted() {
                app.stats.show_excluded = true;
            }
            let name = colony_of(&app.stats.entries()[found.shown]);
            tr!("Selected {}", name)
        }
        Action::StatsExcludeWorld { world, excluded } => {
            let found = app.stats.find(&app.mods, world)?;
            let name = colony_of(&app.stats.entries()[found.shown]);
            let changed = match excluded {
                true => app.stats.excluded_worlds.insert(found.key),
                false => app.stats.excluded_worlds.remove(&found.key),
            };
            if changed {
                app.stats.revision += 1;
                app.stats.persist(false);
            }
            match excluded {
                true => tr!("{} is left out of Stats", name),
                false => tr!("{} counts in Stats again", name),
            }
        }
        Action::StatsExcludeSave { file, excluded } => {
            let wanted = file.trim().to_lowercase();
            let found = app
                .stats
                .entries()
                .iter()
                .find(|e| e.file.to_lowercase() == wanted || e.name().to_lowercase() == wanted)
                .map(|e| e.file.clone())
                .ok_or_else(|| tr!("No save is named {}", format!("{file:?}")))?;
            let changed = match excluded {
                true => app.stats.excluded_saves.insert(found.clone()),
                false => app.stats.excluded_saves.remove(&found),
            };
            if changed {
                app.stats.revision += 1;
                app.stats.persist(false);
            }
            let name = found.strip_suffix(".rws").unwrap_or(&found).to_owned();
            match excluded {
                true => tr!("{} is left out of Stats", name),
                false => tr!("{} counts in Stats again", name),
            }
        }
        Action::StatsShowExcluded { show } => {
            app.stats.show_excluded = *show;
            match show {
                true => tr("Showing what's left out").into(),
                false => tr("Hiding what's left out").into(),
            }
        }
        Action::StatsShowAllSaves { show } => {
            app.stats.saves_expanded = *show;
            match show {
                true => tr("Showing every save").into(),
                false => tr("Showing the first saves").into(),
            }
        }
        Action::StatsAllMods { all } => {
            app.stats.all_mods = *all;
            match all {
                true => tr("Showing every mod").into(),
                false => tr("Showing the first mods").into(),
            }
        }
        Action::StatsShowMod { name } => {
            let totals = app.stats.totals(&app.mods);
            let wanted = name.trim().to_lowercase();
            let uid = totals
                .unused
                .iter()
                .find(|u| u.name.to_lowercase() == wanted || format!("#{}", u.uid) == wanted)
                .map(|u| u.uid)
                .or_else(|| {
                    // A most-used mod: by its package ID.
                    let top = totals
                        .top
                        .iter()
                        .find(|t| t.name.to_lowercase() == wanted)?;
                    installed_of(&app.mods)
                        .into_iter()
                        .find(|m| m.id == top.id)
                        .map(|m| m.uid)
                })
                .ok_or_else(|| tr!("{} isn't one of the mods Stats lists", name))?;
            app.show(Screen::Mods);
            return crate::palette::go_to(app, uid);
        }
        _ => return Err("not a Stats action".to_owned()),
    })
}

/// `--describe`'s view of the screen.
pub fn describe(app: &App) -> serde_json::Value {
    use serde_json::json;
    let s = &app.stats;
    let Some(read) = &s.read else {
        return json!({"read": false, "reading": s.is_reading()});
    };
    let t = s.totals(&app.mods);
    let worlds: Vec<_> = t
        .worlds
        .iter()
        .map(|w| {
            let e = &read.entries[w.newest.unwrap_or(w.shown)];
            let f = e.facts.as_ref().ok();
            json!({
                "colony": colony_of(e),
                "saves": w.saves.len(),
                "newest": e.file,
                "counted": w.counted(),
                "excluded_world": w.world_excluded,
                "hours": f.and_then(|f| f.play_seconds).map(|s| (s / 360.0).round() / 10.0),
                "storyteller": f.and_then(|f| f.storyteller.clone()),
                "difficulty": f.and_then(|f| f.difficulty.clone()),
                "colonists": f.and_then(|f| f.colonists),
                "mods": f.map_or(0, |f| f.mod_ids.len()),
            })
        })
        .collect();
    json!({
        "read": true,
        "reading": s.is_reading(),
        "saves": read.entries.len(),
        "cached": read.cached,
        "worlds": t.counted,
        "hours": (t.hours * 10.0).round() / 10.0,
        "show_excluded": s.show_excluded,
        "excluded_saves": s.excluded_saves,
        "excluded_worlds": t.excluded_worlds,
        "unreadable": t.unreadable.len(),
        "most_used": t.top.iter().map(|m| json!({"mod": m.name, "worlds": m.worlds})).collect::<Vec<_>>(),
        "unused_mods": t.unused.len(),
        "list": worlds,
    })
}

/// Made-up saves for made-up mods: one colony with an autosave, a manual save and an old one
/// (one world), a second with two saves, a lone one, one long gone, an excluded-looking test
/// save and a file that can't be read. Mods come from the lists on show, so the counts match
/// them, and most of the inactive ones are used by no save.
fn made_up(app: &App) -> Read {
    let names = |side: Side| -> Vec<(String, String)> {
        app.mods
            .list(side)
            .iter()
            .filter_map(|&u| app.mods.get(u))
            .map(|m| (crate::lists::id_of(m), m.name.clone()))
            .collect()
    };
    let active = names(Side::Active);
    let spare = names(Side::Inactive);
    let game = app.mods.current_game();
    let now = crate::saves::now();
    let hours = |h: u64| now.saturating_sub(h * 3_600);

    let with = |extra: &[(String, String)], without: &[usize]| -> Vec<(String, String)> {
        let mut mods: Vec<(String, String)> = active
            .iter()
            .enumerate()
            .filter(|(n, _)| !without.contains(n))
            .map(|(_, m)| m.clone())
            .collect();
        mods.extend(extra.iter().cloned());
        mods
    };
    let hollow = with(&spare.iter().take(3).cloned().collect::<Vec<_>>(), &[]);
    let hollow_old = with(&[], &[5, 9]);
    let ashfall = with(
        &spare.iter().skip(10).take(5).cloned().collect::<Vec<_>>(),
        &[2],
    );
    let tundra: Vec<_> = active.iter().take(active.len() * 3 / 4).cloned().collect();
    let glimmer: Vec<_> = active.iter().take(active.len() / 2).cloned().collect();

    #[allow(clippy::too_many_arguments)]
    let save = |file: &str,
                modified: u64,
                bytes: u64,
                mods: &[(String, String)],
                world: (&str, &str, &str),
                colony: &str,
                story: (&str, &str),
                play_hours: f64,
                ticks: u64,
                colonists: u32| Entry {
        file: format!("{file}.rws"),
        path: format!("madeup/{file}.rws"),
        bytes,
        modified,
        facts: Ok(Facts {
            game_version: format!("{game}.4633 rev1260"),
            mod_ids: mods.iter().map(|(i, _)| i.clone()).collect(),
            mod_names: mods.iter().map(|(_, n)| n.clone()).collect(),
            play_seconds: Some(play_hours * 3600.0),
            ticks_game: Some(ticks),
            start_abs_tick: Some(615_000),
            colony: Some(colony.to_owned()),
            storyteller: Some(story.0.to_owned()),
            difficulty: Some(story.1.to_owned()),
            world_name: Some(world.0.to_owned()),
            seed: Some(world.1.to_owned()),
            random_value: Some("1825576011".to_owned()),
            start_tile: Some(world.2.to_owned()),
            colonists: Some(colonists),
        }),
    };
    let hollow_world = ("Madeup-I", "hollow-seed", "2214,0");
    let ash_world = ("Madeup-II", "ash-seed", "977,0");
    let tundra_world = ("Madeup-III", "tundra-seed", "4010,0");
    let glimmer_world = ("Madeup-IV", "glimmer-seed", "1500,0");
    let mut entries = vec![
        save(
            "Autosave-1",
            hours(2),
            61_000_000,
            &hollow,
            hollow_world,
            "Hollow Creek",
            ("Cassandra", "Rough"),
            212.4,
            5_163_358,
            9,
        ),
        save(
            "Hollow Creek",
            hours(30),
            59_000_000,
            &hollow,
            hollow_world,
            "Hollow Creek",
            ("Cassandra", "Rough"),
            201.0,
            5_040_000,
            9,
        ),
        save(
            "Hollow Creek early",
            hours(24 * 9),
            38_000_000,
            &hollow_old,
            hollow_world,
            "Hollow Creek",
            ("Cassandra", "Rough"),
            96.5,
            2_900_000,
            6,
        ),
        save(
            "Ashfall Outpost",
            hours(24 * 3),
            44_000_000,
            &ashfall,
            ash_world,
            "Ashfall Outpost",
            ("Randy", "Extreme"),
            88.2,
            3_300_000,
            5,
        ),
        save(
            "Ashfall Outpost older",
            hours(24 * 6),
            41_000_000,
            &ashfall,
            ash_world,
            "Ashfall Outpost",
            ("Randy", "Extreme"),
            70.0,
            2_700_000,
            4,
        ),
        save(
            "Tundra Reach",
            hours(24 * 20),
            30_000_000,
            &tundra,
            tundra_world,
            "Tundra Reach",
            ("Phoebe", "Easy"),
            34.7,
            1_450_000,
            3,
        ),
        save(
            "Glimmer Bay",
            hours(24 * 150),
            21_000_000,
            &glimmer,
            glimmer_world,
            "Glimmer Bay",
            ("Cassandra", "Medium"),
            51.9,
            1_900_000,
            0,
        ),
    ];
    entries.push(Entry {
        file: "Broken.rws".to_owned(),
        path: "madeup/Broken.rws".to_owned(),
        bytes: 0,
        modified: hours(24 * 40),
        facts: Err(tr("not a RimWorld save").to_owned()),
    });
    entries.sort_by_key(|e| std::cmp::Reverse(e.modified));
    Read {
        entries,
        dir: None,
        cached: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use read::tests::canned;

    fn entry(
        file: &str,
        modified: u64,
        seed: &str,
        ticks: u64,
        hours: f64,
        mods: &[&str],
    ) -> Entry {
        Entry {
            file: file.to_owned(),
            path: format!("/saves/{file}"),
            bytes: 1,
            modified,
            facts: Ok(Facts {
                mod_ids: mods.iter().map(|m| m.to_string()).collect(),
                mod_names: mods.iter().map(|m| m.to_uppercase()).collect(),
                play_seconds: Some(hours * 3600.0),
                ticks_game: Some(ticks),
                seed: Some(seed.to_owned()),
                random_value: Some("1".to_owned()),
                start_tile: Some("5,0".to_owned()),
                colony: Some(format!("Colony {seed}")),
                ..Facts::default()
            }),
        }
    }

    fn installed(ids: &[&str]) -> Vec<Installed> {
        ids.iter()
            .enumerate()
            .map(|(n, id)| Installed {
                uid: n as u32,
                id: id.to_string(),
                name: id.to_uppercase(),
                active: n % 2 == 0,
            })
            .collect()
    }

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    #[test]
    fn saves_of_one_world_are_one_world_and_the_newest_wins() {
        let entries = vec![
            entry("Autosave-1.rws", 300, "a", 900, 12.0, &["x"]),
            entry("Manual.rws", 200, "a", 800, 10.0, &["x"]),
            entry("Other.rws", 100, "b", 100, 3.0, &["y"]),
        ];
        let t = work_out(&entries, &none(), &none(), &[]);
        assert_eq!(t.worlds.len(), 2);
        assert_eq!(t.counted, 2);
        let a = t.worlds.iter().find(|w| w.saves.len() == 2).unwrap();
        assert_eq!(a.newest, Some(0));
        // 12 + 3 hours, not 12 + 10 + 3.
        assert!((t.hours - 15.0).abs() < 1e-9);

        // Reloading an older save and saving again makes it the newest by file time.
        let mut entries = entries;
        entries[1].modified = 400;
        let t = work_out(&entries, &none(), &none(), &[]);
        let a = t.worlds.iter().find(|w| w.saves.len() == 2).unwrap();
        assert_eq!(a.newest, Some(1));
        assert!((t.hours - 13.0).abs() < 1e-9);
    }

    #[test]
    fn excluding_a_save_promotes_the_next_and_a_world_leaves_the_totals() {
        let entries = vec![
            entry("New.rws", 300, "a", 900, 12.0, &["x"]),
            entry("Old.rws", 200, "a", 800, 10.0, &["x"]),
            entry("Lone.rws", 100, "b", 100, 3.0, &["y"]),
        ];
        let saves: BTreeSet<String> = ["New.rws".to_owned()].into();
        let t = work_out(&entries, &saves, &none(), &[]);
        assert!((t.hours - 13.0).abs() < 1e-9);
        assert_eq!(t.excluded_saves, 1);

        let all: BTreeSet<String> = ["New.rws".to_owned(), "Old.rws".to_owned()].into();
        let t = work_out(&entries, &all, &none(), &[]);
        assert_eq!(t.counted, 1);
        assert!(t.worlds.iter().any(|w| !w.counted()));

        let key = entries[0].facts.as_ref().unwrap().world_key().unwrap();
        let t = work_out(&entries, &none(), &[key].into(), &[]);
        assert_eq!((t.counted, t.excluded_worlds), (1, 1));
        assert!((t.hours - 3.0).abs() < 1e-9);
    }

    #[test]
    fn mods_used_by_no_save_are_the_installed_ones_missing_from_every_counted_save() {
        let entries = vec![
            entry(
                "New.rws",
                300,
                "a",
                900,
                1.0,
                &["ludeon.rimworld", "alpha", "BETA_steam"],
            ),
            // An older save of the same world used a mod since dropped: still "used".
            entry("Old.rws", 200, "a", 800, 1.0, &["ludeon.rimworld", "gamma"]),
            entry("Other.rws", 100, "b", 100, 1.0, &["alpha"]),
        ];
        let mods = installed(&["alpha", "beta", "gamma", "delta", "epsilon"]);
        let t = work_out(&entries, &none(), &none(), &mods);
        let unused: Vec<_> = t.unused.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(unused, ["EPSILON", "DELTA"]);
        // Active ones first: epsilon (index 4) is active, delta (index 3) is not.
        assert!(t.unused[0].active, "active mods are listed first");

        // Leaving a save out lets its mods fall back to unused; a world too.
        let saves: BTreeSet<String> = ["Old.rws".to_owned()].into();
        let t = work_out(&entries, &saves, &none(), &mods);
        assert!(t.unused.iter().any(|u| u.name == "GAMMA"));
        let key = entries[2].facts.as_ref().unwrap().world_key().unwrap();
        let t = work_out(&entries, &none(), &[key].into(), &mods);
        assert!(
            !t.unused.iter().any(|u| u.name == "ALPHA"),
            "the other world still used it"
        );
    }

    #[test]
    fn most_used_counts_worlds_not_saves() {
        let entries = vec![
            entry("A1.rws", 300, "a", 9, 1.0, &["alpha", "beta"]),
            entry("A2.rws", 290, "a", 8, 1.0, &["alpha", "beta"]),
            entry("B.rws", 100, "b", 1, 1.0, &["alpha"]),
        ];
        let t = work_out(&entries, &none(), &none(), &installed(&["alpha", "beta"]));
        assert_eq!(
            t.top[0],
            TopMod {
                id: "alpha".into(),
                name: "ALPHA".into(),
                worlds: 2
            }
        );
        assert_eq!(t.top[1].worlds, 1);
    }

    #[test]
    fn unreadable_saves_are_listed_apart() {
        let mut entries = vec![entry("Good.rws", 2, "a", 1, 1.0, &[])];
        entries.push(Entry {
            facts: Err("nope".into()),
            file: "Bad.rws".into(),
            ..entries[0].clone()
        });
        let t = work_out(&entries, &none(), &none(), &[]);
        assert_eq!((t.unreadable.len(), t.worlds.len()), (1, 1));
    }

    #[test]
    fn exclusions_and_the_cache_persist_and_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("RimHub").join("stats.json");
        let saves: BTreeSet<String> = ["Test.rws".to_owned()].into();
        let worlds: BTreeSet<String> = ["a|1|5,0".to_owned()].into();
        let entries = vec![entry("A.rws", 5, "a", 1, 1.0, &["x"])];
        write_file(&path, &Stored::json(&saves, &worlds, &entries)).unwrap();
        let back = Stats::at(path.clone());
        assert_eq!(back.excluded_saves, saves);
        assert_eq!(back.excluded_worlds, worlds);
        assert_eq!(back.cache, entries);
        assert!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count() == 1,
            "no temp file is left"
        );

        // Count and bytes are bounded, unreadable saves aren't kept, and the newest stay.
        let many: Vec<Entry> = (0..CACHE_SAVES + 50)
            .map(|n| entry(&format!("S{n}.rws"), 10_000 - n as u64, "a", 1, 1.0, &[]))
            .collect();
        let json = Stored::json(&none(), &none(), &many);
        let stored: Stored = serde_json::from_slice(&json).unwrap();
        assert_eq!(stored.entries.len(), CACHE_SAVES);
        assert_eq!(stored.entries[0].file, "S0.rws");
        let heavy: Vec<Entry> = (0..300)
            .map(|n| {
                let mods: Vec<String> = (0..2_000)
                    .map(|m| format!("some.package.id.number{m}"))
                    .collect();
                let mods: Vec<&str> = mods.iter().map(String::as_str).collect();
                entry(&format!("H{n}.rws"), 10_000 - n, "a", 1, 1.0, &mods)
            })
            .collect();
        let json = Stored::json(&none(), &none(), &heavy);
        assert!(json.len() <= CACHE_BYTES);
        assert!(!json.is_empty());
        let mut broken = vec![entry("A.rws", 5, "a", 1, 1.0, &[])];
        broken[0].facts = Err("x".into());
        let stored: Stored =
            serde_json::from_slice(&Stored::json(&none(), &none(), &broken)).unwrap();
        assert!(stored.entries.is_empty());
        // A damaged record is no record.
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(Stats::at(path).cache.is_empty());
    }

    #[test]
    fn a_folder_is_scanned_and_unchanged_saves_come_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        for (file, seed, ticks) in [
            ("Colony.rws", "s1", 1_000),
            ("Colony-auto.rws", "s1", 2_000),
            ("Other.rws", "s2", 500),
        ] {
            std::fs::write(dir.path().join(file), canned(seed, ticks, ticks as f64, 2)).unwrap();
        }
        std::fs::write(dir.path().join("Junk.rws"), "not a save").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();

        let first = scan(dir.path(), &[], Limits::default(), &Progress::default());
        assert_eq!(first.entries.len(), 4);
        assert_eq!(first.cached, 0);
        assert_eq!(first.entries.iter().filter(|e| e.facts.is_err()).count(), 1);
        let t = work_out(&first.entries, &none(), &none(), &[]);
        assert_eq!(t.worlds.len(), 2, "two files of one colony, one of another");

        // Same size and time: answered from the cache, which is believed over the file.
        let mut cache = first.entries.clone();
        for e in &mut cache {
            if let Ok(f) = &mut e.facts {
                f.colony = Some("From the cache".into());
            }
        }
        let second = scan(dir.path(), &cache, Limits::default(), &Progress::default());
        assert_eq!(second.cached, 3 + 1);
        assert!(second.entries.iter().any(|e| {
            e.facts
                .as_ref()
                .is_ok_and(|f| f.colony.as_deref() == Some("From the cache"))
        }));
        // A changed size is read again.
        std::fs::write(
            dir.path().join("Other.rws"),
            canned("s2", 600, 600.0, 7) + "\n",
        )
        .unwrap();
        let third = scan(dir.path(), &cache, Limits::default(), &Progress::default());
        let other = third
            .entries
            .iter()
            .find(|e| e.file == "Other.rws")
            .unwrap();
        assert_eq!(
            other.facts.as_ref().unwrap().colony.as_deref(),
            Some("Hollow Creek")
        );
        // Stopping keeps what was read.
        let stopped = Progress::default();
        stopped.stop.store(true, Ordering::Relaxed);
        assert!(
            scan(dir.path(), &[], Limits::default(), &stopped)
                .entries
                .is_empty()
        );
    }

    #[test]
    fn exclusions_persist_through_actions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stats.json");
        let mut app = App::demo();
        app.stats = Stats::at(path.clone());
        app.apply(&Action::StatsRead).unwrap();
        assert_eq!(app.screen, Screen::Stats);
        let before = app.stats.totals(&app.mods);
        assert_eq!(
            before.worlds.len(),
            4,
            "four colonies, though 7 saves are readable"
        );
        assert_eq!(before.unreadable.len(), 1);

        app.apply(&Action::StatsExcludeWorld {
            world: "Glimmer Bay".into(),
            excluded: true,
        })
        .unwrap();
        app.apply(&Action::StatsExcludeSave {
            file: "Autosave-1".into(),
            excluded: true,
        })
        .unwrap();
        assert!(
            app.apply(&Action::StatsExcludeSave {
                file: "Nope".into(),
                excluded: true
            })
            .is_err()
        );
        assert!(
            app.apply(&Action::StatsExcludeWorld {
                world: "Nowhere".into(),
                excluded: true
            })
            .is_err()
        );
        let after = app.stats.totals(&app.mods);
        assert_eq!(after.counted, 3);
        assert!(after.hours < before.hours);
        // The next save of the colony is the truth now.
        let hollow = app.stats.find(&app.mods, "Hollow Creek").unwrap();
        assert_eq!(
            app.stats.entries()[hollow.newest.unwrap()].file,
            "Hollow Creek.rws"
        );

        // The record is written on a thread; wait for it, then read it as a new session would.
        let mut seen = false;
        for _ in 0..200 {
            let back = Stats::at(path.clone());
            if back.excluded_worlds.len() == 1 && back.excluded_saves.len() == 1 {
                seen = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(seen, "exclusions are kept in stats.json");
        let back = Stats::at(path);
        assert!(back.excluded_saves.contains("Autosave-1.rws"));
        assert!(
            back.excluded_worlds
                .iter()
                .any(|k| k.starts_with("glimmer-seed"))
        );

        // Putting them back restores the totals.
        app.apply(&Action::StatsExcludeWorld {
            world: "Glimmer Bay".into(),
            excluded: false,
        })
        .unwrap();
        app.apply(&Action::StatsExcludeSave {
            file: "Autosave-1.rws".into(),
            excluded: false,
        })
        .unwrap();
        assert_eq!(app.stats.totals(&app.mods).hours, before.hours);
    }

    #[test]
    fn made_up_stats_show_unused_mods_and_go_to_one() {
        let mut app = App::demo();
        app.apply(&Action::Screen {
            screen: Screen::Stats,
        })
        .unwrap();
        let t = app.stats.totals(&app.mods);
        assert!(
            t.unused.len() > 100,
            "most inactive mods are in no made-up save"
        );
        assert!(!t.top.is_empty());
        let name = t.unused[0].name.clone();
        app.apply(&Action::StatsShowMod { name: name.clone() })
            .unwrap();
        assert_eq!(app.screen, Screen::Mods);
        assert_eq!(app.mods.get(app.selected.unwrap()).unwrap().name, name);
        assert!(
            app.apply(&Action::StatsShowMod {
                name: "No such mod".into()
            })
            .is_err()
        );
    }

    #[test]
    fn dates_hours_and_names_read_well() {
        let f = Facts {
            ticks_game: Some(0),
            start_abs_tick: Some(615_000),
            ..Facts::default()
        };
        assert_eq!(date_said(&f).as_deref(), Some("Aprimay 11, 5500"));
        assert_eq!(spaced("VeryHard"), "Very Hard");
        assert_eq!(spaced("Cassandra"), "Cassandra");
        assert_eq!(hours_said(1234.4), "1,234 h");
        assert_eq!(hours_said(3.26), "3.3 h");
    }

    #[test]
    fn long_save_lists_fold_to_newest_three_gap_and_earliest() {
        // Handed over oldest first: the fold must not depend on the order.
        let entries: Vec<Entry> = (0..8)
            .map(|n| entry(&format!("S{n}.rws"), 100 + n, "a", 10 + n, 1.0, &["x"]))
            .collect();
        let all: Vec<usize> = (0..8).collect();
        let v = saves_view(&entries, &all, false);
        assert_eq!(v.head, vec![7, 6, 5]);
        assert_eq!((v.hidden, v.tail), (4, Some(0)));
        // Expanded, or five and under: everything, newest first, no gap.
        assert_eq!(saves_view(&entries, &all, true).head.len(), 8);
        let few = saves_view(&entries, &all[..5], false);
        assert_eq!(
            (few.head, few.hidden, few.tail),
            (vec![4, 3, 2, 1, 0], 0, None)
        );
    }

    #[test]
    fn mods_over_the_run_compare_earliest_with_newest() {
        let entries = vec![
            entry("New.rws", 300, "a", 900_000, 3.0, &["a", "c", "d", "e"]),
            entry("Mid.rws", 200, "a", 500_000, 2.0, &["a", "b", "c"]),
            entry(
                "Old.rws",
                100,
                "a",
                100_000,
                1.0,
                &["a", "b", "ludeon.rimworld"],
            ),
        ];
        let c = mod_changes(&entries, &[0, 1, 2], &none()).unwrap();
        assert_eq!(c.added, vec!["C", "D", "E"]);
        assert_eq!(c.removed, vec!["B"]);
        // Leaving the oldest save out compares against the next one.
        let out: BTreeSet<String> = ["Old.rws".to_owned()].into();
        let c = mod_changes(&entries, &[0, 1, 2], &out).unwrap();
        assert_eq!(
            (c.added, c.removed),
            (vec!["D".into(), "E".into()], vec!["B".into()])
        );
        assert_eq!(mod_changes(&entries, &[0], &none()), None);
        assert_eq!(days_survived(entries[0].facts.as_ref().unwrap()), Some(15));
    }

    #[test]
    fn showing_all_saves_goes_through_apply_and_resets_on_another_world() {
        use crate::layout::Screen;
        let mut app = App::demo();
        app.apply(&Action::Screen {
            screen: Screen::Stats,
        })
        .unwrap();
        app.apply(&Action::StatsSelect {
            world: "Hollow Creek".into(),
        })
        .unwrap();
        app.apply(&Action::StatsShowAllSaves { show: true })
            .unwrap();
        assert!(app.stats.saves_expanded);
        app.apply(&Action::StatsSelect {
            world: "Hollow Creek".into(),
        })
        .unwrap();
        assert!(app.stats.saves_expanded);
        app.apply(&Action::StatsSelect {
            world: "Ashfall Outpost".into(),
        })
        .unwrap();
        assert!(!app.stats.saves_expanded);
        app.apply(&Action::StatsShowAllSaves { show: false })
            .unwrap();
        assert!(!app.stats.saves_expanded);
    }
}
