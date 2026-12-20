//! The Textures screen's state, in three parts, as RimStack has them:
//!
//! - **Conflicts**: pairs of active mods that ship the same texture. The game keeps the one from
//!   the mod that loads later; the screen shows both side by side (or their difference) and lets
//!   the player keep the earlier one instead. Keeping the earlier one renames the later mod's
//!   file (core's `hidden`, recorded so it can be put back); keeping the later one puts it back.
//!   RimStack shows this from a mod's Details ("compare textures"); RimHub lists every pair.
//! - **Replaces the game's**: from 1.7, each active mod's textures that replace one of the game's
//!   own in `Assets.zip`, grouped by mod and folder. The game's picture is unpacked from its pack
//!   and compared side by side or by difference with the mod's; keeping the game's renames the
//!   mod's file to `.rimstack-hidden` (same record and undo as Conflicts), and keeping the mod's
//!   puts it back. Faint textures can be shown at full strength without changing their files.
//! - **DDS files**: every mod's textures counted (`textures::summarize`): how many have a `.dds`
//!   beside their `.png`, which RimStack or RimHub made, and which are out of date. Up to 1.6 a
//!   DDS loads faster, so they can be converted, rebuilt and removed again. From 1.7 the game
//!   compresses every texture itself, so nothing is converted; instead the screen finds the DDS
//!   files that only repeat their PNG (`spare`, Workshop mods only: Steam brings them back) and
//!   those the game refuses or that hide a texture the mod packed (`ddsaudit`).
//!
//! **Nothing here touches the disk on the window's thread.** Reading every mod's textures, and
//! every change to them, is one job on a thread at a time; it sends its progress and its result
//! and wakes the window, and `App::poll` lands them. The flag every mod checks stops it (what is
//! done stays done). Headless runs (no waker) run the job in place, so tests and `--snap` stay
//! synchronous, as saves and searches do. The game's packed texture list is read once per scan
//! and kept while the pack files' sizes and mtimes are unchanged.
//!
//! **What is written, and how it comes back.** Converting writes `.dds` files beside the
//! `.png`s, and only after the manifest naming them (`<data>/RimHub/textures.json`) is on disk;
//! "remove converted" deletes only the ones the manifest names that are still byte for byte as
//! written. Keeping an earlier mod's texture (or keeping the game's) renames the later mod's (or
//! the mod's) to `.rimstack-hidden`, recorded in `<data>/RimHub/hidden.json`; keeping the later
//! one (or keeping the mod's) renames it back. Setting a bad DDS aside renames it to
//! `.dds.rimstack-bad`. Only deleting spare DDS files deletes something nobody made here, and
//! only after the player confirms it, as in RimStack: Steam brings a Workshop mod's own files back
//! when it checks the mod. Until RimHub has its own manifest and record, RimStack's
//! (`<data>/RimStack`) are read so what RimStack made or hid is known; RimHub writes only its own
//! copies. The game's unpacked and raised pictures are in `<data>/RimHub/cache`.
//!
//! Made-up mods have no folders, so they get made-up textures and pictures drawn in memory; every
//! action works on those without touching the disk.

use rimstack_core::base::atomic_file;
use rimstack_core::base::translate::named;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use image::RgbaImage;
use rimstack_core::mods::hidden::{self, Hidden};
use rimstack_core::mods::list::Category;
use rimstack_core::mods::textures::{self as core, Manifest, State, Summary};
use rimstack_core::mods::{conflicts, ddsaudit, opacity, spare, texdiff};
use rimstack_core::rimworld::engine::Engine;
use rimstack_core::rimworld::gametextures::{self, Packed};
use rimstack_core::rimworld::loadfolders;
use rimstack_core::rimworld::paths::Source;
use rune::{Pixels, TextEdit, Waker};
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::Side;

/// Progress is sent after this many mods (or textures, while converting).
const PROGRESS_EVERY: usize = 10;
/// Made-up pictures kept drawn; more are drawn again.
const MOST_PICTURES: usize = 96;
/// A conflicting picture is decoded to fit this, at 2x of the largest box it is shown in.
pub const PICTURE: crate::images::Want = crate::images::Want::Fit(512, 512);

/// Which part of the screen shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// Textures two active mods both ship, and which one the game uses.
    #[default]
    Conflicts,
    /// Active mods' textures that replace the game's own, from 1.7.
    Replaces,
    /// Each mod's DDS files: converting, cleaning up, checking.
    Dds,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Conflicts, Part::Replaces, Part::Dds];

    pub fn label(self) -> &'static str {
        match self {
            Part::Conflicts => named("Conflicts"),
            Part::Replaces => named("Replaces the game's"),
            Part::Dds => named("DDS files"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Part::Conflicts => "conflicts",
            Part::Replaces => "replaces",
            Part::Dds => "dds",
        }
    }
}

/// How a conflicting texture is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    #[default]
    SideBySide,
    /// The pixels that differ, coloured as in the later mod's picture.
    Difference,
    Wipe,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::SideBySide, Look::Wipe, Look::Difference];

    pub fn label(self) -> &'static str {
        match self {
            Look::SideBySide => named("Side by side"),
            Look::Difference => named("Difference"),
            Look::Wipe => named("Slider"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Look::SideBySide => "side-by-side",
            Look::Difference => "difference",
            Look::Wipe => "wipe",
        }
    }
}

/// Which of a pair's two textures the game should use. On Replaces the earlier side is the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    /// The mod that loads first (or the game): the later one's (or mod's) file is set aside.
    Earlier,
    /// The mod that loads last (or the mod): its file is put back.
    Later,
}

/// What waits for the player to confirm it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    /// Delete every DDS file RimHub or RimStack made, in the mods on show.
    RemoveAll,
    /// Rename every DDS file the check found to `.dds.rimstack-bad`.
    SetAside,
    /// Delete every spare DDS file found.
    DeleteSpare,
}

// ---------------------------------------------------------------------------------------------
// What a reading finds.

/// A texture two active mods both ship.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    /// As the game names it: its path under `Textures`, lower case, without `.png`.
    pub name: String,
    /// The `.png` under its own name, set aside or not; empty for made-up mods.
    pub earlier: PathBuf,
    pub later: PathBuf,
    pub earlier_hidden: bool,
    pub later_hidden: bool,
    pub earlier_bytes: u64,
    pub later_bytes: u64,
    /// Width and height, read from the file's header.
    pub earlier_size: Option<(u32, u32)>,
    pub later_size: Option<(u32, u32)>,
}

impl Shared {
    pub fn file(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }

    pub fn folder(&self) -> &str {
        self.name.rsplit_once('/').map_or("", |(dir, _)| dir)
    }

    /// The earlier mod's is used: the later one's is set aside and the earlier one's isn't.
    pub fn keeps_earlier(&self) -> bool {
        self.later_hidden && !self.earlier_hidden
    }

    /// Someone chose: either side is set aside.
    pub fn chosen(&self) -> bool {
        self.earlier_hidden || self.later_hidden
    }

    /// Where the file is on disk: under its set-aside name when it's set aside.
    pub fn on_disk(&self, earlier: bool) -> PathBuf {
        let (path, hidden) = match earlier {
            true => (&self.earlier, self.earlier_hidden),
            false => (&self.later, self.later_hidden),
        };
        match hidden {
            true => {
                let mut name = path.as_os_str().to_os_string();
                name.push(hidden::SUFFIX);
                PathBuf::from(name)
            }
            false => path.clone(),
        }
    }

    fn key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.name,
            self.on_disk(true).display(),
            self.on_disk(false).display()
        )
    }
}

/// Two active mods and every texture both ship; `earlier` loads first.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub earlier: u32,
    pub later: u32,
    pub textures: Vec<Shared>,
}

impl Pair {
    pub fn kept_earlier(&self) -> usize {
        self.textures.iter().filter(|t| t.keeps_earlier()).count()
    }
}

/// A game texture an active mod replaces with its own `.png`.
#[derive(Clone, Debug, PartialEq)]
pub struct Replaced {
    /// The mod whose texture replaces the game's.
    pub uid: u32,
    /// As the game names it: its path under `Textures`, lower case, without `.png`.
    pub name: String,
    /// The `.png` under its own name; where it is on disk follows `hidden`.
    pub file: PathBuf,
    /// The mod's file is set aside, so the game's texture is used.
    pub hidden: bool,
    pub bytes: u64,
    pub size: Option<(u32, u32)>,
    /// Where the game's picture is in its own pack; `None` for made-up mods.
    pub packed: Option<Packed>,
    /// The game's texture in its pack, in bytes.
    pub game_bytes: u64,
    pub game_size: Option<(u32, u32)>,
}

impl Replaced {
    pub fn file(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }

    pub fn folder(&self) -> &str {
        self.name.rsplit_once('/').map_or("", |(dir, _)| dir)
    }

    /// Where the mod's file is on disk: under its set-aside name when it's set aside.
    pub fn on_disk(&self) -> PathBuf {
        match self.hidden {
            true => set_aside_name(&self.file),
            false => self.file.clone(),
        }
    }

    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.uid, self.name, self.on_disk().display())
    }
}

/// A row of the Replaces the game's list: a mod heading, a folder, or one of its textures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplaceLine {
    Mod {
        uid: u32,
        textures: usize,
    },
    Folder {
        uid: u32,
        path: String,
        name: String,
        depth: usize,
        textures: usize,
        open: bool,
    },
    /// `at` is its place among the replacements in the scan.
    Texture {
        at: usize,
        depth: usize,
    },
}

/// One side's opacity: its peak in percent, and the copy with opacity raised when faint.
#[derive(Clone, Debug, PartialEq)]
pub struct Faint {
    pub peak: u8,
    /// Where the raised copy is; empty for made-up textures, which are drawn raised.
    pub raised: Option<PathBuf>,
}

/// A made-up picture's cache key: mod, texture name and opacity.
type MadeUpPictureKey = (u32, String, u8);
/// A made-up drawn picture and its pixels.
type MadeUpPicture = (Pixels, RgbaImage);

/// What showing one replacement needs: the game's unpacked picture and both sides' opacity.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub game_file: Option<PathBuf>,
    pub game_size: Option<(u32, u32)>,
    pub game_opacity: Option<Faint>,
    pub mod_opacity: Option<Faint>,
}

/// The game's packed texture list and a stamp of the files it was read from.
#[derive(Default)]
struct PackedCache {
    stamp: Vec<(PathBuf, Option<(SystemTime, u64)>)>,
    packed: BTreeMap<String, Packed>,
}

/// One mod's textures, counted.
#[derive(Clone, Debug, PartialEq)]
pub struct DdsRow {
    pub uid: u32,
    pub name: String,
    pub active: bool,
    pub workshop: bool,
    /// Its package ID, folded: what the skip list keeps.
    pub key: String,
    pub sum: Summary,
    pub skipped: bool,
}

impl DdsRow {
    pub fn state(&self) -> State {
        self.sum.state(self.skipped)
    }

    pub fn waits(&self, converts: bool) -> bool {
        self.sum.waits(self.skipped, converts)
    }

    /// Nothing left to convert or rebuild: the row is quieter.
    pub fn settled(&self) -> bool {
        self.sum.not_converted() == 0 && self.sum.out_of_date == 0
    }

    pub fn made(&self) -> usize {
        self.sum.converted + self.sum.out_of_date
    }
}

/// Everything one reading found.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    /// Mods with textures, what waits first, then by name.
    pub rows: Vec<DdsRow>,
    /// In load order of the earlier mod, then the later.
    pub pairs: Vec<Pair>,
    /// Active mods' textures that replace the game's, by mod in load order then name.
    pub replaces: Vec<Replaced>,
    /// The game is one a DDS loads faster in (up to 1.6).
    pub converts: bool,
    pub made_up: bool,
    /// Stopped before every mod was read: what's shown is partial.
    pub stopped: bool,
}

/// What a check or a search for spare files found, grouped by mod.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: FoundKind,
    pub groups: Vec<FoundGroup>,
    /// Groups unfolded; folded by default, as RimStack shows them.
    pub open: HashSet<usize>,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FoundKind {
    /// DDS files the game refuses, or that hide a packed texture.
    Refused,
    /// DDS files that show the same picture as their PNG (from 1.7, Workshop mods).
    Spare,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoundGroup {
    pub uid: Option<u32>,
    pub name: String,
    pub bytes: Option<u64>,
    pub items: Vec<FoundItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoundItem {
    /// Inside the mod's folder.
    pub shown: String,
    /// Why it's refused, or its size.
    pub note: String,
    pub file: PathBuf,
    spare: Option<spare::Spare>,
}

/// A row of a found list: a mod's heading, or one of its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundLine {
    Group(usize),
    Item(usize, usize),
}

impl Found {
    fn new(kind: FoundKind, mut groups: Vec<FoundGroup>) -> Found {
        match kind {
            FoundKind::Refused => groups.sort_by(|a, b| a.name.cmp(&b.name)),
            FoundKind::Spare => {
                groups.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)))
            }
        }
        Found {
            kind,
            groups,
            open: HashSet::new(),
            revision: 0,
        }
    }

    pub fn files(&self) -> usize {
        self.groups.iter().map(|g| g.items.len()).sum()
    }

    pub fn bytes(&self) -> u64 {
        self.groups.iter().filter_map(|g| g.bytes).sum()
    }

    pub fn first_file(&self) -> Option<&Path> {
        Some(self.groups.first()?.items.first()?.file.as_path())
    }

    pub fn lines(&self) -> Vec<FoundLine> {
        let mut lines = Vec::new();
        for (at, group) in self.groups.iter().enumerate() {
            lines.push(FoundLine::Group(at));
            if self.open.contains(&at) {
                lines.extend((0..group.items.len()).map(|item| FoundLine::Item(at, item)));
            }
        }
        lines
    }
}

/// The difference of the texture on show.
#[derive(Clone, Debug)]
pub struct Diff {
    pub pixels: Pixels,
    pub differing: u64,
    pub total: u64,
    /// The two aren't the same size: the earlier one was stretched to the later one's.
    pub stretched: bool,
}

/// A row of the conflicts list: a pair's heading, or one of its textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Line {
    Pair(usize),
    Texture(usize, usize),
}

/// What the job running is doing, as the screen says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Work {
    Reading,
    Converting,
    Removing,
    Checking,
    Comparing,
    Deleting,
    SettingAside,
    Keeping,
    TakingBack,
}

impl Work {
    pub fn said(self) -> &'static str {
        match self {
            Work::Reading => crate::language::tr("Reading textures"),
            Work::Converting => crate::language::tr("Converting textures"),
            Work::Removing => crate::language::tr("Removing converted DDS files"),
            Work::Checking => crate::language::tr("Checking every DDS file"),
            Work::Comparing => crate::language::tr("Comparing each DDS with its PNG"),
            Work::Deleting => crate::language::tr("Deleting spare DDS files"),
            Work::SettingAside => crate::language::tr("Setting DDS files aside"),
            Work::Keeping => crate::language::tr("Keeping textures"),
            Work::TakingBack => crate::language::tr("Taking back a texture change"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Where RimHub keeps what it made and hid.

/// `<data>/RimHub` and `<data>/RimStack`: RimHub's own files, and RimStack's, read until RimHub
/// has its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Files {
    pub own: PathBuf,
    pub theirs: PathBuf,
}

impl Files {
    /// Under the system's data folder, as lists are; `None` without a home folder.
    pub fn default_dirs() -> Option<Files> {
        use rimstack_core::rimworld::paths;
        let env = &paths::from_environment;
        let home = paths::home(env);
        if home.as_os_str().is_empty() {
            return None;
        }
        let (_, data) = paths::app_dirs(paths::Os::running(), &home, env);
        Some(Files {
            own: data.join(crate::brand::FOLDER),
            theirs: data.join("RimStack"),
        })
    }

    /// RimHub's copy of `name` once it has one; RimStack's until then.
    fn readable(&self, name: &str) -> PathBuf {
        let own = self.own.join(name);
        match own.exists() {
            true => own,
            false => self.theirs.join(name),
        }
    }

    pub fn manifest_file(&self) -> PathBuf {
        self.own.join("textures.json")
    }

    fn manifest(&self) -> Manifest {
        Manifest::read(&self.readable("textures.json"))
    }

    pub fn hidden_file(&self) -> PathBuf {
        self.own.join("hidden.json")
    }

    fn hidden(&self) -> Hidden {
        Hidden::read(&self.readable("hidden.json"))
    }

    pub fn skip_file(&self) -> PathBuf {
        self.own.join("texture-skip.json")
    }

    fn skipped(&self) -> HashSet<String> {
        std::fs::read_to_string(self.skip_file())
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
            .unwrap_or_default()
            .into_iter()
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// The job: one at a time, on a thread with a window, in place without.

/// What the screen hears from the job running.
enum Heard {
    Progress(usize, usize),
    Scanned(Box<Scan>),
    Worked(Worked),
}

/// What a job that changed something says back.
#[derive(Default)]
struct Worked {
    said: String,
    problem: bool,
    found: Option<Found>,
    /// Close the found list on show (its files are gone).
    close_found: bool,
    /// Count every mod's textures again.
    rescan: bool,
    /// Textures whose `.png` was set aside (`true`) or put back (`false`).
    hidden: Vec<(PathBuf, bool)>,
    /// RimHub's set-aside record as written, so the Files tab's copy (`App::hidden`) follows.
    record: Option<Hidden>,
    /// For the journal: what was done, and what takes it back.
    journal: Option<Box<(String, serde_json::Value)>>,
    /// The journal entry this job took back.
    took_back: Option<u64>,
}

struct Running {
    stop: Arc<AtomicBool>,
    rx: Receiver<Heard>,
    what: Work,
}

/// The job's way back: each message wakes the window.
struct Tell {
    tx: Sender<Heard>,
    waker: Option<Waker>,
}

impl Tell {
    fn send(&self, heard: Heard) {
        let _ = self.tx.send(heard);
        if let Some(waker) = &self.waker {
            waker();
        }
    }
}

/// An installed mod, as a job needs it.
#[derive(Clone, Debug)]
struct ModIn {
    uid: u32,
    name: String,
    folder: PathBuf,
    key: String,
    active: bool,
    workshop: bool,
}

/// What a job reads from: the installed mods, the load order first.
#[derive(Clone)]
struct Input {
    mods: Vec<ModIn>,
    game_version: String,
    files: Files,
    game_dir: Option<PathBuf>,
    packed: Arc<Mutex<PackedCache>>,
}

impl Input {
    fn engine(&self) -> Engine {
        Engine::of(&self.game_version)
    }

    fn active_keys(&self) -> HashSet<String> {
        self.mods
            .iter()
            .filter(|m| m.active)
            .map(|m| m.key.clone())
            .collect()
    }

    /// The folders the game reads of one mod, with the load order as it is.
    fn loaded(&self, m: &ModIn, active: &HashSet<String>) -> Vec<PathBuf> {
        loadfolders::folders(&m.folder, &self.game_version, &|k| active.contains(k))
    }

    fn only(&self, uids: &[u32]) -> Vec<ModIn> {
        self.mods
            .iter()
            .filter(|m| uids.contains(&m.uid))
            .cloned()
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// The screen's state.

pub struct Textures {
    pub part: Part,
    /// What the last reading found; `None` before the first.
    pub scan: Option<Scan>,
    /// Bumped when the lists' rows change, so they re-key only then.
    pub revision: u64,
    /// Narrows the conflicts to textures and mods whose name holds it.
    pub filter: TextEdit,
    /// The conflicts list's rows: each pair, and the textures of the one picked.
    pub lines: Vec<Line>,
    /// The replacements list's rows: mods, folders and textures.
    pub replace_lines: Vec<ReplaceLine>,
    /// Folders closed in the replacements list, by `uid|path`.
    pub replace_closed: HashSet<String>,
    /// Index into `scan.replaces`.
    pub replace_picked: Option<usize>,
    /// Folders closed while a filter is on, kept apart so clearing it restores the others.
    replace_closed_found: HashSet<String>,
    /// Shows faint textures at full strength without changing their files.
    pub boost: bool,
    /// The picked replacement's prepared game picture and opacity, by `Replaced::key`.
    prepared: Option<(String, Result<Prepared, String>)>,
    preparing: Option<(String, Receiver<Result<Prepared, String>>)>,
    /// The game's packed textures, kept across scans while the pack files don't change.
    packed: Arc<Mutex<PackedCache>>,
    /// Index into `scan.pairs`.
    pub pair: Option<usize>,
    /// Index into the picked pair's `textures`.
    pub texture: Option<usize>,
    pub look: Look,
    /// Zoom, pan and the slider's divider, shared by every look.
    pub view: TextureView,
    /// Framed pictures, by what they were drawn from: see `framed`.
    shown: RefCell<Vec<(ShownKey, Pixels)>>,
    /// The real textures on show. Their own cache, not the app's thumbnails, because the
    /// slider and zoom read their pixels, and a decode landing must rebuild the view.
    pub preview_images: crate::images::Images,
    /// The difference of the texture on show, by `Shared::key`.
    pub difference: Option<(String, Result<Diff, String>)>,
    differing: Option<(String, Receiver<Result<Diff, String>>)>,
    /// Shows every mod with textures, not just the active ones.
    pub all_mods: bool,
    /// The DDS row picked, by `uid`.
    pub picked: Option<u32>,
    pub found: Option<Found>,
    pub ask: Option<Ask>,
    /// What the last job said went wrong, kept on screen until the next.
    pub problem: Option<String>,
    /// Where the manifest, the record of hidden textures and the skip list live; `None` for
    /// made-up mods, which keep them in memory.
    pub files: Option<Files>,
    /// Package IDs left out of "convert remaining" (up to 1.6).
    pub skip: HashSet<String>,
    /// The selected row to bring into view on the next poll.
    pub reveal: bool,
    running: Option<Running>,
    progress: Option<(usize, usize)>,
    /// A reading is wanted once the job running ends.
    stale: bool,
    /// Made-up pictures, drawn once, by mod, name and opacity.
    pictures: RefCell<HashMap<MadeUpPictureKey, MadeUpPicture>>,
    /// Made-up: the bad DDS files were set aside.
    made_up_aside: bool,
}

impl Default for Textures {
    fn default() -> Self {
        Textures {
            part: Part::Conflicts,
            scan: None,
            revision: 0,
            filter: TextEdit::new(""),
            lines: Vec::new(),
            replace_lines: Vec::new(),
            replace_closed: HashSet::new(),
            replace_picked: None,
            replace_closed_found: HashSet::new(),
            boost: false,
            prepared: None,
            preparing: None,
            packed: Arc::default(),
            pair: None,
            texture: None,
            look: Look::SideBySide,
            view: TextureView::default(),
            shown: RefCell::default(),
            preview_images: crate::images::Images::bounded(12, 12 << 20),
            difference: None,
            differing: None,
            all_mods: false,
            picked: None,
            found: None,
            ask: None,
            problem: None,
            files: None,
            skip: HashSet::new(),
            reveal: false,
            running: None,
            progress: None,
            stale: false,
            pictures: RefCell::default(),
            made_up_aside: false,
        }
    }
}

impl Textures {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn work(&self) -> Option<Work> {
        self.running.as_ref().map(|r| r.what)
    }

    /// "Reading textures… 120 of 412" while a job runs.
    pub fn progress_said(&self) -> Option<String> {
        let what = self.work()?.said();
        Some(match self.progress {
            Some((done, total)) if total > 0 => crate::tr!("{}… {} of {}", what, done, total),
            _ => format!("{what}…"),
        })
    }

    pub fn converts(&self) -> bool {
        self.scan.as_ref().is_some_and(|s| s.converts)
    }

    pub fn made_up(&self) -> bool {
        self.scan.as_ref().is_some_and(|s| s.made_up)
    }

    pub fn pairs(&self) -> &[Pair] {
        self.scan.as_ref().map_or(&[], |s| &s.pairs)
    }

    pub fn chosen_pair(&self) -> Option<&Pair> {
        self.pairs().get(self.pair?)
    }

    pub fn chosen(&self) -> Option<&Shared> {
        self.chosen_pair()?.textures.get(self.texture?)
    }

    pub fn replacements(&self) -> &[Replaced] {
        self.scan.as_ref().map_or(&[], |s| &s.replaces)
    }

    pub fn picked_replacement(&self) -> Option<&Replaced> {
        self.replacements().get(self.replace_picked?)
    }

    /// The mod whose copy of `name` the game uses: the last-loading active mod whose file isn't
    /// set aside. `None` when the game's own texture is used.
    pub fn replacement_winner(&self, name: &str) -> Option<&Replaced> {
        self.replacements()
            .iter()
            .rev()
            .find(|r| r.name == name && !r.hidden)
    }

    /// The later-loading mod whose copy beats `repl`'s when its own file isn't set aside,
    /// whether or not `repl`'s file is set aside itself.
    pub fn loses_to(&self, repl: &Replaced) -> Option<&Replaced> {
        let list = self.replacements();
        let me = list
            .iter()
            .position(|r| r.uid == repl.uid && r.name == repl.name)?;
        list.iter()
            .skip(me + 1)
            .rev()
            .find(|r| r.name == repl.name && !r.hidden)
    }

    /// Why "keep the mod's" can't make `repl`'s copy the one used: another mod's copy is in use,
    /// either one loading later or an earlier one kept in Conflicts. Putting `repl`'s file back
    /// then would undo that choice without saying so.
    pub fn kept_instead(&self, repl: &Replaced, name_of: &dyn Fn(u32) -> String) -> Option<String> {
        let winner = self
            .replacement_winner(&repl.name)
            .filter(|w| w.uid != repl.uid)?;
        Some(match self.loses_to(repl).is_some() {
            true => crate::tr!("{} ({} loads later)", repl.name, name_of(winner.uid)),
            false => crate::tr!(
                "{} ({}'s is kept in Conflicts)",
                repl.name,
                name_of(winner.uid)
            ),
        })
    }

    /// Whether `repl`'s mod is the one whose copy the game uses for its texture.
    pub fn replacement_used(&self, repl: &Replaced) -> bool {
        self.replacement_winner(&repl.name)
            .is_some_and(|winner| winner.uid == repl.uid)
    }

    /// The game's own texture is used for `repl`'s name only when no active mod's copy is in use.
    pub fn game_used(&self, repl: &Replaced) -> bool {
        self.replacement_winner(&repl.name).is_none()
    }

    pub fn prepared_for(&self, repl: &Replaced) -> Option<&Prepared> {
        let (key, result) = self.prepared.as_ref()?;
        (*key == repl.key())
            .then_some(result.as_ref().ok())
            .flatten()
    }

    pub fn preparing(&self, repl: &Replaced) -> bool {
        self.preparing
            .as_ref()
            .is_some_and(|(key, _)| *key == repl.key())
    }

    /// Visible replacements under the filter, in list order.
    pub fn shown_replaces(&self) -> Vec<usize> {
        self.replace_lines
            .iter()
            .filter_map(|line| match line {
                ReplaceLine::Texture { at, .. } => Some(*at),
                _ => None,
            })
            .collect()
    }

    /// The DDS rows on show: the active mods', or every mod's.
    pub fn rows(&self) -> Vec<&DdsRow> {
        self.scan.as_ref().map_or(Vec::new(), |s| {
            s.rows
                .iter()
                .filter(|r| self.all_mods || r.active)
                .collect()
        })
    }

    pub fn picked_row(&self) -> Option<&DdsRow> {
        let uid = self.picked?;
        self.scan.as_ref()?.rows.iter().find(|r| r.uid == uid)
    }

    fn filter_text(&self) -> String {
        self.filter.text.trim().to_lowercase()
    }

    /// Whether the texture shows under the filter; `names` are the pair's mods' names.
    fn passes(&self, t: &Shared, names_match: bool, filter: &str) -> bool {
        filter.is_empty() || names_match || t.name.contains(filter)
    }

    /// Rebuilds the conflicts rows from the pairs, the filter and the pair picked.
    fn relines(&mut self, names: &dyn Fn(u32) -> String) {
        let filter = self.filter_text();
        let mut lines = Vec::new();
        for (p, pair) in self.pairs().iter().enumerate() {
            let names_match = !filter.is_empty()
                && (names(pair.earlier).to_lowercase().contains(&filter)
                    || names(pair.later).to_lowercase().contains(&filter));
            let shown: Vec<usize> = (0..pair.textures.len())
                .filter(|&t| self.passes(&pair.textures[t], names_match, &filter))
                .collect();
            if shown.is_empty() {
                continue;
            }
            lines.push(Line::Pair(p));
            if self.pair == Some(p) {
                lines.extend(shown.into_iter().map(|t| Line::Texture(p, t)));
            }
        }
        self.lines = lines;
        self.rebuild_replace_lines(names);
        self.revision += 1;
    }

    fn replace_shows(&self, repl: &Replaced, names: &dyn Fn(u32) -> String, filter: &str) -> bool {
        filter.is_empty()
            || repl.name.contains(filter)
            || names(repl.uid).to_lowercase().contains(filter)
    }

    /// Rebuilds the replacements rows: each mod, then its folders (which close), then textures.
    fn rebuild_replace_lines(&mut self, names: &dyn Fn(u32) -> String) {
        let filter = self.filter_text();
        let closed = match filter.is_empty() {
            true => &self.replace_closed,
            false => &self.replace_closed_found,
        };
        let mut shown: Vec<usize> = (0..self.replacements().len())
            .filter(|&at| self.replace_shows(&self.replacements()[at], names, &filter))
            .collect();
        shown.sort_by(|&a, &b| {
            let (a, b) = (&self.replacements()[a], &self.replacements()[b]);
            a.uid
                .cmp(&b.uid)
                .then_with(|| replace_order(&a.name, &b.name))
        });
        let mut counts: HashMap<(u32, &str), usize> = HashMap::new();
        for &at in &shown {
            let repl = &self.replacements()[at];
            for folder in folders_of(&repl.name) {
                *counts.entry((repl.uid, folder)).or_default() += 1;
            }
        }
        let mut lines = Vec::new();
        let mut previous: Option<(u32, &str)> = None;
        let mut at = 0;
        while at < shown.len() {
            let first = &self.replacements()[shown[at]];
            let uid = first.uid;
            let mut end = at;
            while end < shown.len() && self.replacements()[shown[end]].uid == uid {
                end += 1;
            }
            lines.push(ReplaceLine::Mod {
                uid,
                textures: end - at,
            });
            let mut before = "";
            for &index in &shown[at..end] {
                let repl = &self.replacements()[index];
                let mut depth = 0;
                let mut hidden = false;
                for path in folders_of(&repl.name) {
                    let key = format!("{uid}|{path}");
                    let open = !closed.contains(&key);
                    let same_mod = previous.is_some_and(|(u, _)| u == uid);
                    if !hidden && !(same_mod && is_in(before, path)) {
                        lines.push(ReplaceLine::Folder {
                            uid,
                            path: path.to_string(),
                            name: path.rsplit('/').next().unwrap_or(path).to_string(),
                            depth,
                            textures: counts.get(&(uid, path)).copied().unwrap_or(0),
                            open,
                        });
                    }
                    hidden |= !open;
                    depth += 1;
                }
                if !hidden {
                    lines.push(ReplaceLine::Texture { at: index, depth });
                }
                before = &repl.name;
                previous = Some((uid, before));
            }
            at = end;
        }
        self.replace_lines = lines;
    }

    /// The textures of the picked pair that show under the filter.
    fn shown_textures(&self, names: &dyn Fn(u32) -> String) -> Vec<usize> {
        let Some(pair) = self.chosen_pair() else {
            return Vec::new();
        };
        let filter = self.filter_text();
        let names_match = !filter.is_empty()
            && (names(pair.earlier).to_lowercase().contains(&filter)
                || names(pair.later).to_lowercase().contains(&filter));
        (0..pair.textures.len())
            .filter(|&t| self.passes(&pair.textures[t], names_match, &filter))
            .collect()
    }

    /// A made-up texture's picture: drawn once, from its mod and name.
    pub fn made_up_picture(&self, uid: u32, name: &str) -> Pixels {
        self.made_up_drawn(uid, name).0
    }

    fn made_up_drawn(&self, uid: u32, name: &str) -> (Pixels, RgbaImage) {
        self.made_up_drawn_alpha(uid, name, 255)
    }

    fn made_up_drawn_alpha(&self, uid: u32, name: &str, alpha: u8) -> (Pixels, RgbaImage) {
        let key = (uid, name.to_string(), alpha);
        let mut kept = self.pictures.borrow_mut();
        if let Some(found) = kept.get(&key) {
            return found.clone();
        }
        if kept.len() >= MOST_PICTURES {
            kept.clear();
        }
        let picture = draw_alpha(uid, name, alpha);
        let pixels = Pixels::new();
        pixels.set(picture.width(), picture.height(), picture.as_raw().clone());
        kept.insert(key, (pixels.clone(), picture.clone()));
        (pixels, picture)
    }

    /// A made-up replacement's picture: the game's, or the mod's at its own strength.
    pub fn made_up_replaced_picture(&self, repl: &Replaced, earlier: bool, boost: bool) -> Pixels {
        match earlier {
            true => self.made_up_drawn_alpha(GAME_UID, &repl.name, 255).0,
            false => {
                let alpha = match made_up_faint(repl) && !boost {
                    true => 60,
                    false => 255,
                };
                self.made_up_drawn_alpha(repl.uid, &repl.name, alpha).0
            }
        }
    }
}

/// The folders a texture is in, the outermost first.
fn folders_of(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('/').map(|(at, _)| &name[..at])
}

fn is_in(name: &str, folder: &str) -> bool {
    name.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// A folder's own textures, then those of each folder in it, as the list groups them.
fn folder_parts(name: &str) -> (&str, &str) {
    name.rsplit_once('/').unwrap_or(("", name))
}

fn replace_order(one: &str, other: &str) -> std::cmp::Ordering {
    let ((one, file), (other, other_file)) = (folder_parts(one), folder_parts(other));
    let folders = one.split('/').cmp(other.split('/'));
    folders.then_with(|| file.cmp(other_file))
}

fn name_of(app: &App) -> impl Fn(u32) -> String + '_ {
    |uid| app.mods.get(uid).map_or(String::new(), |m| m.name.clone())
}

fn relines(app: &mut App) {
    let mods = &app.mods;
    let names = |uid: u32| mods.get(uid).map_or(String::new(), |m| m.name.clone());
    app.textures.relines(&names);
}

// ---------------------------------------------------------------------------------------------
// Starting and landing jobs.

/// What every job reads from, for an installed game; `None` for made-up mods.
fn input(app: &App) -> Option<Input> {
    let game = app.game.as_ref()?;
    let files = app.textures.files.clone()?;
    let library = &game.library;
    let mut mods = Vec::new();
    for side in [Side::Active, Side::Inactive] {
        for &uid in app.mods.list(side) {
            let Some(m) = app.mods.get(uid) else { continue };
            let Some(inst) = m.installed.and_then(|id| library.get(id)) else {
                continue;
            };
            if inst.leftover {
                continue;
            }
            mods.push(ModIn {
                uid,
                name: m.name.clone(),
                folder: inst.path.clone(),
                key: inst.key().unwrap_or_default(),
                active: side == Side::Active,
                workshop: inst.source == Source::Workshop,
            });
        }
    }
    Some(Input {
        mods,
        game_version: library.game_version.clone(),
        files,
        game_dir: game.game_dir.clone(),
        packed: app.textures.packed.clone(),
    })
}

fn busy(app: &App) -> Result<(), String> {
    match app.textures.work() {
        Some(what) => Err(crate::tr!(
            "{} — wait for it to finish, or stop it",
            what.said()
        )),
        None => Ok(()),
    }
}

/// Runs `job` on a thread when there's a window to wake, in place when there isn't.
fn start(
    app: &mut App,
    what: Work,
    job: impl FnOnce(&Tell, &AtomicBool) + Send + 'static,
) -> Result<String, String> {
    busy(app)?;
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let locale = crate::language::current_locale();
    let tell = Tell {
        tx,
        waker: app.waker.clone(),
    };
    app.textures.running = Some(Running {
        stop: stop.clone(),
        rx,
        what,
    });
    app.textures.progress = None;
    app.textures.problem = None;
    if app.waker.is_some() {
        std::thread::Builder::new()
            .name("rimhub-textures".into())
            .spawn(move || {
                crate::language::install(Some(locale));
                job(&tell, &stop)
            })
            .map_err(|e| e.to_string())?;
        return Ok(crate::tr!("{}…", what.said()));
    }
    job(&tell, &stop);
    drop(tell);
    Ok(land(app).unwrap_or_default())
}

/// Lands what the job running sent; the sentence for the status bar once it ends.
fn land(app: &mut App) -> Option<String> {
    let running = app.textures.running.as_ref()?;
    let mut ended = None;
    let mut gone = false;
    loop {
        match running.rx.try_recv() {
            Ok(Heard::Progress(done, total)) => app.textures.progress = Some((done, total)),
            Ok(heard) => {
                ended = Some(heard);
                break;
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                gone = true;
                break;
            }
        }
    }
    let said = match ended {
        Some(Heard::Scanned(scan)) => landed_scan(app, *scan),
        Some(Heard::Worked(worked)) => landed_work(app, worked),
        Some(Heard::Progress(..)) => return None,
        None if gone => {
            app.textures.running = None;
            crate::language::tr("The textures job ended without an answer").to_string()
        }
        None => return None,
    };
    if std::mem::take(&mut app.textures.stale) && app.textures.running.is_none() {
        let _ = read(app);
    }
    Some(said)
}

/// Lands a reading, keeping what was picked on the same pair, texture and mod.
fn landed_scan(app: &mut App, scan: Scan) -> String {
    let t = &mut app.textures;
    t.running = None;
    t.progress = None;
    let was = t
        .chosen_pair()
        .map(|p| (p.earlier, p.later, t.chosen().map(|s| s.name.clone())));
    let was_replace = t.picked_replacement().map(|r| (r.uid, r.name.clone()));
    let (pairs, mods, stopped) = (scan.pairs.len(), scan.rows.len(), scan.stopped);
    t.scan = Some(scan);
    t.pair = None;
    t.texture = None;
    t.replace_picked = None;
    t.prepared = None;
    t.preparing = None;
    if let Some((earlier, later, texture)) = was
        && let Some(p) = t
            .pairs()
            .iter()
            .position(|p| p.earlier == earlier && p.later == later)
    {
        t.pair = Some(p);
        t.texture = texture
            .and_then(|name| t.pairs()[p].textures.iter().position(|s| s.name == name))
            .or(Some(0));
    }
    if t.pair.is_none() && !t.pairs().is_empty() {
        t.pair = Some(0);
        t.texture = Some(0);
    }
    if t.picked.is_some() && t.picked_row().is_none() {
        t.picked = None;
    }
    t.difference = None;
    relines(app);
    let visible = app.textures.shown_replaces();
    let picked = was_replace.and_then(|(uid, name)| {
        app.textures
            .replacements()
            .iter()
            .position(|r| r.uid == uid && r.name == name)
            .filter(|at| visible.contains(at))
    });
    app.textures.replace_picked = picked.or_else(|| visible.first().copied());
    want_difference(app);
    if app.textures.part == Part::Replaces {
        want_prepared(app);
    }
    let pairs_said = match pairs {
        0 => crate::language::tr("no textures shared by two active mods").to_string(),
        1 => crate::language::tr("1 pair of mods sharing textures").to_string(),
        n => crate::tr!("{} pairs of mods sharing textures", n),
    };
    let stop_said = if stopped {
        crate::language::tr(" (stopped early)")
    } else {
        ""
    };
    crate::tr_count!(
        mods,
        "Textures read: {}, {} mod with textures{}",
        "Textures read: {}, {} mods with textures{}",
        pairs_said,
        mods,
        stop_said
    )
}

fn landed_work(app: &mut App, worked: Worked) -> String {
    if let Some(record) = worked.record.clone() {
        app.hidden.ours = record;
    }
    if let Some((what, undo)) = worked.journal.clone().map(|j| *j) {
        app.history.note(JOURNAL, "image", what, undo);
    }
    if let Some(id) = worked.took_back {
        app.history.took_back(id);
    }
    let hidden = !worked.hidden.is_empty();
    {
        let t = &mut app.textures;
        t.running = None;
        t.progress = None;
        if worked.close_found {
            t.found = None;
        }
        if let Some(found) = worked.found {
            t.found = Some(found);
        }
        if hidden {
            apply_hidden(t, &worked.hidden);
            t.prepared = None;
        }
        if worked.rescan {
            t.stale = true;
        }
        if worked.problem {
            t.problem = Some(worked.said.clone());
        }
    }
    if hidden {
        after_hidden(app);
    }
    worked.said
}

/// Every pair's textures follow a file set aside or put back: one file can be in many pairs.
fn apply_hidden(t: &mut Textures, changed: &[(PathBuf, bool)]) {
    let changed: HashMap<&Path, bool> = changed.iter().map(|(p, h)| (p.as_path(), *h)).collect();
    let Some(scan) = &mut t.scan else { return };
    for pair in &mut scan.pairs {
        for shared in &mut pair.textures {
            if let Some(&h) = changed.get(shared.earlier.as_path()) {
                shared.earlier_hidden = h;
            }
            if let Some(&h) = changed.get(shared.later.as_path()) {
                shared.later_hidden = h;
            }
        }
    }
    for repl in &mut scan.replaces {
        if let Some(&h) = changed.get(repl.file.as_path()) {
            repl.hidden = h;
        }
    }
}

/// Textures set aside or put back elsewhere (the Details panel's Files tab): the conflicts
/// follow at once, from memory, rather than showing Used and Set aside as they were. A reading
/// under way could land what it saw before, so it's read again once it ends.
pub fn set_aside_changed(app: &mut App, changed: &[(PathBuf, bool)]) {
    if changed.is_empty() || app.textures.scan.is_none() {
        return;
    }
    if app.textures.is_running() {
        app.textures.stale = true;
    }
    apply_hidden(&mut app.textures, changed);
    after_hidden(app);
}

/// The same for made-up mods, whose textures have no files: `changed` holds paths inside mod
/// `uid` (`Textures/Things/Wall.png`), matched to the conflicts by the game's name for them.
pub fn made_up_set_aside_changed(app: &mut App, uid: u32, changed: &[(String, bool)]) {
    let Some(scan) = &mut app.textures.scan else {
        return;
    };
    if !scan.made_up || changed.is_empty() {
        return;
    }
    let named: HashMap<String, bool> = changed
        .iter()
        .filter_map(|(file, h)| Some((game_name(file)?, *h)))
        .collect();
    for pair in &mut scan.pairs {
        for shared in &mut pair.textures {
            let Some(&h) = named.get(&shared.name) else {
                continue;
            };
            if pair.earlier == uid {
                shared.earlier_hidden = h;
            }
            if pair.later == uid {
                shared.later_hidden = h;
            }
        }
    }
    for repl in &mut scan.replaces {
        if repl.uid == uid
            && let Some(&h) = named.get(&repl.name)
        {
            repl.hidden = h;
        }
    }
    after_hidden(app);
}

/// A texture's name as the game knows it: its path under `Textures`, lower case, without `.png`.
fn game_name(inside_mod: &str) -> Option<String> {
    let lower = inside_mod.replace('\\', "/").to_lowercase();
    let under = lower.split_once("textures/")?.1;
    Some(under.strip_suffix(".png")?.to_string())
}

fn after_hidden(app: &mut App) {
    app.textures.difference = None;
    app.textures.prepared = None;
    relines(app);
    want_difference(app);
    if app.textures.part == Part::Replaces {
        want_prepared(app);
    }
}

fn chosen_diff_key(t: &Textures, part: Part) -> Option<String> {
    match part {
        Part::Replaces => t.picked_replacement().map(Replaced::key),
        _ => t.chosen().map(Shared::key),
    }
}

/// Lands what the job running sent, a difference and the game's unpacked picture; true when
/// the screen changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if app.textures.running.is_some() {
        let was = app.textures.progress;
        if let Some(said) = land(app) {
            app.notice = said;
            changed = true;
        }
        changed |= app.textures.progress != was;
    }
    if let Some((key, rx)) = &app.textures.differing
        && let Ok(made) = rx.try_recv()
    {
        let key = key.clone();
        app.textures.differing = None;
        if chosen_diff_key(&app.textures, app.textures.part).as_deref() == Some(key.as_str()) {
            app.textures.difference = Some((key, made));
        }
        changed = true;
    }
    let landed_prepared = match &app.textures.preparing {
        Some((key, rx)) => match rx.try_recv() {
            Ok(result) => Some((key.clone(), result)),
            Err(TryRecvError::Disconnected) => Some((
                key.clone(),
                Err(
                    crate::language::tr("The texture stopped loading before it was ready")
                        .to_string(),
                ),
            )),
            Err(TryRecvError::Empty) => None,
        },
        None => None,
    };
    if let Some((key, result)) = landed_prepared {
        app.textures.preparing = None;
        app.textures.prepared = Some((key, result));
        changed = true;
        if app.textures.part == Part::Replaces {
            want_prepared(app);
        }
    }
    changed
}

/// Starts reading the textures if nothing is read or reading: when the screen shows.
pub fn wanted(app: &mut App) {
    if app.textures.files.is_none() && app.game.is_some() {
        app.textures.files = Files::default_dirs();
    }
    if app.textures.scan.is_none() && !app.textures.is_running() {
        let _ = read(app);
    }
}

/// Counts every mod's textures and finds the pairs that share some.
fn read(app: &mut App) -> Result<String, String> {
    busy(app)?;
    if app.game.is_none() {
        let scan = made_up_scan(app);
        return Ok(landed_scan(app, scan));
    }
    let input = input(app).ok_or(crate::language::tr(
        "RimHub's data folder wasn't found, so textures can't be read",
    ))?;
    start(app, Work::Reading, move |tell, stop| {
        let scan = scan(&input, tell, stop);
        tell.send(Heard::Scanned(Box::new(scan)));
    })
}

fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn packed_stamp(game: &Path) -> Vec<(PathBuf, Option<(SystemTime, u64)>)> {
    let mut stamp = Vec::new();
    let root = game.join("Assets.zip");
    stamp.push((root.clone(), file_stamp(&root)));
    let mut expansions: Vec<PathBuf> = std::fs::read_dir(game.join("Data"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    expansions.sort();
    for folder in expansions {
        let pack = folder.join("Assets.zip");
        stamp.push((pack.clone(), file_stamp(&pack)));
    }
    stamp
}

/// The game's packed textures, read again only when the pack files changed.
fn game_packed(input: &Input) -> BTreeMap<String, Packed> {
    let Some(game) = &input.game_dir else {
        return BTreeMap::new();
    };
    let stamp = packed_stamp(game);
    if let Ok(cache) = input.packed.lock()
        && cache.stamp == stamp
    {
        return cache.packed.clone();
    }
    let found = gametextures::packed(game);
    if let Ok(mut cache) = input.packed.lock() {
        cache.stamp = stamp;
        cache.packed = found.clone();
    }
    found
}

fn scan(input: &Input, tell: &Tell, stop: &AtomicBool) -> Scan {
    let manifest = input.files.manifest();
    let skip = input.files.skipped();
    let converts = input.engine().dds_loads_faster();
    let active = input.active_keys();
    let packed = match converts {
        true => BTreeMap::new(),
        false => game_packed(input),
    };
    let total = input.mods.len();
    let mut rows = Vec::new();
    let mut provided = Vec::new();
    let mut replaces = Vec::new();
    let mut stopped = false;
    for (at, m) in input.mods.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let sum = core::summarize(&m.folder, &manifest);
        if sum.textures > 0 {
            rows.push(DdsRow {
                uid: m.uid,
                name: m.name.clone(),
                active: m.active,
                workshop: m.workshop,
                key: m.key.clone(),
                sum,
                skipped: skip.contains(&m.key),
            });
        }
        if m.active {
            let files = conflicts::files_with_hidden(&input.loaded(m, &active));
            if !converts {
                for (name, (file, hidden)) in &files {
                    let Some(pack) = packed.get(name) else {
                        continue;
                    };
                    let on_disk = match hidden {
                        true => set_aside_name(file),
                        false => file.clone(),
                    };
                    let bytes = std::fs::metadata(&on_disk).map_or(0, |m| m.len());
                    let size = image::ImageReader::open(&on_disk)
                        .ok()
                        .and_then(|r| r.with_guessed_format().ok())
                        .and_then(|r| r.into_dimensions().ok());
                    replaces.push(Replaced {
                        uid: m.uid,
                        name: name.clone(),
                        file: file.clone(),
                        hidden: *hidden,
                        bytes,
                        size,
                        packed: Some(pack.clone()),
                        game_bytes: pack.entry.length,
                        game_size: None,
                    });
                }
            }
            if !files.is_empty() {
                provided.push((m.uid, files));
            }
        }
        if (at + 1) % PROGRESS_EVERY == 0 {
            tell.send(Heard::Progress(at + 1, total));
        }
    }
    in_order(&mut rows, converts);
    Scan {
        rows,
        pairs: pairs_of(&provided, true),
        replaces,
        converts,
        made_up: false,
        stopped,
    }
}

fn in_order(rows: &mut [DdsRow], converts: bool) {
    rows.sort_by_cached_key(|r| (!r.waits(converts), r.name.to_lowercase()));
}

type Provided = (u32, BTreeMap<String, (PathBuf, bool)>);

/// Every two mods that ship a texture of the same name, in load order (`provided` is).
fn pairs_of(provided: &[Provided], read_files: bool) -> Vec<Pair> {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (at, (_, files)) in provided.iter().enumerate() {
        for name in files.keys() {
            by_name.entry(name).or_default().push(at);
        }
    }
    let size = |path: &Path| -> (u64, Option<(u32, u32)>) {
        if !read_files {
            return (0, None);
        }
        let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
        let pixels = image::ImageReader::open(path)
            .ok()
            .and_then(|r| r.with_guessed_format().ok())
            .and_then(|r| r.into_dimensions().ok());
        (bytes, pixels)
    };
    let mut pairs: BTreeMap<(usize, usize), Vec<Shared>> = BTreeMap::new();
    for (name, who) in by_name.iter().filter(|(_, who)| who.len() > 1) {
        for (i, &a) in who.iter().enumerate() {
            for &b in &who[i + 1..] {
                let (one, other) = (&provided[a].1[*name], &provided[b].1[*name]);
                let mut shared = Shared {
                    name: name.to_string(),
                    earlier: one.0.clone(),
                    later: other.0.clone(),
                    earlier_hidden: one.1,
                    later_hidden: other.1,
                    earlier_bytes: 0,
                    later_bytes: 0,
                    earlier_size: None,
                    later_size: None,
                };
                (shared.earlier_bytes, shared.earlier_size) = size(&shared.on_disk(true));
                (shared.later_bytes, shared.later_size) = size(&shared.on_disk(false));
                pairs.entry((a, b)).or_default().push(shared);
            }
        }
    }
    pairs
        .into_iter()
        .map(|((a, b), mut textures)| {
            textures.sort_by(|x, y| x.name.cmp(&y.name));
            Pair {
                earlier: provided[a].0,
                later: provided[b].0,
                textures,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Conflicts: picking and keeping.

fn pick_pair(app: &mut App, first: &str, then: &str) -> Result<String, String> {
    let one = app
        .find(first)
        .ok_or_else(|| crate::tr!("no mod is named {}", format!("{first:?}")))?;
    let other = app
        .find(then)
        .ok_or_else(|| crate::tr!("no mod is named {}", format!("{then:?}")))?;
    let at = app
        .textures
        .pairs()
        .iter()
        .position(|p| (p.earlier, p.later) == (one, other) || (p.earlier, p.later) == (other, one))
        .ok_or_else(|| {
            let names = name_of(app);
            crate::tr!("{} and {} share no textures", names(one), names(other))
        })?;
    choose_pair(app, at);
    let pair = &app.textures.pairs()[at];
    let names = name_of(app);
    Ok(crate::tr_count!(
        pair.textures.len(),
        "{} and {}: {} texture both ship",
        "{} and {}: {} textures both ship",
        names(pair.earlier),
        names(pair.later),
        pair.textures.len()
    ))
}

fn choose_pair(app: &mut App, at: usize) {
    let t = &mut app.textures;
    if t.pair != Some(at) {
        t.pair = Some(at);
        t.texture = None;
    }
    relines(app);
    let first = {
        let names = name_of(app);
        app.textures.shown_textures(&names).first().copied()
    };
    if app.textures.texture.is_none() {
        app.textures.texture = first;
    }
    app.textures.difference = None;
    app.textures.reveal = true;
    want_difference(app);
}

fn select_texture(app: &mut App, name: &str) -> Result<String, String> {
    let pair = app
        .textures
        .chosen_pair()
        .ok_or(crate::language::tr("Pick a pair of mods first"))?;
    let wanted = name.trim().to_lowercase();
    let wanted = wanted.strip_suffix(".png").unwrap_or(&wanted);
    let at = pair
        .textures
        .iter()
        .position(|t| t.name == wanted)
        .or_else(|| pair.textures.iter().position(|t| t.file() == wanted))
        .ok_or_else(|| crate::tr!("these two mods don't both ship {}", format!("{name:?}")))?;
    app.textures.texture = Some(at);
    app.textures.difference = None;
    app.textures.reveal = true;
    want_difference(app);
    Ok(texture_said(app))
}

/// "Things/Item/Steel: Mod B's is used" and so on.
fn texture_said(app: &App) -> String {
    let (Some(pair), Some(t)) = (app.textures.chosen_pair(), app.textures.chosen()) else {
        return String::new();
    };
    let names = name_of(app);
    let (user, chosen) = match t.keeps_earlier() {
        true => (names(pair.earlier), ", chosen"),
        false if t.chosen() => (names(pair.later), ", chosen"),
        false => (names(pair.later), ""),
    };
    crate::tr!(
        "{}: {}'s is used{}",
        t.name,
        user,
        crate::language::tr(chosen)
    )
}

/// The next (`by` 1) or previous texture, into the next or previous pair at either end.
fn step(app: &mut App, by: isize) -> Result<String, String> {
    if app.textures.pairs().is_empty() {
        return Err(crate::language::tr("No two active mods share a texture").into());
    }
    let order: Vec<(usize, usize)> = {
        let names = name_of(app);
        let t = &app.textures;
        let filter = t.filter_text();
        let filter = filter.as_str();
        t.pairs()
            .iter()
            .enumerate()
            .flat_map(|(p, pair)| {
                let names_match = !filter.is_empty()
                    && (names(pair.earlier).to_lowercase().contains(filter)
                        || names(pair.later).to_lowercase().contains(filter));
                (0..pair.textures.len())
                    .filter(move |&i| t.passes(&pair.textures[i], names_match, filter))
                    .map(move |i| (p, i))
            })
            .collect()
    };
    if order.is_empty() {
        return Err(crate::language::tr("No texture shows under the filter").into());
    }
    let now = match (app.textures.pair, app.textures.texture) {
        (Some(p), Some(i)) => order.iter().position(|&x| x == (p, i)),
        _ => None,
    };
    let to = match now {
        Some(at) => (at as isize + by).clamp(0, order.len() as isize - 1) as usize,
        None => 0,
    };
    let (p, i) = order[to];
    app.textures.pair = Some(p);
    app.textures.texture = Some(i);
    relines(app);
    app.textures.difference = None;
    app.textures.reveal = true;
    want_difference(app);
    Ok(texture_said(app))
}

fn replaced_said(app: &App) -> String {
    let Some(repl) = app.textures.picked_replacement() else {
        return String::new();
    };
    let names = name_of(app);
    match app.textures.replacement_winner(&repl.name) {
        None => crate::tr!("{}: the game's texture is used", repl.name),
        Some(winner) => crate::tr!("{}: {}'s is used", repl.name, names(winner.uid)),
    }
}

fn pick_replacement_at(app: &mut App, at: usize) {
    app.textures.replace_picked = Some(at);
    app.textures.difference = None;
    app.textures.prepared = None;
    app.textures.reveal = true;
    want_difference(app);
    if app.textures.part == Part::Replaces {
        want_prepared(app);
    }
}

fn select_replacement(
    app: &mut App,
    texture: &str,
    mod_name: Option<&str>,
) -> Result<String, String> {
    let uid = match mod_name {
        Some(name) => Some(
            app.find(name)
                .ok_or_else(|| crate::tr!("no mod is named {}", format!("{name:?}")))?,
        ),
        None => None,
    };
    let wanted = texture.trim().to_lowercase();
    let wanted = wanted.strip_suffix(".png").unwrap_or(&wanted);
    let at = app
        .textures
        .replacements()
        .iter()
        .position(|r| {
            (uid.is_none() || Some(r.uid) == uid) && (r.name == wanted || r.file() == wanted)
        })
        .ok_or_else(|| {
            crate::tr!(
                "No active mod replaces the game's texture {}",
                format!("{texture:?}")
            )
        })?;
    pick_replacement_at(app, at);
    Ok(replaced_said(app))
}

fn step_replaced(app: &mut App, by: isize) -> Result<String, String> {
    let order = app.textures.shown_replaces();
    if order.is_empty() {
        return Err(crate::language::tr("No replaced texture shows under the filter").into());
    }
    let now = app
        .textures
        .replace_picked
        .and_then(|at| order.iter().position(|&x| x == at));
    let to = match now {
        Some(at) => (at as isize + by).clamp(0, order.len() as isize - 1) as usize,
        None => 0,
    };
    pick_replacement_at(app, order[to]);
    Ok(replaced_said(app))
}

fn ensure_replacement_shown(app: &mut App) {
    let visible = app.textures.shown_replaces();
    let stays = app
        .textures
        .replace_picked
        .is_some_and(|at| visible.contains(&at));
    if stays {
        return;
    }
    app.textures.replace_picked = visible.first().copied();
    app.textures.difference = None;
    app.textures.prepared = None;
    want_difference(app);
    if app.textures.part == Part::Replaces {
        want_prepared(app);
    }
}

fn fold_replacement(app: &mut App, mod_name: &str, folder: &str) -> Result<String, String> {
    let uid = app
        .find(mod_name)
        .ok_or_else(|| crate::tr!("no mod is named {}", format!("{mod_name:?}")))?;
    let known = app
        .textures
        .replacements()
        .iter()
        .any(|r| r.uid == uid && folders_of(&r.name).any(|path| path == folder));
    if !known {
        return Err(crate::tr!(
            "No such folder in this mod's replaced textures: {}",
            folder
        ));
    }
    let key = format!("{uid}|{folder}");
    let closed = match app.textures.filter_text().is_empty() {
        true => &mut app.textures.replace_closed,
        false => &mut app.textures.replace_closed_found,
    };
    let open = closed.remove(&key);
    if !open {
        closed.insert(key);
    }
    relines(app);
    ensure_replacement_shown(app);
    Ok(folder.to_string())
}

/// Keeps the game's texture (setting every active mod's copy of that name aside) or keeps the
/// mod's (putting its file back).
fn keep_replacement(app: &mut App, from: Keep, all: bool) -> Result<String, String> {
    let picked = app
        .textures
        .picked_replacement()
        .cloned()
        .ok_or(crate::language::tr("Pick a texture first"))?;
    let game_wins = from == Keep::Earlier;
    let mod_name = name_of(app)(picked.uid);

    let mut skipped: Vec<String> = Vec::new();
    let targets: Vec<Replaced> = match (from, all) {
        (Keep::Earlier, true) => {
            let wanted: HashSet<&str> = app
                .textures
                .replacements()
                .iter()
                .filter(|r| r.uid == picked.uid)
                .map(|r| r.name.as_str())
                .collect();
            app.textures
                .replacements()
                .iter()
                .filter(|r| wanted.contains(r.name.as_str()))
                .cloned()
                .collect()
        }
        (Keep::Earlier, false) => app
            .textures
            .replacements()
            .iter()
            .filter(|r| r.name == picked.name)
            .cloned()
            .collect(),
        (Keep::Later, false) => {
            if let Some(why) = app.textures.kept_instead(&picked, &name_of(app)) {
                return Err(crate::tr!("Nothing changed: {}", why));
            }
            vec![picked.clone()]
        }
        (Keep::Later, true) => {
            let mut kept = Vec::new();
            for repl in app
                .textures
                .replacements()
                .iter()
                .filter(|r| r.uid == picked.uid)
            {
                match app.textures.kept_instead(repl, &name_of(app)) {
                    Some(why) => skipped.push(why),
                    None => kept.push(repl.clone()),
                }
            }
            if kept.is_empty() && !skipped.is_empty() {
                return Err(crate::tr!("Nothing changed: {}", skipped.join(", ")));
            }
            kept
        }
    };
    let own_changed = targets
        .iter()
        .filter(|r| r.uid == picked.uid && r.hidden != game_wins)
        .count();
    let any_changed = targets.iter().any(|r| r.hidden != game_wins);
    let others_changed = targets
        .iter()
        .filter(|r| r.uid != picked.uid && r.hidden != game_wins)
        .count();
    let said = match (from, all) {
        (Keep::Earlier, true) if own_changed > 0 => {
            let own = crate::tr_n!(
                own_changed,
                "Set aside {} texture of {}: the game's is used (Keep the mod's to put it back)",
                "Set aside {} textures of {}: the game's are used (Keep the mod's to put them back)",
                mod_name
            );
            match others_changed {
                0 => own,
                n => format!(
                    "{own}. {}",
                    crate::tr_n!(
                        n,
                        "{} copy from another mod was set aside too",
                        "{} copies from other mods were set aside too"
                    )
                ),
            }
        }
        (Keep::Earlier, true) if any_changed => crate::tr!(
            "Set aside the other mods' copies of {}'s textures: the game's are used (Keep the mod's to put them back)",
            mod_name
        ),
        (Keep::Earlier, true) => crate::tr!(
            "{}'s textures are already set aside: the game's are used",
            mod_name
        ),
        (Keep::Later, true) if skipped.is_empty() => {
            crate::tr!(
                "{}'s textures are used, as the game does by itself",
                mod_name
            )
        }
        (Keep::Later, true) => {
            crate::tr!(
                "{}'s textures are used, except {}",
                mod_name,
                skipped.join(", ")
            )
        }
        (Keep::Earlier, false) => crate::tr!(
            "{}: the game's texture is used; {}'s is set aside",
            picked.name,
            mod_name
        ),
        (Keep::Later, false) => crate::tr!("{}: {}'s is used", picked.name, mod_name),
    };
    let Some(files) = app
        .textures
        .files
        .clone()
        .filter(|_| !app.textures.made_up())
    else {
        // Made-up replacements: set aside in memory.
        let mut changes = Vec::new();
        if let Some(scan) = app.textures.scan.as_mut() {
            for repl in &mut scan.replaces {
                if !targets
                    .iter()
                    .any(|t| t.uid == repl.uid && t.name == repl.name)
                {
                    continue;
                }
                let was = repl.hidden;
                repl.hidden = game_wins;
                if was != game_wins {
                    changes.push(MadeUpReplaced {
                        uid: repl.uid,
                        name: repl.name.clone(),
                        was,
                        now: game_wins,
                    });
                }
            }
        }
        if !changes.is_empty() {
            let undo = serde_json::json!({ "made_up_replaced": {
                "changes": changes,
            }});
            app.history.note(JOURNAL, "image", said.clone(), undo);
        }
        app.textures.difference = None;
        app.textures.prepared = None;
        relines(app);
        want_difference(app);
        want_prepared(app);
        return Ok(said);
    };
    start(app, Work::Keeping, move |tell, _| {
        tell.send(Heard::Worked(kept_replaced(
            &files, &targets, game_wins, said,
        )));
    })
}

/// Hides or puts back each picked mod file, in the same record and journal as Conflicts.
fn kept_replaced(files: &Files, chosen: &[Replaced], game_wins: bool, said: String) -> Worked {
    let mut record = files.hidden();
    let was: Vec<(PathBuf, bool)> = chosen
        .iter()
        .map(|repl| (repl.file.clone(), recorded(&record, &repl.file)))
        .collect();
    let mut hidden = Vec::new();
    let done = chosen.iter().try_for_each(|repl| {
        record.unhide(&repl.file)?;
        if game_wins {
            record.hide(&repl.file)?;
        }
        hidden.push((repl.file.clone(), game_wins));
        Ok::<(), rimstack_core::base::error::Error>(())
    });
    let written = std::fs::create_dir_all(&files.own)
        .map_err(|e| e.to_string())
        .and_then(|_| {
            record
                .write(&files.hidden_file())
                .map_err(|e| e.to_string())
        });
    let written_ok = written.is_ok();
    let problem = done.is_err() || !written_ok;
    let told = match (done, written) {
        (Ok(()), Ok(())) => said.clone(),
        (Err(e), _) => crate::tr!("Not every texture was kept: {}", e),
        (_, Err(e)) => crate::tr!("Not recorded, so it can't be put back from here: {}", e),
    };
    let journal = written_ok.then(|| {
        let now: HashMap<&Path, bool> = hidden.iter().map(|(p, h)| (p.as_path(), *h)).collect();
        let mut seen = HashSet::new();
        let changed: Vec<(PathBuf, bool)> = was
            .iter()
            .filter_map(|(png, before)| {
                let &after = now.get(png.as_path())?;
                (after != *before && seen.insert(png.clone())).then(|| (png.clone(), after))
            })
            .collect();
        journalled(&changed)
    });
    let journal = journal.flatten().map(|undo| Box::new((said.clone(), undo)));
    let record = written_ok.then_some(record);
    Worked {
        said: told,
        problem,
        hidden,
        record,
        journal,
        ..Worked::default()
    }
}

/// Takes the picked texture (or every texture of the pair) from one side.
fn keep(app: &mut App, from: Keep, all: bool) -> Result<String, String> {
    busy(app)?;
    // Details' Files tab writes the same set-aside record from its own thread: one at a time.
    if app.hidden.busy() {
        return Err(crate::language::tr("Wait for the texture being set aside or put back").into());
    }
    if app.textures.part == Part::Replaces {
        return keep_replacement(app, from, all);
    }
    let pair = app
        .textures
        .chosen_pair()
        .cloned()
        .ok_or(crate::language::tr("Pick a pair of mods first"))?;
    let chosen: Vec<Shared> = match all {
        true => pair.textures.clone(),
        false => vec![
            app.textures
                .chosen()
                .cloned()
                .ok_or(crate::language::tr("Pick a texture first"))?,
        ],
    };
    let (earlier, later) = {
        let names = name_of(app);
        (names(pair.earlier), names(pair.later))
    };
    let n = chosen.len();
    let said = match (from, all) {
        (Keep::Earlier, true) => crate::tr_n!(
            n,
            "Set aside {} texture of {}: {}'s is used (keep {}'s to put it back)",
            "Set aside {} textures of {}: {}'s are used (keep {}'s to put them back)",
            later,
            earlier,
            later
        ),
        (Keep::Later, true) => {
            crate::tr!("{}'s textures are used, as the game does by itself", later)
        }
        (Keep::Earlier, false) => crate::tr!(
            "{}: {}'s is used; {}'s is set aside",
            chosen[0].name,
            earlier,
            later
        ),
        (Keep::Later, false) => crate::tr!("{}: {}'s is used", chosen[0].name, later),
    };
    let earlier_wins = from == Keep::Earlier;
    let Some(files) = app
        .textures
        .files
        .clone()
        .filter(|_| !app.textures.made_up())
    else {
        // Made-up textures: set aside in memory.
        let t = &mut app.textures;
        let mut changed = Vec::new();
        if let Some(p) = t.pair
            && let Some(scan) = &mut t.scan
        {
            for shared in &mut scan.pairs[p].textures {
                if chosen.iter().any(|c| c.name == shared.name) {
                    let was = (shared.earlier_hidden, shared.later_hidden);
                    shared.earlier_hidden = false;
                    shared.later_hidden = earlier_wins;
                    let now = (shared.earlier_hidden, shared.later_hidden);
                    if was != now {
                        changed.push(MadeUpChange {
                            name: shared.name.clone(),
                            was,
                            now,
                        });
                    }
                }
            }
        }
        if !changed.is_empty() {
            let undo = serde_json::json!({ "made_up": {
                "earlier": pair.earlier, "later": pair.later, "textures": changed,
            }});
            app.history.note(JOURNAL, "image", said.clone(), undo);
        }
        let t = &mut app.textures;
        t.difference = None;
        relines(app);
        want_difference(app);
        return Ok(said);
    };
    start(app, Work::Keeping, move |tell, _| {
        tell.send(Heard::Worked(kept(&files, &chosen, earlier_wins, said)));
    })
}

/// RimStack's `keep_textures`: both put back, then the later one set aside to keep the earlier.
fn kept(files: &Files, chosen: &[Shared], earlier_wins: bool, said: String) -> Worked {
    let mut record = files.hidden();
    // Set aside or not before, as recorded: the journal keeps only what really changed.
    let was: Vec<(PathBuf, bool)> = chosen
        .iter()
        .flat_map(|s| [&s.earlier, &s.later])
        .map(|png| (png.clone(), recorded(&record, png)))
        .collect();
    let mut hidden = Vec::new();
    let done = chosen.iter().try_for_each(|shared| {
        record.unhide(&shared.earlier)?;
        hidden.push((shared.earlier.clone(), false));
        record.unhide(&shared.later)?;
        hidden.push((shared.later.clone(), false));
        if earlier_wins {
            record.hide(&shared.later)?;
            hidden.push((shared.later.clone(), true));
        }
        Ok::<(), rimstack_core::base::error::Error>(())
    });
    let written = std::fs::create_dir_all(&files.own)
        .map_err(|e| e.to_string())
        .and_then(|_| {
            record
                .write(&files.hidden_file())
                .map_err(|e| e.to_string())
        });
    let written_ok = written.is_ok();
    let problem = done.is_err() || !written_ok;
    let told = match (done, written) {
        (Ok(()), Ok(())) => said.clone(),
        (Err(e), _) => crate::tr!("Not every texture was kept: {}", e),
        (_, Err(e)) => crate::tr!("Not recorded, so it can't be put back from here: {}", e),
    };
    // Only a change recorded can be taken back from the journal.
    let journal = written_ok.then(|| {
        let now: HashMap<&Path, bool> = hidden.iter().map(|(p, h)| (p.as_path(), *h)).collect();
        let mut seen = HashSet::new();
        let changed: Vec<(PathBuf, bool)> = was
            .iter()
            .filter_map(|(png, before)| {
                let &after = now.get(png.as_path())?;
                (after != *before && seen.insert(png.clone())).then(|| (png.clone(), after))
            })
            .collect();
        journalled(&changed)
    });
    let journal = journal.flatten().map(|undo| Box::new((said.clone(), undo)));
    let record = written_ok.then_some(record);
    Worked {
        said: told,
        problem,
        hidden,
        record,
        journal,
        ..Worked::default()
    }
}

// ---------------------------------------------------------------------------------------------
// The journal: texture changes RimHub made, and taking them back.

/// The journal's kind for a texture RimHub set aside or put back.
pub const JOURNAL: &str = "textures";

/// A texture file RimHub set aside (`set_aside`) or put back, as the journal keeps it: its
/// `.png` under its own name, and the size of the file the change left, to see it's untouched.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Changed {
    png: PathBuf,
    set_aside: bool,
    bytes: u64,
}

/// What takes back these files set aside (`true`) or put back, for the journal. A file that
/// isn't on disk as the change says (Steam had restored it, say) is left out. Reads the disk.
pub fn journalled(changed: &[(PathBuf, bool)]) -> Option<serde_json::Value> {
    let files: Vec<Changed> = changed
        .iter()
        .filter_map(|(png, set_aside)| {
            let (mut left, mut gone) = (set_aside_name(png), png.clone());
            if !set_aside {
                std::mem::swap(&mut left, &mut gone);
            }
            let bytes = std::fs::metadata(left).ok()?.len();
            (!gone.exists()).then(|| Changed {
                png: png.clone(),
                set_aside: *set_aside,
                bytes,
            })
        })
        .collect();
    (!files.is_empty()).then(|| serde_json::json!({ "files": files }))
}

/// The same for a made-up mod's files, kept in memory: `changed` holds paths inside mod `uid`.
pub fn made_up_journalled(uid: u32, changed: &[(String, bool)]) -> serde_json::Value {
    let files: Vec<Changed> = changed
        .iter()
        .map(|(file, set_aside)| Changed {
            png: PathBuf::from(file),
            set_aside: *set_aside,
            bytes: 0,
        })
        .collect();
    serde_json::json!({ "made_up_files": { "uid": uid, "files": files } })
}

fn take_back_made_up_files(
    app: &mut App,
    entry: &crate::history::Entry,
    made_up: &serde_json::Value,
) -> Option<Result<String, String>> {
    let uid = made_up.get("uid")?.as_u64()? as u32;
    let changed: Vec<Changed> = serde_json::from_value(made_up.get("files")?.clone()).ok()?;
    let name = |c: &Changed| c.png.to_string_lossy().into_owned();
    let mut aside = app.hidden.made_up.get(&uid).cloned().unwrap_or_default();
    if changed
        .iter()
        .any(|c| aside.contains(&name(c)) != c.set_aside)
    {
        return Some(Err(crate::language::tr(
            "These textures changed since, so the change isn't taken back",
        )
        .into()));
    }
    for c in &changed {
        match c.set_aside {
            true => aside.remove(&name(c)),
            false => aside.insert(name(c)),
        };
    }
    match aside.is_empty() {
        true => app.hidden.made_up.remove(&uid),
        false => app.hidden.made_up.insert(uid, aside),
    };
    let back: Vec<(String, bool)> = changed.iter().map(|c| (name(c), !c.set_aside)).collect();
    made_up_set_aside_changed(app, uid, &back);
    app.history.took_back(entry.id);
    Some(Ok(crate::tr!("Took back: {}", entry.what)))
}

/// A made-up texture's change: whether the earlier and the later mod's were set aside before and
/// after it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct MadeUpChange {
    name: String,
    was: (bool, bool),
    now: (bool, bool),
}

/// A made-up replacement's change: whether the mod's file was set aside before and after.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct MadeUpReplaced {
    uid: u32,
    name: String,
    was: bool,
    now: bool,
}

fn set_aside_name(png: &Path) -> PathBuf {
    let mut name = png.as_os_str().to_os_string();
    name.push(hidden::SUFFIX);
    PathBuf::from(name)
}

/// RimHub's record says `png` is set aside.
fn recorded(record: &Hidden, png: &Path) -> bool {
    png.parent()
        .is_some_and(|folder| record.in_mod(folder).contains(&png))
}

/// Takes back a texture change from the journal: only one RimHub made and recorded, and only
/// while the files are as it left them.
pub fn take_back(app: &mut App, entry: &crate::history::Entry) -> Result<String, String> {
    let unreadable = || crate::language::tr("This change can't be read, so it can't be taken back");
    if let Some(made_up) = entry.undo.get("made_up") {
        return take_back_made_up(app, entry, made_up)
            .unwrap_or_else(|| Err(unreadable().to_string()));
    }
    if let Some(made_up) = entry.undo.get("made_up_replaced") {
        return take_back_made_up_replaced(app, entry, made_up)
            .unwrap_or_else(|| Err(unreadable().to_string()));
    }
    if let Some(made_up) = entry.undo.get("made_up_files") {
        return take_back_made_up_files(app, entry, made_up)
            .unwrap_or_else(|| Err(unreadable().to_string()));
    }
    let changed: Vec<Changed> = entry
        .undo
        .get("files")
        .cloned()
        .and_then(|files| serde_json::from_value(files).ok())
        .filter(|files: &Vec<Changed>| !files.is_empty())
        .ok_or_else(unreadable)?;
    busy(app)?;
    if app.hidden.busy() {
        return Err(crate::language::tr("Wait for the texture being set aside or put back").into());
    }
    // A change made from Details can be taken back before the Textures screen was ever opened.
    if app.textures.files.is_none() && app.game.is_some() {
        app.textures.files = Files::default_dirs();
    }
    let files = app
        .textures
        .files
        .clone()
        .filter(|_| app.game.is_some())
        .ok_or(crate::language::tr(
            "Texture changes are taken back only for the installed game",
        ))?;
    let (id, what) = (entry.id, entry.what.clone());
    start(app, Work::TakingBack, move |tell, _| {
        tell.send(Heard::Worked(taken_back(&files, &changed, id, &what)));
    })
}

/// Checks every file is as the change left it, then reverses each: all or nothing is checked,
/// and only RimHub's own record is read and written.
fn taken_back(files: &Files, changed: &[Changed], id: u64, what: &str) -> Worked {
    let mut record = Hidden::read(&files.hidden_file());
    let as_left = |c: &Changed| {
        let aside = set_aside_name(&c.png);
        let size = |p: &Path| {
            std::fs::metadata(p)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len())
        };
        match c.set_aside {
            true => !c.png.exists() && size(&aside) == Some(c.bytes) && recorded(&record, &c.png),
            false => !aside.exists() && size(&c.png) == Some(c.bytes) && !recorded(&record, &c.png),
        }
    };
    if let Some(moved) = changed.iter().find(|c| !as_left(c)) {
        return Worked {
            said: crate::tr!(
                "{} isn't as RimHub left it, so the change isn't taken back",
                moved.png.display()
            ),
            problem: true,
            rescan: true,
            ..Worked::default()
        };
    }
    let mut hidden = Vec::new();
    let done = changed.iter().try_for_each(|c| {
        match c.set_aside {
            true => record.unhide(&c.png)?,
            false => {
                record.hide(&c.png)?;
            }
        }
        hidden.push((c.png.clone(), !c.set_aside));
        Ok::<(), rimstack_core::base::error::Error>(())
    });
    let written = record.write(&files.hidden_file());
    match (done, written) {
        (Ok(()), Ok(())) => Worked {
            said: crate::tr!("Took back: {}", what),
            hidden,
            record: Some(record),
            took_back: Some(id),
            ..Worked::default()
        },
        (Err(e), _) | (_, Err(e)) => Worked {
            said: crate::tr!("Not every texture was put as it was: {}", e),
            problem: true,
            hidden,
            rescan: true,
            ..Worked::default()
        },
    }
}

/// Made-up textures live in memory: taken back there, while they're as the change left them.
fn take_back_made_up(
    app: &mut App,
    entry: &crate::history::Entry,
    made_up: &serde_json::Value,
) -> Option<Result<String, String>> {
    let earlier = made_up.get("earlier")?.as_u64()? as u32;
    let later = made_up.get("later")?.as_u64()? as u32;
    let changed: Vec<MadeUpChange> =
        serde_json::from_value(made_up.get("textures")?.clone()).ok()?;
    if let Err(busy) = busy(app) {
        return Some(Err(busy));
    }
    if app.textures.scan.is_none() {
        let _ = read(app);
    }
    let scan = app.textures.scan.as_mut()?;
    let Some(pair) = scan
        .pairs
        .iter_mut()
        .find(|p| p.earlier == earlier && p.later == later)
    else {
        return Some(Err(crate::language::tr(
            "These two mods no longer share these textures, so the change isn't taken back",
        )
        .into()));
    };
    let as_left = changed.iter().all(|c| {
        pair.textures
            .iter()
            .any(|t| t.name == c.name && (t.earlier_hidden, t.later_hidden) == c.now)
    });
    if !as_left {
        return Some(Err(crate::language::tr(
            "These textures changed since, so the change isn't taken back",
        )
        .into()));
    }
    for t in &mut pair.textures {
        if let Some(c) = changed.iter().find(|c| c.name == t.name) {
            (t.earlier_hidden, t.later_hidden) = c.was;
        }
    }
    app.history.took_back(entry.id);
    after_hidden(app);
    Some(Ok(crate::tr!("Took back: {}", entry.what)))
}

/// A faint texture peaks lower than this: 3% of the game's textures do, and raising one that
/// does not hardly shows.
const FAINT: u8 = 191;
/// The made-up game's place in the pictures cache.
const GAME_UID: u32 = u32::MAX;
/// The made-up replacement drawn faint so scenes show the Boost opacity toggle.
const MADE_UP_FAINT: &str = "terrain/surfaces/carpet";

fn made_up_faint(repl: &Replaced) -> bool {
    repl.name == MADE_UP_FAINT
}

fn read_picture(path: &Path) -> Result<RgbaImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    image::load_from_memory(&bytes)
        .map(|p| p.to_rgba8())
        .map_err(|e| crate::tr!("{} can't be read: {}", path.display(), e))
}

/// How many unpacked game and raised texture pictures stay in `<data>/RimHub/cache`, and how
/// many bytes in total. A texture picture is usually a few hundred KB, so these keep a generous
/// handful of recent ones (about 200 MB at most) without letting the cache grow without bound.
const CACHE_FILES: usize = 500;
const CACHE_BYTES: u64 = 200 * 1024 * 1024;

fn unpacked_file(cache: &Path, packed: &Packed) -> PathBuf {
    let written = std::fs::metadata(&packed.pack).and_then(|m| m.modified());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&packed.pack, &packed.entry.name, written.ok()).hash(&mut hasher);
    cache.join(format!("game-texture-{:016x}.png", hasher.finish()))
}

/// Where the raised copy of a texture goes. The key is the mod's own file path, not its
/// set-aside name, plus the mtime and size of the file read, so setting it aside and putting it
/// back reuses the same copy.
fn raised_file(cache: &Path, key: &Path, read: &Path) -> PathBuf {
    let stamp = std::fs::metadata(read)
        .ok()
        .map(|m| (m.modified().ok(), m.len()));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (key, stamp).hash(&mut hasher);
    cache.join(format!("raised-texture-{:016x}.png", hasher.finish()))
}

fn measure_opacity(file: &Path, key: &Path, cache: &Path) -> Result<Faint, String> {
    let to = raised_file(cache, key, file);
    let peak = opacity::read(file, FAINT, &to).map_err(|e| e.to_string())?;
    let percent = ((f32::from(peak) / 2.55).round() as u8).max(peak.min(1));
    Ok(Faint {
        peak: percent,
        raised: (1..FAINT).contains(&peak).then_some(to),
    })
}

/// Removes the oldest `game-texture-*` and `raised-texture-*` files in `cache` while it holds
/// more than `CACHE_FILES` files or `CACHE_BYTES` bytes. Files in `keep` are never removed.
fn prune_cache(cache: &Path, keep: &[&Path]) {
    let Ok(read) = std::fs::read_dir(cache) else {
        return;
    };
    let mut entries: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !(name.starts_with("game-texture-") || name.starts_with("raised-texture-")) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let written = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        entries.push((written, meta.len(), entry.path()));
    }
    let mut files = entries.len();
    let mut bytes: u64 = entries.iter().map(|(_, len, _)| *len).sum();
    if files <= CACHE_FILES && bytes <= CACHE_BYTES {
        return;
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
    for (_, len, path) in entries {
        if files <= CACHE_FILES && bytes <= CACHE_BYTES {
            break;
        }
        if keep.iter().any(|k| *k == path) {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            files -= 1;
            bytes = bytes.saturating_sub(len);
        }
    }
}

fn prepare_replacement(files: &Files, repl: &Replaced) -> Result<Prepared, String> {
    let cache = files.own.join("cache");
    let packed = repl
        .packed
        .as_ref()
        .ok_or_else(|| crate::language::tr("The game's texture isn't packed").to_string())?;
    let game_file = unpacked_file(&cache, packed);
    if !game_file.is_file() {
        let picture = gametextures::picture(packed).map_err(|e| e.to_string())?;
        let mut png = std::io::Cursor::new(Vec::new());
        picture
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| format!("{}: {e}", packed.entry.name))?;
        atomic_file::write(&game_file, png.into_inner()).map_err(|e| e.to_string())?;
    }
    let game_size = image::ImageReader::open(&game_file)
        .ok()
        .and_then(|r| r.with_guessed_format().ok())
        .and_then(|r| r.into_dimensions().ok());
    let game_opacity = measure_opacity(&game_file, &game_file, &cache)?;
    let mod_opacity = measure_opacity(&repl.on_disk(), &repl.file, &cache)?;
    let mut keep = vec![game_file.as_path()];
    if let Some(path) = game_opacity.raised.as_deref() {
        keep.push(path);
    }
    if let Some(path) = mod_opacity.raised.as_deref() {
        keep.push(path);
    }
    prune_cache(&cache, &keep);
    Ok(Prepared {
        game_file: Some(game_file),
        game_size,
        game_opacity: Some(game_opacity),
        mod_opacity: Some(mod_opacity),
    })
}

fn made_up_prepared(repl: &Replaced) -> Prepared {
    let faint = made_up_faint(repl);
    Prepared {
        game_file: None,
        game_size: repl.game_size,
        game_opacity: Some(Faint {
            peak: 100,
            raised: None,
        }),
        mod_opacity: Some(Faint {
            peak: match faint {
                true => 24,
                false => 100,
            },
            raised: faint.then(PathBuf::new),
        }),
    }
}

/// Unpacks the picked replacement's game picture and measures both sides' opacity when the
/// screen needs them, off the window's thread with a window and in place without.
fn want_prepared(app: &mut App) {
    let Some(repl) = app.textures.picked_replacement().cloned() else {
        return;
    };
    if app.textures.part != Part::Replaces {
        return;
    }
    let key = repl.key();
    if app
        .textures
        .prepared
        .as_ref()
        .is_some_and(|(k, _)| *k == key)
        || app
            .textures
            .preparing
            .as_ref()
            .is_some_and(|(k, _)| *k == key)
    {
        return;
    }
    if app.textures.made_up() {
        app.textures.prepared = Some((key, Ok(made_up_prepared(&repl))));
        return;
    }
    let Some(files) = app.textures.files.clone() else {
        return;
    };
    match &app.waker {
        Some(waker) => {
            if app.textures.preparing.is_some() {
                return;
            }
            let (tx, rx) = channel();
            let waker = waker.clone();
            let locale = crate::language::current_locale();
            app.textures.preparing = Some((key, rx));
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                let _ = tx.send(prepare_replacement(&files, &repl));
                waker();
            });
        }
        None => {
            let made = prepare_replacement(&files, &repl);
            app.textures.prepared = Some((key, made));
        }
    }
}

fn spawn_diff(
    app: &mut App,
    key: String,
    make: impl FnOnce() -> Result<Diff, String> + Send + 'static,
) {
    match &app.waker {
        Some(waker) => {
            let (tx, rx) = channel();
            let waker = waker.clone();
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                let _ = tx.send(make());
                waker();
            });
            app.textures.differing = Some((key, rx));
        }
        None => app.textures.difference = Some((key, make())),
    }
}

/// Made-up replacements live in memory: taken back there, while they're as the change left them.
fn take_back_made_up_replaced(
    app: &mut App,
    entry: &crate::history::Entry,
    made_up: &serde_json::Value,
) -> Option<Result<String, String>> {
    let changes: Vec<MadeUpReplaced> =
        serde_json::from_value(made_up.get("changes")?.clone()).ok()?;
    if changes.is_empty() {
        return None;
    }
    if let Err(busy) = busy(app) {
        return Some(Err(busy));
    }
    if app.textures.scan.is_none() {
        let _ = read(app);
    }
    {
        let scan = app.textures.scan.as_mut()?;
        let as_left = changes.iter().all(|c| {
            scan.replaces
                .iter()
                .any(|r| r.uid == c.uid && r.name == c.name && r.hidden == c.now)
        });
        if !as_left {
            return Some(Err(crate::language::tr(
                "These textures changed since, so the change isn't taken back",
            )
            .into()));
        }
        for repl in &mut scan.replaces {
            if let Some(c) = changes
                .iter()
                .find(|c| c.uid == repl.uid && c.name == repl.name)
            {
                repl.hidden = c.was;
            }
        }
    }
    app.history.took_back(entry.id);
    after_hidden(app);
    Some(Ok(crate::tr!("Took back: {}", entry.what)))
}

/// Makes the difference of the texture on show, when the difference is what's shown.
fn want_difference(app: &mut App) {
    if app.textures.look != Look::Difference {
        return;
    }
    if app.textures.part == Part::Replaces {
        let Some(repl) = app.textures.picked_replacement().cloned() else {
            return;
        };
        let key = repl.key();
        let t = &app.textures;
        if t.difference.as_ref().is_some_and(|(k, _)| *k == key)
            || t.differing.as_ref().is_some_and(|(k, _)| *k == key)
        {
            return;
        }
        if t.made_up() {
            let alpha = match made_up_faint(&repl) {
                true => 60,
                false => 255,
            };
            let one = draw_alpha(GAME_UID, &repl.name, 255);
            let other = draw_alpha(repl.uid, &repl.name, alpha);
            let made = Ok(diff_of(&one, &other, texdiff::SAME_WITHIN));
            app.textures.difference = Some((key, made));
            return;
        }
        let prepared_game = t.prepared_for(&repl).and_then(|p| p.game_file.clone());
        let packed = repl.packed.clone();
        let other = repl.on_disk();
        let make = move || -> Result<Diff, String> {
            let unpacked = || -> Result<RgbaImage, String> {
                match &packed {
                    Some(packed) => gametextures::picture(packed).map_err(|e| e.to_string()),
                    None => Err(crate::language::tr("The game's texture isn't packed").into()),
                }
            };
            let earlier = match prepared_game.as_deref() {
                Some(path) => read_picture(path).or_else(|_| unpacked())?,
                None => unpacked()?,
            };
            let later = read_picture(&other)?;
            Ok(diff_of(&earlier, &later, texdiff::SAME_WITHIN_COMPRESSED))
        };
        spawn_diff(app, key, make);
        return;
    }
    let Some(shared) = app.textures.chosen().cloned() else {
        return;
    };
    let key = shared.key();
    let t = &app.textures;
    if t.difference.as_ref().is_some_and(|(k, _)| *k == key)
        || t.differing.as_ref().is_some_and(|(k, _)| *k == key)
    {
        return;
    }
    if t.made_up() {
        let pair = t.chosen_pair().cloned().unwrap_or_else(|| Pair {
            earlier: 0,
            later: 0,
            textures: Vec::new(),
        });
        let (_, one) = t.made_up_drawn(pair.earlier, &shared.name);
        let (_, other) = t.made_up_drawn(pair.later, &shared.name);
        let made = Ok(diff_of(&one, &other, texdiff::SAME_WITHIN));
        app.textures.difference = Some((key, made));
        return;
    }
    let (one, other) = (shared.on_disk(true), shared.on_disk(false));
    let make = move || -> Result<Diff, String> {
        let read = |path: &Path| -> Result<RgbaImage, String> { read_picture(path) };
        Ok(diff_of(&read(&one)?, &read(&other)?, texdiff::SAME_WITHIN))
    };
    spawn_diff(app, key, make);
}

/// How the comparison is looked at, the same in every look so switching between them keeps
/// the spot being studied: where the slider's divider sits, how far in, and where to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureView {
    /// The divider's place across the frame, 0 to 1: the earlier mod's picture shows left of it.
    pub split: f32,
    /// 1 fits the whole picture; up to `MOST_ZOOM`.
    pub zoom: f32,
    /// How far the picture is moved from the middle, as fractions of the frame. At most half
    /// the overflow each way, so the picture's edge never comes inside the frame.
    pan: [f32; 2],
}

pub const MOST_ZOOM: f32 = 8.0;

/// The long side of a zoomed or slider picture, whatever the texture's size: big enough to
/// look sharp in the frame, small enough to redraw while dragging.
const SHOWN_SIDE: u32 = 512;

/// Zoomed or slider pictures kept, so a rebuild that changes nothing draws nothing anew:
/// one per picture on screen at most, plus slack for a look switch.
const MOST_SHOWN: usize = 4;

impl Default for TextureView {
    fn default() -> Self {
        Self {
            split: 0.5,
            zoom: 1.0,
            pan: [0.0; 2],
        }
    }
}

impl TextureView {
    pub fn pan(&self) -> [f32; 2] {
        self.pan
    }

    fn move_by(&mut self, x: f32, y: f32) {
        let limit = (self.zoom - 1.0) / 2.0;
        for (offset, delta) in self.pan.iter_mut().zip([x, y]) {
            *offset = (*offset + delta).clamp(-limit, limit);
        }
    }

    /// Zooms to `scale`, keeping the spot at `around` (fractions of the frame, the middle by
    /// default) where it is, as a wheel turned over a picture should.
    fn zoom_to(&mut self, scale: f32, around: [f32; 2]) {
        let zoom = scale.clamp(1.0, MOST_ZOOM);
        let ratio = zoom / self.zoom;
        for (offset, at) in self.pan.iter_mut().zip(around) {
            let from_middle = at.clamp(0.0, 1.0) - 0.5;
            *offset = from_middle - (from_middle - *offset) * ratio;
        }
        self.zoom = zoom;
        self.move_by(0.0, 0.0);
    }

    /// The picture as framed by this view; `None` until its pixels are decoded.
    pub fn picture(self, base: &Pixels) -> Option<Pixels> {
        if self.zoom <= 1.0 {
            return Some(base.clone());
        }
        base.with_rgba(|w, h, bytes| self.sample((w, h, bytes), None))
    }

    /// Both versions in one picture, sampled in the same place so they line up: the earlier
    /// left of the divider, the later right of it, and a `line` along the divider. The later
    /// picture sets the shape, as it's the one the game uses.
    pub fn wipe(self, later: &Pixels, earlier: &Pixels, line: [u8; 4]) -> Option<Pixels> {
        later.with_rgba(|w, h, bytes| {
            earlier.with_rgba(|ew, eh, earlier_bytes| {
                self.sample((w, h, bytes), Some(((ew, eh, earlier_bytes), line)))
            })
        })?
    }

    /// Nearest-pixel sampling, so a texture's pixels stay crisp squares when zoomed rather than
    /// blurring, and the result has `SHOWN_SIDE` on its long side whatever the source's size.
    fn sample(self, (w, h, bytes): Raster, earlier: Option<(Raster, [u8; 4])>) -> Pixels {
        let long = w.max(h).max(1) as f32;
        let width = ((w as f32 * SHOWN_SIDE as f32 / long).round() as u32).max(1);
        let height = ((h as f32 * SHOWN_SIDE as f32 / long).round() as u32).max(1);
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        let at = |p: u32, n: u32, offset: f32| {
            (0.5 + ((p as f32 + 0.5) / n as f32 - 0.5 - offset) / self.zoom).clamp(0.0, 1.0)
        };
        let cut = self.split * width as f32;
        for y in 0..height {
            let sy = at(y, height, self.pan[1]);
            for x in 0..width {
                let centre = x as f32 + 0.5;
                let (sw, sh, rgba) = match earlier {
                    Some((_, line)) if (centre - cut).abs() < 2.0 => {
                        out.extend_from_slice(&line);
                        continue;
                    }
                    Some((first, _)) if centre < cut => first,
                    _ => (w, h, bytes),
                };
                let sx = at(x, width, self.pan[0]);
                let ix = ((sx * sw as f32) as u32).min(sw.saturating_sub(1));
                let iy = ((sy * sh as f32) as u32).min(sh.saturating_sub(1));
                let i = (iy as usize * sw as usize + ix as usize) * 4;
                match rgba.get(i..i + 4) {
                    Some(px) => out.extend_from_slice(px),
                    None => out.extend_from_slice(&[0; 4]),
                }
            }
        }
        Pixels::from_rgba(width, height, out)
    }
}

/// A picture's width, height and RGBA bytes.
type Raster<'a> = (u32, u32, &'a [u8]);

/// What a framed picture was drawn from, so the same frame isn't drawn twice.
type ShownKey = ([u32; 4], (u64, u64), Option<((u64, u64), [u8; 4])>);

impl Textures {
    /// `base` framed by the view, or the slider's picture when `earlier` comes with its divider
    /// colour, kept for the next rebuild.
    pub fn framed(&self, base: &Pixels, earlier: Option<(&Pixels, [u8; 4])>) -> Option<Pixels> {
        let v = self.view;
        if earlier.is_none() && v.zoom <= 1.0 {
            return Some(base.clone());
        }
        let split = if earlier.is_some() { v.split } else { 0.0 };
        let key: ShownKey = (
            [v.zoom, v.pan[0], v.pan[1], split].map(f32::to_bits),
            base.signature(),
            earlier.map(|(p, line)| (p.signature(), line)),
        );
        let mut kept = self.shown.borrow_mut();
        if let Some((_, found)) = kept.iter().find(|(k, _)| *k == key) {
            return Some(found.clone());
        }
        let drawn = match earlier {
            Some((first, line)) => v.wipe(base, first, line)?,
            None => v.picture(base)?,
        };
        if kept.len() >= MOST_SHOWN {
            kept.remove(0);
        }
        kept.push((key, drawn.clone()));
        Some(drawn)
    }
}

fn diff_of(earlier: &RgbaImage, later: &RgbaImage, within: u8) -> Diff {
    let found = texdiff::of(earlier, later, within);
    let pixels = Pixels::new();
    let (w, h) = found.picture.dimensions();
    pixels.set(w, h, found.picture.into_raw());
    Diff {
        pixels,
        differing: found.differing,
        total: found.total,
        stretched: earlier.dimensions() != later.dimensions(),
    }
}

// ---------------------------------------------------------------------------------------------
// DDS files: converting, removing, checking, finding spare ones.

/// RimStack's words for why nothing is converted from 1.7.
pub const NO_CONVERSION: &str = "From 1.7 the game compresses each texture once and keeps it, so a DDS no longer loads faster: RimHub converts nothing. The DDS files only take room.";

fn row_uid(app: &App, name: &str) -> Result<u32, String> {
    let uid = app
        .find(name)
        .ok_or_else(|| crate::tr!("no mod is named {}", format!("{name:?}")))?;
    match app
        .textures
        .scan
        .as_ref()
        .is_some_and(|s| s.rows.iter().any(|r| r.uid == uid))
    {
        true => Ok(uid),
        false => Err(crate::tr!("{} has no textures", name)),
    }
}

fn convert(app: &mut App, name: Option<&str>, only_stale: bool) -> Result<String, String> {
    busy(app)?;
    if !app.textures.converts() {
        return Err(NO_CONVERSION.into());
    }
    let converts = true;
    let uids: Vec<u32> = match name {
        Some(name) => vec![row_uid(app, name)?],
        None => app
            .textures
            .rows()
            .into_iter()
            .filter(|r| !r.skipped)
            .filter(|r| match only_stale {
                true => r.sum.out_of_date > 0,
                false => r.waits(converts),
            })
            .map(|r| r.uid)
            .collect(),
    };
    if uids.is_empty() {
        return Err(match only_stale {
            true => crate::language::tr("No texture is out of date").into(),
            false => crate::language::tr("Every texture on show has a DDS").into(),
        });
    }
    if app.textures.made_up() {
        let n = edit_made_up_rows(app, &uids, |sum| {
            let n = sum.not_converted() + sum.out_of_date;
            sum.converted += n;
            sum.out_of_date = 0;
            let grown = n as u64 * (sum.png_bytes / sum.textures.max(1) as u64) * 8 / 5;
            sum.dds_bytes += grown;
            sum.made_bytes += grown;
            n
        });
        return Ok(crate::tr_n!(
            n,
            "{} texture converted",
            "{} textures converted"
        ));
    }
    let input = input(app).ok_or(crate::language::tr(
        "Textures can't be converted without RimHub's data folder",
    ))?;
    let mods = input.only(&uids);
    start(app, Work::Converting, move |tell, stop| {
        let mut worked = converted(&input.files, &mods, tell, stop);
        worked.rescan = true;
        tell.send(Heard::Worked(worked));
    })
}

/// RimStack's `convert_textures`, writing RimHub's manifest before any DDS is put in place.
fn converted(files: &Files, mods: &[ModIn], tell: &Tell, stop: &AtomicBool) -> Worked {
    let mut manifest = files.manifest();
    let total: usize = mods
        .iter()
        .map(|m| {
            let sum = core::summarize(&m.folder, &manifest);
            sum.not_converted() + sum.out_of_date
        })
        .sum();
    let done = AtomicUsize::new(0);
    let (mut made, mut failed) = (0, 0);
    if let Err(e) = std::fs::create_dir_all(&files.own) {
        return Worked {
            problem: true,
            said: crate::tr!(
                "Not converted: {} can't be made: {}",
                files.own.display(),
                e
            ),
            ..Worked::default()
        };
    }
    for m in mods {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let step = || {
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(PROGRESS_EVERY) || n == total {
                tell.send(Heard::Progress(n, total));
            }
        };
        let outcome = match core::convert(&m.folder, &mut manifest, stop, &step) {
            Ok(outcome) => outcome,
            Err(problem) => {
                return Worked {
                    problem: true,
                    said: crate::tr!("Not converted: {}", problem),
                    rescan: true,
                    ..Worked::default()
                };
            }
        };
        failed += outcome.failed.len();
        made += outcome.made;
        if let Err(problem) = manifest.write(&files.manifest_file()) {
            outcome.parts.discard();
            return Worked {
                problem: true,
                said: crate::tr!(
                    "Not converted: the list of the DDS files RimHub made could not be saved: {}",
                    problem
                ),
                rescan: true,
                ..Worked::default()
            };
        }
        failed += outcome.parts.place().len();
    }
    let said = match failed {
        0 => crate::tr_n!(made, "{} texture converted", "{} textures converted"),
        n => crate::tr_count!(
            n,
            "{} converted; {} texture could not be converted and keeps using its PNG",
            "{} converted; {} textures could not be converted and keep using their PNG",
            made,
            n
        ),
    };
    Worked {
        said,
        problem: failed > 0,
        ..Worked::default()
    }
}

/// Deletes the DDS files RimHub or RimStack made in `uids`' mods (all made ones without).
fn remove(app: &mut App, uids: Vec<u32>) -> Result<String, String> {
    busy(app)?;
    if uids.is_empty() {
        return Err(
            crate::language::tr("No DDS file on show was made by RimHub or RimStack").into(),
        );
    }
    if app.textures.made_up() {
        let n = edit_made_up_rows(app, &uids, |sum| {
            let n = sum.converted + sum.out_of_date;
            sum.converted = 0;
            sum.out_of_date = 0;
            sum.dds_bytes = sum.dds_bytes.saturating_sub(sum.made_bytes);
            sum.made_bytes = 0;
            n
        });
        return Ok(crate::tr_n!(
            n,
            "{} DDS file deleted; the PNG files stay",
            "{} DDS files deleted; the PNG files stay"
        ));
    }
    let input = input(app).ok_or(crate::language::tr(
        "Nothing can be removed without RimHub's data folder",
    ))?;
    let mods = input.only(&uids);
    start(app, Work::Removing, move |tell, _| {
        let files = &input.files;
        let mut manifest = files.manifest();
        let removed: usize = mods
            .iter()
            .map(|m| core::remove(&m.folder, &mut manifest))
            .sum();
        let written = std::fs::create_dir_all(&files.own)
            .map_err(|e| e.to_string())
            .and_then(|_| {
                manifest
                    .write(&files.manifest_file())
                    .map_err(|e| e.to_string())
            });
        let problem = written.is_err();
        let said = match written {
            Ok(()) => crate::tr_n!(
                removed,
                "{} DDS file deleted; the PNG files stay",
                "{} DDS files deleted; the PNG files stay"
            ),
            Err(e) => crate::tr!(
                "{} deleted, but the list of them could not be saved: {}",
                removed,
                e
            ),
        };
        tell.send(Heard::Worked(Worked {
            said,
            problem,
            rescan: true,
            ..Worked::default()
        }));
    })
}

/// Changes made-up rows in place; the sum of what `edit` returns.
fn edit_made_up_rows(app: &mut App, uids: &[u32], edit: impl Fn(&mut Summary) -> usize) -> usize {
    let Some(scan) = &mut app.textures.scan else {
        return 0;
    };
    let mut n = 0;
    for row in scan.rows.iter_mut().filter(|r| uids.contains(&r.uid)) {
        n += edit(&mut row.sum);
    }
    let converts = scan.converts;
    in_order(&mut scan.rows, converts);
    app.textures.revision += 1;
    n
}

fn skip(app: &mut App, name: &str, on: bool) -> Result<String, String> {
    let uid = row_uid(app, name)?;
    let t = &mut app.textures;
    let Some(scan) = &mut t.scan else {
        return Err(crate::language::tr("The textures aren't read yet").into());
    };
    let row = scan
        .rows
        .iter_mut()
        .find(|r| r.uid == uid)
        .ok_or(crate::language::tr("No such mod"))?;
    row.skipped = on;
    let (key, shown) = (row.key.clone(), row.name.clone());
    if !key.is_empty() {
        match on {
            true => t.skip.insert(key),
            false => t.skip.remove(&key),
        };
    }
    let converts = scan.converts;
    in_order(&mut scan.rows, converts);
    t.revision += 1;
    if let Some(files) = t.files.clone().filter(|_| !t.made_up()) {
        let mut kept: Vec<String> = scan_keys(t);
        kept.sort();
        let write = move || {
            let _ = std::fs::create_dir_all(&files.own);
            let text = serde_json::to_string_pretty(&kept).unwrap_or_default();
            let _ = rimstack_core::base::atomic_file::write(&files.skip_file(), text);
        };
        match app.waker.is_some() {
            true => drop(std::thread::spawn(write)),
            false => write(),
        }
    }
    Ok(match on {
        true => crate::tr!("{} is skipped: converting the rest leaves it out", shown),
        false => crate::tr!("{} is converted with the rest again", shown),
    })
}

/// The skip list: the keys read with the textures, as changed since.
fn scan_keys(t: &Textures) -> Vec<String> {
    let mut keys: HashSet<String> = t.skip.clone();
    if let Some(scan) = &t.scan {
        for row in &scan.rows {
            match row.skipped {
                true => keys.insert(row.key.clone()),
                false => keys.remove(&row.key),
            };
        }
    }
    keys.into_iter().filter(|k| !k.is_empty()).collect()
}

/// Reads the header of every DDS in every installed mod (RimStack's "Check all mods").
fn audit(app: &mut App) -> Result<String, String> {
    busy(app)?;
    if app.textures.made_up() {
        let found = made_up_refused(app);
        let said = found_said(&found);
        app.textures.found = Some(found);
        return Ok(said);
    }
    let input = input(app).ok_or(crate::language::tr(
        "Nothing can be checked without RimHub's data folder",
    ))?;
    start(app, Work::Checking, move |tell, stop| {
        let found = refused(&input, tell, stop);
        let said = found_said(&found);
        tell.send(Heard::Worked(Worked {
            said,
            found: Some(found),
            ..Worked::default()
        }));
    })
}

fn refused(input: &Input, tell: &Tell, stop: &AtomicBool) -> Found {
    let engine = input.engine();
    let active = input.active_keys();
    let total = input.mods.len();
    let mut groups = Vec::new();
    for (at, m) in input.mods.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let loaded = match engine {
            Engine::Unity => Vec::new(),
            Engine::Waylith => input.loaded(m, &active),
        };
        let items: Vec<FoundItem> = ddsaudit::audit(&m.folder, engine, &loaded)
            .into_iter()
            .map(|bad| FoundItem {
                shown: inside(&bad.file, &m.folder),
                note: bad.why.to_string(),
                file: bad.file,
                spare: None,
            })
            .collect();
        if !items.is_empty() {
            groups.push(FoundGroup {
                uid: Some(m.uid),
                name: m.name.clone(),
                bytes: None,
                items,
            });
        }
        if (at + 1) % PROGRESS_EVERY == 0 {
            tell.send(Heard::Progress(at + 1, total));
        }
    }
    Found::new(FoundKind::Refused, groups)
}

fn inside(file: &Path, folder: &Path) -> String {
    file.strip_prefix(folder)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}

fn found_said(found: &Found) -> String {
    let n = found.files();
    match (found.kind, n) {
        (FoundKind::Refused, 0) => crate::language::tr("Every DDS file reads as sound").into(),
        (FoundKind::Refused, n) => crate::tr_n!(
            n,
            "{} DDS file the game refuses or that hides a packed texture",
            "{} DDS files the game refuses or that hide a packed texture"
        ),
        (FoundKind::Spare, 0) => crate::language::tr("No spare DDS files").into(),
        (FoundKind::Spare, n) => crate::tr_n!(
            n,
            "{} spare DDS file, {}",
            "{} spare DDS files, {}",
            bytes_said(found.bytes())
        ),
    }
}

pub fn bytes_said(bytes: u64) -> String {
    rimstack_core::base::sizes::of_bytes(bytes).to_string()
}

/// From 1.7, in Workshop mods only: each DDS beside a PNG that shows the same picture.
fn find_spare(app: &mut App) -> Result<String, String> {
    busy(app)?;
    if app.textures.converts() {
        return Err(crate::language::tr(
            "Up to 1.6 a DDS loads faster than its PNG, so none is spare",
        )
        .into());
    }
    if app.textures.made_up() {
        let found = made_up_spare(app);
        let said = found_said(&found);
        app.textures.found = Some(found);
        return Ok(said);
    }
    let input = input(app).ok_or(crate::language::tr(
        "Nothing can be compared without RimHub's data folder",
    ))?;
    start(app, Work::Comparing, move |tell, stop| {
        let manifest = input.files.manifest();
        let workshop: Vec<&ModIn> = input.mods.iter().filter(|m| m.workshop).collect();
        let total = workshop.len();
        let mut groups = Vec::new();
        for (at, m) in workshop.into_iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let items: Vec<FoundItem> = spare::find(&m.folder, &|dds| manifest.lists(dds), stop)
                .into_iter()
                .map(|one| FoundItem {
                    shown: inside(&one.file, &m.folder),
                    note: bytes_said(one.bytes),
                    file: one.file.clone(),
                    spare: Some(one),
                })
                .collect();
            if !items.is_empty() {
                let bytes = items
                    .iter()
                    .filter_map(|i| i.spare.as_ref())
                    .map(|s| s.bytes)
                    .sum();
                groups.push(FoundGroup {
                    uid: Some(m.uid),
                    name: m.name.clone(),
                    bytes: Some(bytes),
                    items,
                });
            }
            tell.send(Heard::Progress(at + 1, total));
        }
        let found = Found::new(FoundKind::Spare, groups);
        tell.send(Heard::Worked(Worked {
            said: found_said(&found),
            found: Some(found),
            ..Worked::default()
        }));
    })
}

/// What a confirmed ask does.
fn confirmed(app: &mut App) -> Result<String, String> {
    let ask = app
        .textures
        .ask
        .take()
        .ok_or(crate::language::tr("Nothing is waiting to be confirmed"))?;
    match ask {
        Ask::RemoveAll => {
            let uids = made_uids(app);
            remove(app, uids)
        }
        Ask::SetAside => set_aside(app),
        Ask::DeleteSpare => delete_spare(app),
    }
}

/// The mods on show with DDS files RimHub or RimStack made.
pub fn made_uids(app: &App) -> Vec<u32> {
    app.textures
        .rows()
        .into_iter()
        .filter(|r| r.made() > 0)
        .map(|r| r.uid)
        .collect()
}

fn found_of(app: &App, kind: FoundKind) -> Result<Found, String> {
    let found = app
        .textures
        .found
        .clone()
        .filter(|f| f.kind == kind && f.files() > 0);
    found.ok_or_else(|| match kind {
        FoundKind::Refused => {
            crate::language::tr("Check all mods first: nothing is found to set aside").into()
        }
        FoundKind::Spare => {
            crate::language::tr("Find spare DDS files first: nothing is found to delete").into()
        }
    })
}

fn set_aside(app: &mut App) -> Result<String, String> {
    busy(app)?;
    let found = found_of(app, FoundKind::Refused)?;
    let n = found.files();
    if app.textures.made_up() {
        app.textures.made_up_aside = true;
        app.textures.found = Some(made_up_refused(app));
        return Ok(crate::tr_n!(
            n,
            "{} DDS file set aside",
            "{} DDS files set aside"
        ));
    }
    let input = input(app).ok_or(crate::language::tr(
        "Nothing can be set aside without RimHub's data folder",
    ))?;
    start(app, Work::SettingAside, move |tell, stop| {
        let failed = found
            .groups
            .iter()
            .flat_map(|g| &g.items)
            .filter(|item| ddsaudit::set_aside(&item.file).is_err())
            .count();
        let again = refused(&input, tell, stop);
        let said = match failed {
            0 => crate::tr_n!(
                n,
                "{} DDS file set aside (renamed to .dds.rimstack-bad)",
                "{} DDS files set aside (renamed to .dds.rimstack-bad)"
            ),
            f => crate::tr!("{} set aside; {} could not be renamed", n - f, f),
        };
        tell.send(Heard::Worked(Worked {
            said,
            problem: failed > 0,
            found: Some(again),
            rescan: true,
            ..Worked::default()
        }));
    })
}

fn delete_spare(app: &mut App) -> Result<String, String> {
    busy(app)?;
    let found = found_of(app, FoundKind::Spare)?;
    if app.textures.made_up() {
        let (n, bytes) = (found.files(), found.bytes());
        for group in &found.groups {
            let (Some(uid), files) = (group.uid, group.items.len()) else {
                continue;
            };
            let freed = group.bytes.unwrap_or(0);
            edit_made_up_rows(app, &[uid], |sum| {
                sum.shipped = sum.shipped.saturating_sub(files);
                sum.dds_bytes = sum.dds_bytes.saturating_sub(freed);
                0
            });
        }
        app.textures.found = None;
        return Ok(crate::tr_n!(
            n,
            "{} DDS file deleted, {} freed",
            "{} DDS files deleted, {} freed",
            bytes_said(bytes)
        ));
    }
    start(app, Work::Deleting, move |tell, _| {
        let all: Vec<spare::Spare> = found
            .groups
            .iter()
            .flat_map(|g| g.items.iter().filter_map(|i| i.spare.clone()))
            .collect();
        let (freed, left) = spare::delete(&all);
        let deleted = all.len() - left.len();
        let mut said = crate::tr_n!(
            deleted,
            "{} DDS file deleted, {} freed",
            "{} DDS files deleted, {} freed",
            bytes_said(freed)
        );
        if !left.is_empty() {
            said += &crate::tr_n!(
                left.len(),
                "; {} file had changed or could not be deleted",
                "; {} files had changed or could not be deleted"
            );
        }
        tell.send(Heard::Worked(Worked {
            said,
            problem: !left.is_empty(),
            close_found: true,
            rescan: true,
            ..Worked::default()
        }));
    })
}

fn ask(app: &mut App, ask: Ask) -> Result<String, String> {
    busy(app)?;
    let said = match ask {
        Ask::RemoveAll => {
            let n: usize = app.textures.rows().iter().map(|r| r.made()).sum();
            if n == 0 {
                return Err(crate::language::tr(
                    "No DDS file on show was made by RimHub or RimStack",
                )
                .into());
            }
            crate::tr_count!(
                n,
                "Delete {} DDS file made by RimHub or RimStack? The PNG files stay",
                "Delete {} DDS files made by RimHub or RimStack? The PNG files stay",
                crate::ui::logs::thousands(n)
            )
        }
        Ask::SetAside => {
            let n = found_of(app, FoundKind::Refused)?.files();
            crate::tr_n!(n, "Set {} DDS file aside?", "Set {} DDS files aside?")
        }
        Ask::DeleteSpare => {
            let n = found_of(app, FoundKind::Spare)?.files();
            crate::tr_n!(n, "Delete {} spare DDS file?", "Delete {} spare DDS files?")
        }
    };
    app.textures.ask = Some(ask);
    Ok(said)
}

// ---------------------------------------------------------------------------------------------
// The actions.

/// Handles the textures actions for `App::run`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    if !matches!(action, Action::TexturesRead) {
        wanted(app);
    }
    let names = |app: &App, uid: u32| app.mods.get(uid).map_or(String::new(), |m| m.name.clone());
    Ok(match action {
        Action::TexturesRead => {
            app.show(Screen::Textures);
            if app.textures.files.is_none() && app.game.is_some() {
                app.textures.files = Files::default_dirs();
            }
            return read(app);
        }
        Action::TexturesStop => {
            let running = app
                .textures
                .running
                .as_ref()
                .ok_or(crate::language::tr("Nothing is running"))?;
            running.stop.store(true, Ordering::Relaxed);
            crate::tr!(
                "Stopping: {} ends after what it's doing",
                running.what.said().to_lowercase()
            )
        }
        Action::TexturesPart { part } => {
            app.show(Screen::Textures);
            app.textures.part = *part;
            app.textures.ask = None;
            if *part == Part::Replaces {
                ensure_replacement_shown(app);
                want_difference(app);
                want_prepared(app);
            }
            crate::tr!("Textures: {}", part.label())
        }
        Action::TexturesFilter { text } => {
            if app.textures.filter.text != *text {
                app.textures.filter = TextEdit::new(text.as_str());
            }
            relines(app);
            // The texture picked stays only while it shows.
            let shown = {
                let names = name_of(app);
                app.textures.shown_textures(&names)
            };
            if app.textures.texture.is_some_and(|t| !shown.contains(&t)) {
                app.textures.texture = shown.first().copied();
                app.textures.difference = None;
                want_difference(app);
            }
            if app.textures.part == Part::Replaces {
                ensure_replacement_shown(app);
                let n = app.textures.shown_replaces().len();
                return Ok(crate::tr_n!(
                    n,
                    "{} replaced texture shown",
                    "{} replaced textures shown"
                ));
            }
            let pairs = app
                .textures
                .lines
                .iter()
                .filter(|l| matches!(l, Line::Pair(_)))
                .count();
            crate::tr_n!(pairs, "{} pair shown", "{} pairs shown")
        }
        Action::TexturesPair { first, then } => {
            app.show(Screen::Textures);
            app.textures.part = Part::Conflicts;
            return pick_pair(app, first, then);
        }
        Action::TexturesSelect { texture } => {
            app.show(Screen::Textures);
            app.textures.part = Part::Conflicts;
            return select_texture(app, texture);
        }
        Action::TexturesReplacePick { texture, name } => {
            app.show(Screen::Textures);
            app.textures.part = Part::Replaces;
            return select_replacement(app, texture, name.as_deref());
        }
        Action::TexturesReplaceFold { name, folder } => {
            app.show(Screen::Textures);
            app.textures.part = Part::Replaces;
            return fold_replacement(app, name, folder);
        }
        Action::TexturesBoost { on } => {
            app.textures.boost = *on;
            match on {
                true => crate::language::tr("Faint textures shown at full strength").into(),
                false => crate::language::tr("Textures shown as they are").into(),
            }
        }
        Action::TexturesStep { by } => {
            if app.textures.part == Part::Replaces {
                return step_replaced(app, *by);
            }
            return step(app, *by);
        }
        Action::TexturesLook { look } => {
            app.textures.look = *look;
            want_difference(app);
            match look {
                Look::SideBySide => crate::language::tr("Showing both side by side").into(),
                Look::Difference => crate::language::tr("Showing the pixels that differ").into(),
                Look::Wipe => crate::language::tr("Comparing with the slider").into(),
            }
        }
        Action::TexturesSplit { at } if at.is_finite() => {
            app.textures.view.split = at.clamp(0.0, 1.0);
            crate::language::tr("Moved the comparison divider").into()
        }
        Action::TexturesZoom { scale, around }
            if scale.is_finite() && around.iter().flatten().all(|a| a.is_finite()) =>
        {
            let view = &mut app.textures.view;
            view.zoom_to(*scale, around.unwrap_or([0.5, 0.5]));
            match view.zoom > 1.0 {
                true => crate::tr!("Zoomed in {}×", format!("{:.1}", view.zoom)),
                false => crate::language::tr("Showing the whole texture").into(),
            }
        }
        Action::TexturesPan { x, y } if x.is_finite() && y.is_finite() => {
            app.textures.view.move_by(*x, *y);
            crate::language::tr("Moved the texture").into()
        }
        Action::TexturesResetView => {
            app.textures.view = TextureView::default();
            crate::language::tr("Reset the texture view").into()
        }
        Action::TexturesSplit { .. } | Action::TexturesZoom { .. } | Action::TexturesPan { .. } => {
            return Err(crate::language::tr("Enter a finite number for the texture view").into());
        }
        Action::TexturesKeep { from, all } => return keep(app, *from, *all),
        Action::TexturesAllMods { on } => {
            app.textures.all_mods = *on;
            app.textures.revision += 1;
            if !on && app.textures.picked_row().is_some_and(|r| !r.active) {
                app.textures.picked = None;
            }
            match on {
                true => crate::language::tr("Every mod with textures shown").into(),
                false => crate::language::tr("Active mods' textures shown").into(),
            }
        }
        Action::TexturesPick { name } => {
            app.show(Screen::Textures);
            app.textures.part = Part::Dds;
            match name {
                None => {
                    app.textures.picked = None;
                    crate::language::tr("No mod picked").into()
                }
                Some(name) => {
                    let uid = row_uid(app, name)?;
                    if !app.textures.rows().iter().any(|r| r.uid == uid) {
                        app.textures.all_mods = true;
                    }
                    app.textures.picked = Some(uid);
                    app.textures.reveal = true;
                    app.textures.revision += 1;
                    let row = app
                        .textures
                        .picked_row()
                        .ok_or(crate::language::tr("No such mod"))?;
                    crate::tr!(
                        "{}: {}, {}",
                        names(app, uid),
                        crate::tr_n!(row.sum.textures, "{} texture", "{} textures"),
                        row.state().label().to_lowercase()
                    )
                }
            }
        }
        Action::TexturesConvert { name } => return convert(app, name.as_deref(), false),
        Action::TexturesRebuild => return convert(app, None, true),
        Action::TexturesRemove { name } => {
            let uid = row_uid(app, name)?;
            return remove(app, vec![uid]);
        }
        Action::TexturesSkip { name, on } => return skip(app, name, *on),
        Action::TexturesAudit => return audit(app),
        Action::TexturesFindSpare => return find_spare(app),
        Action::TexturesCloseFound => {
            app.textures
                .found
                .take()
                .ok_or(crate::language::tr("No list of files is open"))?;
            app.textures.ask = None;
            crate::language::tr("Closed the list of files").into()
        }
        Action::TexturesFold { group } => {
            let found = app
                .textures
                .found
                .as_mut()
                .ok_or(crate::language::tr("No list of files is open"))?;
            if *group >= found.groups.len() {
                return Err(crate::tr!("There's no group {}", group));
            }
            if !found.open.remove(group) {
                found.open.insert(*group);
            }
            found.revision += 1;
            found.groups[*group].name.clone()
        }
        Action::TexturesAsk { ask: what } => return ask(app, *what),
        Action::TexturesConfirm => return confirmed(app),
        Action::TexturesCancelAsk => {
            app.textures
                .ask
                .take()
                .ok_or(crate::language::tr("Nothing is waiting to be confirmed"))?;
            crate::language::tr("Nothing was changed").into()
        }
        _ => return Err(crate::language::tr("Not a textures action").into()),
    })
}

// ---------------------------------------------------------------------------------------------
// Made-up textures, for made-up mods.

/// A number from a mod and a word, the same every run.
fn hash(uid: u32, word: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ u64::from(uid);
    for b in word.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^ (h >> 29)
}

/// Textures a mod could ship, as the game names them.
const MADE_UP_TEXTURES: [&str; 18] = [
    "things/building/furniture/bed/bed_north",
    "things/building/furniture/bed/bed_south",
    "things/building/furniture/table/table2x2",
    "things/building/linked/wall/wall_atlas_bricks",
    "things/building/production/tableresearch",
    "things/item/resource/steel",
    "things/item/resource/wood",
    "things/item/resource/plasteel",
    "things/item/resource/meal/fine",
    "things/item/equipment/weaponranged/assaultrifle",
    "things/item/equipment/weaponmelee/longsword",
    "things/pawn/humanlike/apparel/duster/duster_male",
    "things/pawn/humanlike/apparel/parka/parka_female",
    "things/pawn/humanlike/heads/male/average_normal",
    "things/pawn/animal/muffalo/muffalo_east",
    "things/plant/tree_oak",
    "terrain/surfaces/carpet",
    "ui/icons/medical/medicine",
];

/// Pairs among the active texture and interface mods (or every few active ones), each sharing
/// a few made-up textures; a couple already chosen.
fn made_up_pairs(app: &App) -> Vec<Pair> {
    let active = app.mods.list(Side::Active);
    let mut takers: Vec<u32> = active
        .iter()
        .copied()
        .filter(|&u| {
            app.mods
                .get(u)
                .is_some_and(|m| matches!(m.category, Category::Textures | Category::Interface))
        })
        .take(6)
        .collect();
    if takers.len() < 4 {
        takers = active.iter().copied().step_by(5).take(6).collect();
    }
    let mut pairs = Vec::new();
    for (i, &a) in takers.iter().enumerate() {
        for &b in takers.iter().skip(i + 1).take(2) {
            let h = hash(a ^ (b << 8), "pair");
            let n = 2 + (h % 7) as usize;
            let start = (h >> 8) as usize % MADE_UP_TEXTURES.len();
            let textures: Vec<Shared> = (0..n)
                .map(|k| {
                    let name = MADE_UP_TEXTURES[(start + k * 5) % MADE_UP_TEXTURES.len()];
                    let size = |u: u32| {
                        let side = 64 << (hash(u, name) % 3);
                        (
                            Some((side as u32, side as u32)),
                            (side * side) as u64 * 3 / 4,
                        )
                    };
                    let ((earlier_size, earlier_bytes), (later_size, later_bytes)) =
                        (size(a), size(b));
                    Shared {
                        name: name.to_string(),
                        earlier: PathBuf::new(),
                        later: PathBuf::new(),
                        earlier_hidden: false,
                        later_hidden: pairs.len() == 1 && k == 0,
                        earlier_bytes,
                        later_bytes,
                        earlier_size,
                        later_size,
                    }
                })
                .map(|s| (s.name.clone(), s))
                .collect::<BTreeMap<String, Shared>>()
                .into_values()
                .collect();
            pairs.push(Pair {
                earlier: a,
                later: b,
                textures,
            });
        }
    }
    pairs
}

/// Every few mods have textures: some none converted, some part, some out of date; Workshop
/// mods often ship their own DDS files.
fn made_up_rows(app: &App, converts: bool) -> Vec<DdsRow> {
    let mut rows = Vec::new();
    for side in [Side::Active, Side::Inactive] {
        for &uid in app.mods.list(side) {
            let Some(m) = app.mods.get(uid) else { continue };
            let h = hash(uid, &m.name);
            if h % 5 > 2 && m.category != Category::Textures {
                continue;
            }
            let textures = 6 + (h % 380) as usize;
            let each = 24_000 + (h >> 12) % 90_000;
            let mut sum = Summary {
                textures,
                png_bytes: textures as u64 * each,
                ..Summary::default()
            };
            match (h >> 20) % 6 {
                0 | 1 => {}
                2 if m.workshop => sum.shipped = textures,
                2 => sum.shipped = textures / 3,
                3 if converts => sum.converted = textures,
                3 => sum.shipped = textures / 2,
                4 if converts => {
                    sum.converted = textures * 2 / 3;
                    sum.out_of_date = textures / 6;
                }
                _ if converts => sum.converted = textures / 2,
                _ => {}
            }
            let made = (sum.converted + sum.out_of_date) as u64 * each * 8 / 5;
            sum.made_bytes = made;
            sum.dds_bytes = made + sum.shipped as u64 * each * 8 / 5;
            rows.push(DdsRow {
                uid,
                name: m.name.clone(),
                active: side == Side::Active,
                workshop: m.workshop,
                key: m.id.to_lowercase(),
                sum,
                skipped: false,
            });
        }
    }
    in_order(&mut rows, converts);
    rows
}

/// A couple of made-up game textures the active mods replace, on 1.7, so scenes show the
/// section; one is already kept from the game and one mod's texture is drawn faint.
fn made_up_replaces(app: &App) -> Vec<Replaced> {
    let active = app.mods.list(Side::Active);
    let mut takers: Vec<u32> = active
        .iter()
        .copied()
        .filter(|&u| {
            app.mods
                .get(u)
                .is_some_and(|m| matches!(m.category, Category::Textures | Category::Interface))
        })
        .take(2)
        .collect();
    if takers.len() < 2 {
        takers = active.iter().copied().take(2).collect();
    }
    let sets: [&[&str]; 2] = [
        &[
            "things/building/furniture/table/table2x2",
            "things/item/resource/steel",
            "terrain/surfaces/carpet",
        ],
        &["things/item/resource/steel", "things/plant/tree_oak"],
    ];
    let mut found = Vec::new();
    for (i, &uid) in takers.iter().enumerate() {
        for (k, name) in sets[i].iter().enumerate() {
            let side = (64u64 << (hash(uid, name) % 3)) as u32;
            found.push(Replaced {
                uid,
                name: (*name).to_string(),
                file: PathBuf::new(),
                hidden: i == 1 && k == 1,
                bytes: u64::from(side * side) * 3 / 4,
                size: Some((side, side)),
                packed: None,
                game_bytes: u64::from(side * side) * 4 / 5,
                game_size: Some((side, side)),
            });
        }
    }
    found
}

fn made_up_scan(app: &App) -> Scan {
    let converts = Engine::of(&app.mods.current_game()).dds_loads_faster();
    Scan {
        rows: made_up_rows(app, converts),
        pairs: made_up_pairs(app),
        replaces: match converts {
            true => Vec::new(),
            false => made_up_replaces(app),
        },
        converts,
        made_up: true,
        stopped: false,
    }
}

fn made_up_refused(app: &App) -> Found {
    if app.textures.made_up_aside {
        return Found::new(FoundKind::Refused, Vec::new());
    }
    let rows = app.textures.scan.as_ref().map_or(&[][..], |s| &s.rows);
    let reasons = [
        "cut short: less than its first picture",
        "DXT3, which RimWorld 1.7 doesn't read",
        "compressed, but 30 pixels wide: not a multiple of four",
        "hides the texture the mod packed in Assets.zip",
    ];
    let groups = rows
        .iter()
        .filter(|r| r.sum.shipped > 0)
        .take(3)
        .enumerate()
        .map(|(at, r)| FoundGroup {
            uid: Some(r.uid),
            name: r.name.clone(),
            bytes: None,
            items: (0..1 + at)
                .map(|k| {
                    let name = MADE_UP_TEXTURES[(at * 7 + k * 3) % MADE_UP_TEXTURES.len()];
                    FoundItem {
                        shown: format!("Textures/{name}.dds"),
                        note: reasons[(at + k) % reasons.len()].into(),
                        file: PathBuf::from(format!("Textures/{name}.dds")),
                        spare: None,
                    }
                })
                .collect(),
        })
        .collect();
    Found::new(FoundKind::Refused, groups)
}

fn made_up_spare(app: &App) -> Found {
    let rows = app.textures.scan.as_ref().map_or(&[][..], |s| &s.rows);
    let groups = rows
        .iter()
        .filter(|r| r.sum.shipped > 0)
        .take(14)
        .map(|r| {
            let each = r.sum.dds_bytes / r.sum.shipped.max(1) as u64;
            let items: Vec<FoundItem> = (0..r.sum.shipped.min(12))
                .map(|k| {
                    let name = MADE_UP_TEXTURES[(r.uid as usize + k) % MADE_UP_TEXTURES.len()];
                    FoundItem {
                        shown: format!("Textures/{name}.dds"),
                        note: bytes_said(each),
                        file: PathBuf::from(format!("Textures/{name}.dds")),
                        spare: None,
                    }
                })
                .collect();
            FoundGroup {
                uid: Some(r.uid),
                name: r.name.clone(),
                bytes: Some(each * items.len() as u64),
                items,
            }
        })
        .collect();
    Found::new(FoundKind::Spare, groups)
}

/// A made-up texture: a shape in a colour, both from the mod and the name, on a clear ground,
/// so two mods' versions of one texture look alike but differ. `alpha` is its peak opacity.
fn draw_alpha(uid: u32, name: &str, alpha: u8) -> RgbaImage {
    let shape = hash(0, name);
    let tint = hash(uid, name);
    let side = 64u32;
    let hue = (tint % 360) as f32;
    let (r, g, b) = hsl(hue, 0.55, 0.55);
    let (r2, g2, b2) = hsl((hue + 40.0) % 360.0, 0.5, 0.35);
    let round = shape % 3;
    let inset = 6 + (tint >> 9) % 6;
    RgbaImage::from_fn(side, side, |x, y| {
        let (cx, cy) = (x as i64 - 32, y as i64 - 32);
        let inside = match round {
            0 => cx * cx + cy * cy < (32 - inset as i64).pow(2),
            1 => cx.abs() < 30 - inset as i64 && cy.abs() < 22,
            _ => cx.abs() + cy.abs() < 32 - inset as i64 / 2,
        };
        if !inside {
            return image::Rgba([0, 0, 0, 0]);
        }
        let stripe = ((x + y + (tint % 7) as u32) / 6).is_multiple_of(2);
        match stripe {
            true => image::Rgba([r, g, b, alpha]),
            false => image::Rgba([r2, g2, b2, alpha]),
        }
    })
}

fn hsl(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (byte(r), byte(g), byte(b))
}

// ---------------------------------------------------------------------------------------------

/// `--describe`'s view of the screen.
pub fn describe(app: &App) -> serde_json::Value {
    use serde_json::json;
    let t = &app.textures;
    let Some(scan) = &t.scan else {
        return json!({ "read": false, "running": t.progress_said() });
    };
    let names = name_of(app);
    let pair = t.chosen_pair().map(|p| {
        json!({
            "earlier": names(p.earlier), "later": names(p.later),
            "textures": p.textures.len(), "kept_earlier": p.kept_earlier(),
        })
    });
    let texture = t.chosen().map(|s| {
        json!({
            "name": s.name, "keeps_earlier": s.keeps_earlier(), "chosen": s.chosen(),
            "earlier_bytes": s.earlier_bytes, "later_bytes": s.later_bytes,
        })
    });
    let difference = t.difference.as_ref().map(|(_, d)| match d {
        Ok(d) => json!({ "differing": d.differing, "total": d.total, "stretched": d.stretched }),
        Err(e) => json!({ "problem": e }),
    });
    let rows: Vec<_> = t
        .rows()
        .into_iter()
        .take(40)
        .map(|r| {
            json!({
                "name": r.name, "active": r.active, "textures": r.sum.textures,
                "state": r.state().label(), "not_converted": r.sum.not_converted(),
                "made": r.made(), "out_of_date": r.sum.out_of_date, "shipped": r.sum.shipped,
                "skipped": r.skipped,
                "png_megabytes": (r.sum.png_bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0,
                "dds_megabytes": (r.sum.dds_bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0,
            })
        })
        .collect();
    let found = t.found.as_ref().map(|f| {
        json!({
            "kind": f.kind, "files": f.files(), "bytes": f.bytes(),
            "mods": f.groups.iter().map(|g| g.name.clone()).collect::<Vec<_>>(),
        })
    });
    let replace_json = |r: &Replaced| {
        json!({
            "mod": names(r.uid), "name": r.name, "hidden": r.hidden,
            "game_used": t.game_used(r),
            "used": t.replacement_used(r),
            "loses_to": t.loses_to(r).map(|w| names(w.uid)),
        })
    };
    let replaces: Vec<_> = t.replacements().iter().take(40).map(replace_json).collect();
    let replace_picked = t.picked_replacement().map(replace_json);
    json!({
        "read": true,
        "made_up": scan.made_up,
        "part": t.part,
        "converts": scan.converts,
        "running": t.progress_said(),
        "stopped": scan.stopped,
        "problem": t.problem,
        "pairs": scan.pairs.len(),
        "filter": t.filter.text,
        "pair": pair,
        "texture": texture,
        "replace_count": scan.replaces.len(),
        "replaces": replaces,
        "replace_picked": replace_picked,
        "boost": t.boost,
        "look": t.look,
        "view": { "split": t.view.split, "zoom": t.view.zoom, "pan": t.view.pan() },
        "difference": difference,
        "all_mods": t.all_mods,
        "mods_with_textures": scan.rows.len(),
        "rows_shown": t.rows().len(),
        "picked": t.picked.map(&names),
        "rows": rows,
        "found": found,
        "ask": t.ask,
    })
}

#[cfg(test)]
mod tests;
