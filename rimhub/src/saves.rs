//! The Saves screen's state: the game's saves read off the window's thread (only the start of
//! each file, where the game lists the mods it was played with), then each compared with the
//! load order as it stands in RimHub.
//!
//! Reading touches the disk, so a window reads on a thread and `App::poll` lands it; headless
//! runs read in place, as saves and logs do. Comparing is cheap and follows every edit of the
//! load order, so it isn't read at all: it's worked out from the headers when the load order
//! changes (`Saves::compared`, keyed by `Mods::revision`).
//!
//! Made-up mods get made-up saves, built from the mods on show, so the screen can be seen and
//! snapped without a game. Only an installed game's saves are ever read, and RimHub never writes
//! to them: "use this save's mods" changes the load order in RimHub, one undo step, and the game
//! gets it only on Save.

use crate::language::tr;
use crate::{tr, tr_n};
use std::cell::{Ref, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{LazyLock, Mutex};

use rimstack_core::rimworld::saves::{self as core, Compared, Header, Verdict};
use rimstack_core::rimworld::{id, savemods};
use rune::TextEdit;

use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::Side;

/// From this many saves on, the list gets a filter box (as in RimStack).
pub const FILTER_FROM: usize = 12;
/// Missing and added mods listed before "N more".
pub const LISTED: usize = 8;

/// A faction name may be reused or renamed. Only group when the world and starting
/// tile both identify the run. Keep the fields separate so delimiters in seeds are safe.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct ColonyKey {
    seed: String,
    random: String,
    tile: String,
}

fn identity(facts: &crate::stats::read::Facts) -> Option<ColonyKey> {
    let part = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty() && v.len() <= 256)
            .map(str::to_owned)
    };
    let tile = part(&facts.start_tile)?;
    let mut parts = tile.split(',');
    parts.next()?.parse::<u32>().ok()?;
    if let Some(layer) = parts.next() {
        layer.parse::<u32>().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(ColonyKey {
        seed: part(&facts.seed)?,
        random: part(&facts.random_value)?,
        tile,
    })
}

/// The most of a save read for its colony. The world sits after the game's own lists, several
/// megabytes into a save with many mods; the parser stops where the maps start, so this only
/// bounds a file that isn't laid out as the game writes it.
const COLONY_MOST: u64 = 64 * 1024 * 1024;

type Found = Option<(ColonyKey, Option<String>)>;
/// A save as it was when read: its path, time and size.
type SaveAsRead = (PathBuf, u64, u64);

/// Which colony the save at `path` is, kept by its time and size so that an autosave doesn't
/// make every other save be read again.
fn colony(path: &Path, modified: u64, bytes: u64) -> Found {
    static KEPT: LazyLock<Mutex<HashMap<SaveAsRead, Found>>> = LazyLock::new(Default::default);
    let key = (path.to_owned(), modified, bytes);
    if let Some(found) = KEPT.lock().ok()?.get(&key) {
        return found.clone();
    }
    let found = read_colony(path);
    KEPT.lock().ok()?.insert(key, found.clone());
    found
}

/// Reads the save up to its maps, on the saves worker. An unsupported or cut-off file stays
/// selectable on its own.
fn read_colony(path: &Path) -> Found {
    use crate::stats::read::{Limits, parse};
    use std::io::{BufReader, Read as _};
    let file = core::opened(path).ok()?.take(COLONY_MOST);
    let facts = parse(
        BufReader::with_capacity(256 * 1024, file),
        Limits { maps: 0 },
    )
    .ok()?
    .facts;
    let key = identity(&facts)?;
    Some((
        key,
        facts
            .colony
            .filter(|n| !n.trim().is_empty() && n.len() <= 256),
    ))
}

/// One save as read: the mods it was played with and, with the RimSaves mod, its facts and
/// picture.
#[derive(Clone, Debug)]
pub struct Save {
    colony: Option<ColonyKey>,
    /// The file's name without `.rws`, as the game shows it (RimSaves' folder prefix included).
    pub file: String,
    /// RimSaves' folder (`Default` without it) and the name within it.
    pub folder: String,
    pub name: String,
    /// `None` for a made-up save.
    pub path: Option<PathBuf>,
    /// Seconds since 1970.
    pub modified: u64,
    pub bytes: u64,
    pub header: Result<Header, String>,
    pub facts: Vec<(&'static str, String)>,
    pub preview: Option<PathBuf>,
    /// The versions UI Rethemed - Saves kept when this save was saved over.
    pub backups: Option<savemods::Backups>,
}

impl Save {
    pub fn colony_name(&self) -> Option<&str> {
        self.facts
            .iter()
            .find(|(k, _)| *k == "Colony")
            .map(|(_, v)| v.as_str())
    }

    pub fn seed(&self) -> Option<&str> {
        self.colony.as_ref().map(|c| c.seed.as_str())
    }

    /// The colony this save belongs to: the same world and starting tile in one folder. A save
    /// that names no such identity is a colony of its own.
    pub fn group(&self) -> String {
        match &self.colony {
            Some(key) => format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}",
                self.folder, key.seed, key.random, key.tile
            ),
            None => format!("\u{1e}{}", self.file),
        }
    }
}

/// What one read found.
#[derive(Debug, Default)]
pub struct Read {
    /// Newest first.
    pub saves: Vec<Save>,
    /// RimSaves' folders, in its order, then any other a save names.
    pub folders: Vec<String>,
    /// The folder RimSaves saves into now.
    pub current_folder: Option<String>,
    /// The RimSaves mod has been used: folders are worth showing.
    pub rimsaves: bool,
    /// The folder the saves are in; `None` for made-up saves.
    pub dir: Option<PathBuf>,
}

impl Read {
    /// Blocks on the disk: the game's `Saves` folder under its settings folder.
    pub fn of_game(settings: &Path) -> Read {
        let dir = settings.join("Saves");
        let saves: Vec<Save> = core::list(&dir)
            .into_iter()
            .map(|save| {
                let (folder, name) = savemods::split(&save.name);
                let mut facts = savemods::facts(&savemods::meta(settings, &save.name));
                let colony = save
                    .header
                    .as_ref()
                    .ok()
                    .and_then(|_| colony(&save.path, save.modified, save.bytes))
                    .map(|(key, name)| {
                        if let Some(name) = name
                            && !facts.iter().any(|(k, _)| *k == "Colony")
                        {
                            facts.push(("Colony", name));
                        }
                        key
                    });
                Save {
                    colony,
                    folder: folder.to_string(),
                    name: name.to_string(),
                    facts,
                    preview: savemods::preview(settings, &save.name),
                    backups: savemods::backups(settings, &save.name),
                    header: save.header.map_err(|e| e.to_string()),
                    path: Some(save.path),
                    modified: save.modified,
                    bytes: save.bytes,
                    file: save.name,
                }
            })
            .collect();
        let kept = savemods::settings(settings);
        let mut folders = kept.as_ref().map_or(Vec::new(), |s| s.folders.clone());
        for save in &saves {
            if !folders.contains(&save.folder) {
                folders.push(save.folder.clone());
            }
        }
        Read {
            saves,
            folders,
            rimsaves: kept.is_some(),
            current_folder: kept.map(|s| s.current),
            dir: Some(dir),
        }
    }
}

/// What a save is said to be, on its row and at the top of the comparison.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub verdict: Option<Verdict>,
    pub not_installed: usize,
    pub not_active: usize,
    pub added: usize,
    pub reordered: bool,
    pub other_game: bool,
}

impl Said {
    pub fn of(compared: Option<&Compared>) -> Said {
        let Some(c) = compared else {
            return Said {
                verdict: Some(Verdict::Unreadable),
                ..Said::default()
            };
        };
        let not_installed = c.missing.iter().filter(|m| !m.installed).count();
        Said {
            verdict: Some(c.verdict()),
            not_installed,
            not_active: c.missing.len() - not_installed,
            added: c.added.len(),
            reordered: c.reordered,
            other_game: c.other_game,
        }
    }

    /// "Use this save's mods" changes something: the save can be read and differs.
    pub fn usable(&self) -> bool {
        matches!(self.verdict, Some(Verdict::Breaks | Verdict::Differs))
    }

    /// One sentence, as RimStack says it.
    pub fn sentence(&self) -> String {
        match self.verdict {
            None | Some(Verdict::Unreadable) => crate::language::tr("Can't be read").into(),
            Some(Verdict::Same) => {
                crate::language::tr("Same mods, same order as the load order").into()
            }
            Some(Verdict::Differs) => {
                crate::language::tr("Loads with the current load order").into()
            }
            Some(Verdict::Breaks) => {
                let missing = self.not_installed + self.not_active;
                let mut parts = Vec::new();
                if missing > 0 {
                    parts.push(missing_said(missing, self.not_installed));
                }
                if self.other_game {
                    parts.push(crate::language::tr("saved with another game version").into());
                }
                let said = parts.join("; ");
                let mut chars = said.chars();
                chars
                    .next()
                    .map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
            }
        }
    }
}

impl Said {
    /// `sentence` in the language on screen, for the verdict box and the row's label. The
    /// English `sentence` stays for `--describe`.
    pub fn shown(&self) -> String {
        match self.verdict {
            None | Some(Verdict::Unreadable) => tr("Can't be read").into(),
            Some(Verdict::Same) => tr("Same mods, same order as the load order").into(),
            Some(Verdict::Differs) => tr("Loads with the current load order").into(),
            Some(Verdict::Breaks) => {
                let missing = self.not_installed + self.not_active;
                let mut parts = Vec::new();
                if missing > 0 {
                    parts.push(missing_shown(missing, self.not_installed));
                }
                if self.other_game {
                    parts.push(tr("saved with another game version").into());
                }
                let said = parts.join("; ");
                let mut chars = said.chars();
                chars
                    .next()
                    .map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
            }
        }
    }
}

/// `missing_said` in the language on screen.
fn missing_shown(missing: usize, not_installed: usize) -> String {
    let head = tr_n!(missing, "{} mod missing", "{} mods missing");
    match (not_installed, missing - not_installed) {
        (_, 0) => tr!("{}, not installed", head),
        (0, _) => tr!("{}, not active", head),
        (absent, inactive) => tr!(
            "{}: {} not installed, {} not active",
            head,
            absent,
            inactive
        ),
    }
}

/// Each mod the save lacks counted once, with why it's lacking.
pub fn missing_said(missing: usize, not_installed: usize) -> String {
    let head = crate::tr_n!(missing, "{} mod missing", "{} mods missing");
    match (not_installed, missing - not_installed) {
        (_, 0) => crate::tr!("{}, not installed", head),
        (0, _) => crate::tr!("{}, not active", head),
        (absent, inactive) => crate::tr!(
            "{}: {} not installed, {} not active",
            head,
            absent,
            inactive
        ),
    }
}

/// `(Mods::revision, Saves::revision)`: what a comparison was worked out for.
/// The load order's, the saves', and how many Workshop names are in use (they name mods that
/// aren't installed).
type Revisions = (u64, u64, usize);

/// A read-only view of the indexed recordings. A matching seed is a hint, not a map ID.
#[derive(Default)]
pub struct Gallery {
    pub colony: Option<String>,
    pub frame: usize,
}

pub fn recordings<'a>(
    app: &'a App,
    save: &Save,
) -> impl Iterator<Item = &'a crate::timelapse::frames::Colony> {
    let seed = save.seed().map(str::to_owned);
    app.timelapse
        .found
        .iter()
        .flat_map(|found| &found.colonies)
        .filter(move |c| seed.as_deref().is_none_or(|seed| c.seed == seed))
}

/// The newest recorded picture of the whole map of this save's world. A save that names no
/// world has none: another colony's map is never shown as its own.
pub fn map_picture(app: &App, save: &Save) -> Option<PathBuf> {
    save.seed()?;
    let keep = app.timelapse.keep_reloaded;
    recordings(app, save).find_map(|c| c.shown(keep).last().map(|f| c.folder.join(&f.file)))
}

fn gallery(
    app: &mut App,
    open: bool,
    colony: Option<&str>,
    frame: Option<usize>,
) -> Result<String, String> {
    if !open {
        app.saves.gallery = None;
        return Ok(String::new());
    }
    let save = app.saves.chosen().ok_or_else(|| tr("Pick a save first"))?;
    let selection = if let Some(id) = colony {
        let map = recordings(app, save)
            .find(|c| c.id == id)
            .ok_or_else(|| tr("Recording not found for this save"))?;
        let count = map.shown(app.timelapse.keep_reloaded).count();
        let at = frame.unwrap_or_else(|| count.saturating_sub(1));
        if at >= count {
            return Err(tr("Frame unavailable").into());
        }
        Gallery {
            colony: Some(id.to_owned()),
            frame: at,
        }
    } else {
        if frame.is_some() {
            return Err(tr("Choose a recording first").into());
        }
        if app.timelapse.found.is_none() {
            crate::timelapse::gallery_scan(app);
        }
        Gallery::default()
    };
    app.saves.gallery = Some(selection);
    app.show(Screen::Saves);
    Ok(String::new())
}

/// The screen's state.
#[derive(Default)]
pub struct Saves {
    pub gallery: Option<Gallery>,
    pub read: Option<Read>,
    /// Bumped when what's read or shown changes, so the list re-keys only then.
    pub revision: u64,
    /// Indices into `read.saves` that the folder and the filter let through.
    pub shown: Vec<usize>,
    /// One-based position and visible count, keyed by the original save index.
    positions: Vec<(usize, usize)>,
    /// Index into `read.saves`.
    pub selected: Option<usize>,
    /// The colony (see [`Save::group`]) open on the screen; `None` shows every colony.
    pub colony: Option<String>,
    pub filter: TextEdit,
    /// RimSaves' folder on show; empty shows every one.
    pub folder: String,
    /// Lists every missing and added mod rather than the first few.
    pub show_all: bool,
    /// The name to keep the selected save's mods under, as a list.
    pub list_name: TextEdit,
    /// Mods the last used save names that aren't installed.
    pub left_out: Vec<String>,
    reading: Option<Receiver<Read>>,
    /// The newest save being copied aside.
    pub backing: Option<Receiver<Result<String, String>>>,
    /// Where save backups go when not the data folder's (tests).
    pub backups_at: Option<std::path::PathBuf>,
    /// Each save compared with the load order, for `(Mods::revision, Saves::revision)`.
    compared: RefCell<Option<(Revisions, Vec<Option<Compared>>)>>,
}

impl Saves {
    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    pub fn get(&self, at: usize) -> Option<&Save> {
        self.read.as_ref()?.saves.get(at)
    }

    pub fn chosen(&self) -> Option<&Save> {
        self.get(self.selected?)
    }

    pub fn len(&self) -> usize {
        self.read.as_ref().map_or(0, |r| r.saves.len())
    }

    /// Saves in the folder on show, before the filter: the filter box shows from `FILTER_FROM`.
    pub fn in_folder(&self) -> usize {
        self.read.as_ref().map_or(0, |r| {
            r.saves
                .iter()
                .filter(|s| self.folder.is_empty() || s.folder == self.folder)
                .count()
        })
    }

    /// Lands a read, keeping the selection on the same file.
    fn landed(&mut self, read: Read) -> String {
        let was = self.chosen().map(|s| s.file.clone());
        let n = read.saves.len();
        if !self.folder.is_empty() && !read.folders.contains(&self.folder) {
            self.folder.clear();
        }
        self.read = Some(read);
        self.revision += 1;
        self.refilter();
        self.selected = was
            .and_then(|file| self.find_file(&file))
            .or_else(|| self.shown.first().copied());
        tr_n!(n, "{} save read", "{} saves read")
    }

    fn find_file(&self, file: &str) -> Option<usize> {
        let read = self.read.as_ref()?;
        read.saves.iter().position(|s| s.file == file)
    }

    /// A save by its file name or its shown name, case-blind; the selected one without a name.
    fn find(&self, name: Option<&str>) -> Result<usize, String> {
        let read = self
            .read
            .as_ref()
            .ok_or_else(|| tr("No saves are read yet"))?;
        let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
            return self.selected.ok_or_else(|| tr("Pick a save first").into());
        };
        let lower = name.to_lowercase();
        read.saves
            .iter()
            .position(|s| s.file.to_lowercase() == lower)
            .or_else(|| {
                read.saves
                    .iter()
                    .position(|s| s.name.to_lowercase() == lower)
            })
            .ok_or_else(|| tr!("No save is named {}", format!("{name:?}")))
    }

    pub fn position(&self, at: usize) -> (usize, usize) {
        self.positions.get(at).copied().unwrap_or((0, 0))
    }

    fn refilter(&mut self) {
        self.gallery = None;
        let wanted = self.filter.text.trim().to_lowercase();
        self.shown.clear();
        self.positions.clear();
        if let Some(read) = &self.read {
            self.positions.resize(read.saves.len(), (0, 0));
            // The first file seen in each group is its newest. Keep that group order
            // without reordering the backing files used by restore, backup and comparison.
            let mut indices = HashMap::new();
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for (at, save) in read.saves.iter().enumerate() {
                if !self.folder.is_empty() && save.folder != self.folder {
                    continue;
                }
                if !wanted.is_empty()
                    && !save.name.to_lowercase().contains(&wanted)
                    && !save
                        .colony_name()
                        .is_some_and(|n| n.to_lowercase().contains(&wanted))
                {
                    continue;
                }
                let group = match &save.colony {
                    Some(key) => *indices.entry((&save.folder, key)).or_insert(groups.len()),
                    None => groups.len(),
                };
                if group == groups.len() {
                    groups.push(Vec::new());
                }
                groups[group].push(at);
            }
            for group in groups {
                for (i, &at) in group.iter().enumerate() {
                    self.positions[at] = (i + 1, group.len());
                    self.shown.push(at);
                }
            }
        }
        self.revision += 1;
    }

    /// Lands a finished read; the sentence for the status bar when one landed.
    pub fn poll(&mut self) -> Option<String> {
        let rx = self.reading.as_ref()?;
        let read = rx.try_recv().ok()?;
        self.reading = None;
        Some(self.landed(read))
    }
}

/// The installed mods `ids` name, in order, and the ids that aren't installed.
pub(crate) fn installed_order(app: &App, ids: &[String]) -> (Vec<u32>, Vec<String>) {
    let found = by_id(app);
    let (mut order, mut left_out) = (Vec::new(), Vec::new());
    for id in ids {
        match uid_of(&found, id) {
            Some(uid) if !order.contains(&uid) => order.push(uid),
            Some(_) => {}
            None => left_out.push(id.clone()),
        }
    }
    (order, left_out)
}

/// Every mod by the ID a save names it by: its package ID folded, the load order first.
fn by_id(app: &App) -> HashMap<String, u32> {
    let mut found = HashMap::new();
    for side in [Side::Active, Side::Inactive] {
        for &uid in app.mods.list(side) {
            if let Some(m) = app.mods.get(uid) {
                found.entry(crate::lists::id_of(m)).or_insert(uid);
            }
        }
    }
    found
}

/// The uid a save's mod ID names, `_steam` copies included.
fn uid_of(found: &HashMap<String, u32>, saved: &str) -> Option<u32> {
    found
        .get(&id::fold(saved))
        .or_else(|| found.get(&id::split_steam(saved).0))
        .copied()
}

/// Each save compared with the load order as it is now, worked out again only when the load
/// order or the saves change.
pub fn compared(app: &App) -> Ref<'_, Vec<Option<Compared>>> {
    let key = (
        app.mods.revision(),
        app.saves.revision,
        app.mods.workshop_names_len(),
    );
    let stale = !matches!(&*app.saves.compared.borrow(), Some((k, _)) if *k == key);
    if stale {
        let all = work_out(app);
        *app.saves.compared.borrow_mut() = Some((key, all));
    }
    Ref::map(app.saves.compared.borrow(), |c| {
        &c.as_ref().expect("worked out above").1
    })
}

fn work_out(app: &App) -> Vec<Option<Compared>> {
    let Some(read) = &app.saves.read else {
        return Vec::new();
    };
    let list: Vec<String> = app
        .mods
        .list(Side::Active)
        .iter()
        .filter_map(|&u| app.mods.get(u))
        .map(crate::lists::id_of)
        .collect();
    let names: HashMap<String, String> = by_id(app)
        .into_iter()
        .filter_map(|(key, uid)| Some((key, app.mods.get(uid)?.name.clone())))
        .collect();
    let name_of = |key: &str| names.get(key).cloned();
    let game = app.mods.current_game();
    read.saves
        .iter()
        .map(|save| {
            let header = save.header.as_ref().ok()?;
            let mut compared = Compared::of(header, &list, &game, &name_of);
            // A mod that isn't installed and that the save kept no name for: the Workshop's
            // name for it, when its database knows the ID (`missing` is in `compare`'s order).
            let at = rimstack_core::rimworld::saves::compare(&header.mod_ids, &list).missing;
            for (lacking, &i) in compared.missing.iter_mut().zip(&at) {
                let kept = header
                    .mod_names
                    .get(i)
                    .is_some_and(|n| !n.trim().is_empty());
                if !lacking.installed && !kept {
                    lacking.name = app.mods.missing_name(&header.mod_ids[i]);
                }
            }
            Some(compared)
        })
        .collect()
}

/// What the selected (or `at`) save is said to be.
pub fn said(app: &App, at: usize) -> Said {
    Said::of(compared(app).get(at).and_then(Option::as_ref))
}

/// Starts reading the saves if nothing is read or reading: when the Saves screen shows.
pub fn wanted(app: &mut App) {
    if app.saves.read.is_none() && !app.saves.is_reading() {
        let _ = read(app);
    }
}

/// Reads the installed game's saves (on a thread with a window), or makes up some for made-up
/// mods.
fn read(app: &mut App) -> Result<String, String> {
    if app.saves.is_reading() {
        return Err(tr("Already reading the saves").into());
    }
    let Some(game) = &app.game else {
        let made_up = made_up(app);
        return Ok(app.saves.landed(made_up));
    };
    let settings = game.settings_dir();
    match &app.waker {
        Some(waker) => {
            let (tx, rx) = channel();
            let waker = waker.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Read::of_game(&settings));
                waker();
            });
            app.saves.reading = Some(rx);
            Ok(tr("Reading the saves…").into())
        }
        None => {
            let read = Read::of_game(&settings);
            Ok(app.saves.landed(read))
        }
    }
}

/// Handles the saves actions for `App::run`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    if !matches!(action, Action::SavesRead) {
        wanted(app);
    }
    Ok(match action {
        Action::SavesGallery {
            open,
            colony,
            frame,
        } => return gallery(app, *open, colony.as_deref(), *frame),
        Action::SavesOpenMap { name } => {
            let save = app
                .saves
                .read
                .as_ref()
                .and_then(|r| r.saves.iter().find(|s| s.file == *name))
                .ok_or_else(|| crate::tr!("There is no save named {}", name))?;
            let picture = map_picture(app, save)
                .ok_or_else(|| tr("There is no recorded picture of this map").to_owned())?;
            app.opening.push(crate::info::Opening::Folder(picture));
            tr("Opened the map picture").into()
        }
        Action::SavesRead => {
            app.show(Screen::Saves);
            return read(app);
        }
        Action::SavesSelect { name } => {
            let at = app.saves.find(Some(name))?;
            app.show(Screen::Saves);
            // A save hidden by the filter or the folder is shown again.
            if !app.saves.shown.contains(&at) {
                app.saves.filter = TextEdit::new("");
                app.saves.folder.clear();
                app.saves.refilter();
            }
            app.saves.gallery = None;
            app.saves.selected = Some(at);
            app.saves.show_all = false;
            // Its colony opens, so its saves are on the list beside the comparison.
            app.saves.colony = app.saves.get(at).map(Save::group);
            app.saves.revision += 1;
            let save = &app.saves.read.as_ref().map(|r| &r.saves[at]);
            let name = save.map_or(String::new(), |s| s.name.clone());
            tr!("{}: {}", name, said(app, at).shown())
        }
        Action::SavesFilter { text } => {
            if app.saves.filter.text != *text {
                app.saves.filter = TextEdit::new(text.as_str());
            }
            app.saves.refilter();
            let selected_shown = app
                .saves
                .selected
                .is_some_and(|at| app.saves.shown.contains(&at));
            if !selected_shown {
                app.saves.selected = app.saves.shown.first().copied();
            }
            let n = app.saves.shown.len();
            tr_n!(n, "{} save shown", "{} saves shown")
        }
        Action::SavesFolder { folder } => {
            let folder = folder.trim();
            let known = app
                .saves
                .read
                .as_ref()
                .is_some_and(|r| r.folders.iter().any(|f| f == folder));
            if !folder.is_empty() && !known {
                return Err(tr!(
                    "There's no save folder named {}",
                    format!("{folder:?}")
                ));
            }
            app.saves.folder = folder.to_string();
            app.saves.refilter();
            app.saves.selected = app.saves.shown.first().copied();
            match folder {
                "" => tr("Saves in every folder").into(),
                f => tr!("Saves in {}", f),
            }
        }
        Action::SavesOverview => {
            app.saves.colony = None;
            app.saves.revision += 1;
            tr("All colonies").into()
        }
        Action::SavesShowAll { on } => {
            app.saves.show_all = *on;
            match on {
                true => tr("Every missing and added mod listed").into(),
                false => tr!("The first {} missing and added mods listed", LISTED),
            }
        }
        Action::SavesUseList { name } => return use_list(app, name.as_deref()),
        Action::SavesKeepList { name, save } => {
            let at = app.saves.find(save.as_deref())?;
            let save = app
                .saves
                .get(at)
                .cloned()
                .ok_or_else(|| tr("No such save"))?;
            let header = save
                .header
                .as_ref()
                .map_err(|why| tr!("{} can't be read: {}", save.name, why))?;
            let ids: Vec<String> = header
                .mod_ids
                .iter()
                .map(|id| id::split_steam(id).0)
                .collect();
            let n = ids.len();
            let waker = app.waker.clone();
            app.lists.keep(name, ids, waker.as_ref())?;
            app.saves.list_name = TextEdit::new("");
            crate::tr_count!(
                n,
                "Kept {}'s {} mod as the list {}",
                "Kept {}'s {} mods as the list {}",
                save.name,
                n,
                format!("{:?}", name.trim())
            )
        }
        Action::SavesOpenFolder => {
            let dir = app.saves.read.as_ref().and_then(|r| r.dir.clone()).ok_or_else(|| tr("These are made-up saves: there's no folder to open (start with --installed)"))?;
            app.opening.push(crate::info::Opening::Folder(dir));
            tr("Opened the saves folder").into()
        }
        Action::SavesOpenBackups => {
            let made_up = || tr("Made-up saves have no backups folder").to_owned();
            let game = app.game.as_ref().ok_or_else(made_up)?;
            let dir = match &app.saves.backups_at {
                Some(at) => at.clone(),
                None => crate::play::save_backups(&game.home)?,
            };
            app.opening.push(crate::info::Opening::Folder(dir));
            tr("Opened the save backups folder").into()
        }
        Action::SavesOpenVersions { name } => {
            if app.saves.read.as_ref().is_none_or(|r| r.dir.is_none()) {
                return Err(tr("Made-up saves have no earlier versions folder").into());
            }
            let at = app.saves.find(Some(name.as_str()))?;
            let folder = app
                .saves
                .get(at)
                .and_then(|save| save.backups.as_ref())
                .map(|kept| PathBuf::from(&kept.folder))
                .ok_or_else(|| tr!("This save has no earlier versions"))?;
            app.opening.push(crate::info::Opening::Folder(folder));
            tr("Opened the earlier versions folder").into()
        }
        _ => return Err(tr("Not a saves action").into()),
    })
}

/// Puts the save's mods in the load order, in its order, as one undo step. Nothing reaches the
/// game until Save.
fn use_list(app: &mut App, name: Option<&str>) -> Result<String, String> {
    let at = app.saves.find(name)?;
    let save = app
        .saves
        .get(at)
        .cloned()
        .ok_or_else(|| tr("No such save"))?;
    let header = save
        .header
        .as_ref()
        .map_err(|why| tr!("{} can't be read: {}", save.name, why))?;
    let found = by_id(app);
    let (mut order, mut left_out) = (Vec::new(), Vec::new());
    for (n, saved) in header.mod_ids.iter().enumerate() {
        match uid_of(&found, saved) {
            Some(uid) if !order.contains(&uid) => order.push(uid),
            Some(_) => {}
            None => left_out.push(
                header
                    .mod_names
                    .get(n)
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(|| app.mods.missing_name(saved)),
            ),
        }
    }
    app.saves.selected = Some(at);
    if order.is_empty() {
        return Err(tr!(
            "None of the {} mods {} was played with is installed",
            header.mod_ids.len(),
            save.name
        ));
    }
    app.saves.left_out = left_out.clone();
    if !app.mods.replace_active(order.clone()) {
        return Ok(tr!(
            "The load order already has {}'s mods, in its order",
            save.name
        ));
    }
    app.sort = None;
    app.dep_prompt = None;
    // The load order, its Save and its undo are on the Mods screen, as in RimStack.
    app.show(Screen::Mods);
    app.selected = order.first().copied();
    let n = order.len();
    let mut said = crate::tr_count!(
        n,
        "Load order set to {}'s {} mod (undo takes it back; Save writes it)",
        "Load order set to {}'s {} mods (undo takes it back; Save writes it)",
        save.name,
        n
    );
    if !left_out.is_empty() {
        let shown: Vec<&str> = left_out.iter().take(3).map(String::as_str).collect();
        let more = left_out.len().saturating_sub(3);
        said += &tr_n!(
            left_out.len(),
            ". {} is not installed: {}{}",
            ". {} are not installed: {}{}",
            shown.join(", "),
            if more > 0 {
                tr!(" and {} more", more)
            } else {
                String::new()
            }
        );
    }
    Ok(said)
}

/// Seconds since 1970, now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Made-up saves for made-up mods, each showing one thing the screen tells apart: the same
/// mods, mods not active, mods not installed, another order, another game version, and a file
/// that can't be read. Built from the mods on show, so names and counts match the lists.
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
    let older = match game.split_once('.') {
        Some((major, minor)) => {
            let minor: u32 = minor.parse().unwrap_or(1);
            format!("{major}.{}", minor.saturating_sub(1))
        }
        None => game.clone(),
    };
    let header = |mods: &[(String, String)], version: &str| -> Result<Header, String> {
        Ok(Header {
            game_version: Some(format!("{version}.4633 rev1260")),
            mod_ids: mods.iter().map(|(id, _)| id.clone()).collect(),
            mod_names: mods.iter().map(|(_, n)| n.clone()).collect(),
        })
    };
    let now = now();
    let hours = |h: u64| now.saturating_sub(h * 3_600);
    let swap = |mods: &mut Vec<(String, String)>, a: usize, b: usize| {
        if a < mods.len() && b < mods.len() {
            mods.swap(a, b);
        }
    };

    // Two mods dropped since, three now inactive added.
    let mut valley = active.clone();
    for at in [7, 3] {
        if at < valley.len() {
            valley.remove(at);
        }
    }
    for (n, m) in spare.iter().skip(40).take(3).enumerate() {
        let at = (5 + n * 9).min(valley.len());
        valley.insert(at, m.clone());
    }
    // Two mods that were never installed, one now inactive, and an order changed since.
    let mut ashfall = active.clone();
    let gone = [
        ("madeup.rimfeller", "Rimfeller"),
        ("madeup.glitter_tech", "Glitter Tech"),
    ];
    for (n, (id, name)) in gone.iter().enumerate() {
        let at = (10 + n * 14).min(ashfall.len());
        ashfall.insert(at, (id.to_string(), name.to_string()));
    }
    if let Some(m) = spare.get(90) {
        ashfall.push(m.clone());
    }
    swap(&mut ashfall, 2, 6);
    // The same mods in another order.
    let mut tundra = active.clone();
    swap(&mut tundra, 1, 4);
    swap(&mut tundra, 12, 20);
    // An older game, with fewer mods than now.
    let homestead: Vec<_> = active.iter().take(active.len() * 3 / 5).cloned().collect();

    let fact = |pairs: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
        pairs.iter().map(|(k, v)| (*k, v.to_string())).collect()
    };
    let kept = |name: &str, saved: &[&str]| {
        Some(savemods::Backups {
            folder: format!("UIRethemedSaves/Backups/{name}"),
            saved: saved.iter().map(|s| (*s).to_string()).collect(),
        })
    };
    let save = |name: &str, at: u64, bytes: u64, header, facts, backups| Save {
        colony: None,
        file: name.to_string(),
        folder: savemods::DEFAULT_FOLDER.to_string(),
        name: name.to_string(),
        path: None,
        modified: at,
        bytes,
        header,
        facts,
        preview: None,
        backups,
    };
    let saves = vec![
        save(
            "Hollow Creek",
            hours(2),
            19_293_798,
            header(&active, &game),
            fact(&[
                ("Colony", "Hollow Creek"),
                ("Colonists", "7"),
                ("Storyteller", "Cassandra Classic"),
                ("Difficulty", "Strive to survive"),
                ("Scenario", "Crashlanded"),
            ]),
            kept("Hollow Creek", &["2026-12-12 09:14", "2026-12-10 18:02"]),
        ),
        save(
            "Iron Valley",
            hours(27),
            24_117_248,
            header(&valley, &game),
            fact(&[
                ("Colony", "Iron Valley"),
                ("Colonists", "12"),
                ("Storyteller", "Randy Random"),
            ]),
            kept(
                "Iron Valley",
                &["2026-12-11 21:40", "2026-12-08 03:17", "2026-12-04 19:55"],
            ),
        ),
        save(
            "Ashfall Outpost",
            hours(4 * 24 + 3),
            31_876_710,
            header(&ashfall, &game),
            Vec::new(),
            kept("Ashfall Outpost", &["2026-12-13 06:28"]),
        ),
        save(
            "Tundra Run",
            hours(12 * 24),
            15_938_355,
            header(&tundra, &game),
            Vec::new(),
            None,
        ),
        save(
            "Old Homestead",
            hours(95 * 24),
            41_418_752,
            header(&homestead, &older),
            Vec::new(),
            None,
        ),
        save(
            "Autosave-3",
            hours(96 * 24),
            2_097_152,
            Err("no mod list at the start of the file".into()),
            Vec::new(),
            None,
        ),
    ];
    Read {
        saves,
        folders: vec![savemods::DEFAULT_FOLDER.to_string()],
        current_folder: None,
        rimsaves: false,
        dir: None,
    }
}

/// `--describe`'s view of the screen.
pub fn describe(app: &App) -> serde_json::Value {
    use serde_json::json;
    let Some(read) = &app.saves.read else {
        return json!({ "read": false, "reading": app.saves.is_reading() });
    };
    let compared = compared(app);
    let saves: Vec<_> = app
        .saves
        .shown
        .iter()
        .take(40)
        .filter_map(|&at| {
            let s = read.saves.get(at)?;
            let c = compared.get(at).and_then(Option::as_ref);
            let said = Said::of(c);
            Some(json!({
                "colony":s.colony_name(), "group_position":app.saves.position(at),
                "file": s.file, "name": s.name, "folder": s.folder, "modified": s.modified,
                "megabytes": (s.bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0,
                "game_version": c.map(|c| c.game_version.clone()),
                "mods": c.map(|c| c.mods),
                "said": said.sentence(),
                "not_installed": said.not_installed, "not_active": said.not_active,
                "added": said.added, "reordered": said.reordered, "other_game": said.other_game,
                "usable": said.usable(),
                "problem": s.header.as_ref().err(),
                "earlier_versions": s.backups.as_ref().map(|b| b.saved.clone()),
            }))
        })
        .collect();
    json!({
        "read": true,
        "made_up": read.dir.is_none(),
        "gallery":app.saves.gallery.as_ref().map(|gallery|json!({
            "selected":gallery.colony,"frame":gallery.frame,
            "maps":app.saves.chosen().map(|save|recordings(app,save).map(|c|json!({"id":c.id,"map":c.map,"frames":c.shown(app.timelapse.keep_reloaded).count()})).collect::<Vec<_>>())
        })),
        "count": read.saves.len(),
        "shown": app.saves.shown.len(),
        "filter": app.saves.filter.text,
        "folder": app.saves.folder,
        "folders": if read.rimsaves { read.folders.clone() } else { Vec::new() },
        "selected": app.saves.chosen().map(|s| s.file.clone()),
        "left_out": app.saves.left_out,
        "saves": saves,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Game;
    use crate::model::Mods;
    use rimstack_core::mods::demo;
    use rimstack_core::mods::library::Library;

    /// 50 active and 350 inactive made-up mods.
    fn app() -> App {
        let (mut active, mut inactive) = (Vec::new(), Vec::new());
        for (i, m) in demo::generate(400).into_iter().enumerate() {
            if i % 8 < 1 {
                active.push(m)
            } else {
                inactive.push(m)
            }
        }
        App::with(Mods::new(active, inactive), "test")
    }

    #[test]
    fn recording_browser_is_read_only_and_validates_map_and_frame() {
        let mut a = app();
        a.apply(&Action::SavesRead).unwrap();
        a.timelapse.found = Some(crate::timelapse::frames::made_up());
        let action = |colony: Option<String>, frame| Action::SavesGallery {
            open: true,
            colony,
            frame,
        };
        a.apply(&action(None, None)).unwrap();
        assert!(a.saves.gallery.as_ref().unwrap().colony.is_none());
        assert_eq!(recordings(&a, a.saves.chosen().unwrap()).count(), 2);
        let selected = a.saves.selected.unwrap();
        a.saves.read.as_mut().unwrap().saves[selected].colony = Some(ColonyKey {
            seed: "Greenseed".into(),
            random: "4".into(),
            tile: "0,1234".into(),
        });
        let found = a.timelapse.found.as_ref().unwrap();
        let id = found.colonies[0].id.clone();
        let other = found.colonies[1].id.clone();
        let count = found.colonies[0].shown(false).count();
        assert!(a.apply(&action(Some(other), None)).is_err());
        assert!(a.apply(&action(None, Some(1))).is_err());
        a.apply(&action(Some(id.clone()), None)).unwrap();
        assert_eq!(a.saves.gallery.as_ref().unwrap().frame, count - 1);
        assert!(a.apply(&action(Some(id.clone()), Some(count))).is_err());
        a.apply(&action(Some(id), Some(0))).unwrap();
        assert_eq!(a.saves.gallery.as_ref().unwrap().frame, 0);
        assert!(a.timelapse.projects.is_empty() && a.timelapse.editor.is_none());
        a.apply(&Action::SavesSelect {
            name: "Iron Valley".into(),
        })
        .unwrap();
        assert!(a.saves.gallery.is_none());
    }

    #[test]
    fn groups_only_matching_world_tile_and_folder_and_preserves_file_indices() {
        let mut read = made_up(&app());
        let key = ColonyKey {
            seed: "test".into(),
            random: "42".into(),
            tile: "17".into(),
        };
        for at in [0, 2, 3, 4] {
            read.saves[at].colony = Some(key.clone());
        }
        read.saves[3].folder = "Another".into();
        read.saves[4].colony.as_mut().unwrap().tile = "18".into();
        let mut saves = Saves::default();
        saves.landed(read);
        assert_eq!(saves.shown, [0, 2, 1, 3, 4, 5]);
        assert_eq!(saves.position(2), (2, 2));
        assert_eq!(saves.get(2).unwrap().name, "Ashfall Outpost");
        saves.filter = TextEdit::new("Ashfall");
        saves.refilter();
        assert_eq!(saves.shown, [2]);
        assert_eq!(saves.position(2), (1, 1));
    }

    #[test]
    fn colony_metadata_requires_a_complete_identity() {
        use crate::stats::read::{Facts, Limits, parse};
        let xml = crate::stats::read::tests::canned("synthetic", 100, 1., 2);
        let facts = parse(xml.as_bytes(), Limits { maps: 0 }).unwrap().facts;
        assert_eq!(identity(&facts).unwrap().seed, "synthetic");
        assert!(
            identity(&Facts {
                start_tile: None,
                ..facts.clone()
            })
            .is_none()
        );
        assert!(
            identity(&Facts {
                random_value: None,
                ..facts
            })
            .is_none()
        );
    }

    fn said_of(a: &App, name: &str) -> Said {
        let at = a.saves.find(Some(name)).unwrap();
        said(a, at)
    }

    #[test]
    fn made_up_saves_show_each_verdict_and_follow_the_load_order() {
        let mut a = app();
        a.apply(&Action::Screen {
            screen: Screen::Saves,
        })
        .unwrap();
        assert_eq!(a.saves.len(), 6, "showing the screen reads the saves");
        assert_eq!(a.saves.chosen().unwrap().name, "Hollow Creek");
        assert_eq!(said_of(&a, "Hollow Creek").verdict, Some(Verdict::Same));
        let valley = said_of(&a, "iron valley");
        assert_eq!((valley.not_active, valley.added), (3, 2));
        assert_eq!(valley.verdict, Some(Verdict::Breaks));
        let ashfall = said_of(&a, "Ashfall Outpost");
        assert_eq!((ashfall.not_installed, ashfall.not_active), (2, 1));
        assert!(ashfall.reordered);
        assert_eq!(
            ashfall.sentence(),
            "3 mods missing: 2 not installed, 1 not active"
        );
        let tundra = said_of(&a, "Tundra Run");
        assert_eq!(tundra.verdict, Some(Verdict::Differs));
        assert!(tundra.reordered && tundra.usable());
        assert!(said_of(&a, "Old Homestead").other_game);
        let broken = said_of(&a, "Autosave-3");
        assert_eq!(broken.verdict, Some(Verdict::Unreadable));
        assert!(!broken.usable());

        // An edit of the load order is compared again at once.
        let first = a.mods.list(Side::Active)[0];
        a.apply(&Action::Deactivate {
            name: format!("#{first}"),
        })
        .unwrap();
        let now = said_of(&a, "Hollow Creek");
        assert_eq!((now.verdict, now.not_active), (Some(Verdict::Breaks), 1));
    }

    #[test]
    fn a_mod_not_installed_that_the_save_kept_no_name_for_gets_its_workshop_name() {
        let mut a = app();
        a.apply(&Action::SavesRead).unwrap();
        let at = a.saves.find(Some("Ashfall Outpost")).unwrap();
        // The save names Glitter Tech by its package ID only.
        let header = a.saves.read.as_mut().unwrap().saves[at]
            .header
            .as_mut()
            .unwrap();
        let i = header
            .mod_ids
            .iter()
            .position(|id| id == "madeup.glitter_tech")
            .unwrap();
        header.mod_names[i] = String::new();
        a.saves.revision += 1;
        let missing = |a: &App| -> Vec<String> {
            compared(a)[at]
                .as_ref()
                .unwrap()
                .missing
                .iter()
                .filter(|l| !l.installed)
                .map(|l| l.name.clone())
                .collect()
        };
        assert_eq!(missing(&a), ["Rimfeller", "madeup.glitter_tech"]);
        let item = rimstack_core::rimworld::workshopdb::Item {
            workshop_id: "3500000123".into(),
            name: "Glitter Tech (Continued)".into(),
        };
        let names = HashMap::from([("madeup.glitter_tech".to_string(), item)]);
        a.mods.set_workshop_names(std::sync::Arc::new(names));
        assert_eq!(
            missing(&a),
            ["Rimfeller", "Glitter Tech (Continued)"],
            "the save's own name first, then the Workshop's"
        );
        a.apply(&Action::SavesUseList {
            name: Some("Ashfall Outpost".into()),
        })
        .unwrap();
        assert_eq!(a.saves.left_out, ["Rimfeller", "Glitter Tech (Continued)"]);
    }

    #[test]
    fn using_a_saves_list_is_one_undo_step_and_says_what_is_not_installed() {
        let mut a = app();
        a.apply(&Action::SavesRead).unwrap();
        let before = a.mods.list(Side::Active).to_vec();
        a.apply(&Action::SavesUseList {
            name: Some("Ashfall Outpost".into()),
        })
        .unwrap();
        assert_eq!(a.screen, Screen::Mods, "the load order is where Save is");
        assert!(
            a.notice
                .contains("2 are not installed: Rimfeller, Glitter Tech")
        );
        assert_eq!(a.saves.left_out, ["Rimfeller", "Glitter Tech"]);
        assert_eq!(a.mods.list(Side::Active).len(), before.len() + 1);
        assert_eq!(
            said_of(&a, "Ashfall Outpost").not_active,
            0,
            "the inactive mod it used is active now"
        );
        assert!(a.mods.changes() > 0, "nothing is saved to the game");
        a.apply(&Action::Undo).unwrap();
        assert_eq!(a.mods.list(Side::Active), before.as_slice());

        // Unreadable and already-same saves are refused or said, never half done.
        let err = a
            .apply(&Action::SavesUseList {
                name: Some("Autosave-3".into()),
            })
            .unwrap_err();
        assert!(err.contains("can't be read"), "{err}");
        a.apply(&Action::SavesUseList {
            name: Some("Hollow Creek".into()),
        })
        .unwrap();
        assert!(a.notice.contains("already has"), "{}", a.notice);
        assert!(
            a.apply(&Action::SavesSelect {
                name: "Nowhere".into()
            })
            .is_err()
        );
    }

    #[test]
    fn filter_select_show_all_and_keep_as_a_list() {
        let mut a = app();
        a.apply(&Action::SavesFilter { text: "run".into() })
            .unwrap();
        assert_eq!(a.saves.shown.len(), 1);
        assert_eq!(a.saves.chosen().unwrap().name, "Tundra Run");
        // Selecting a save the filter hides shows it again.
        a.apply(&Action::SavesSelect {
            name: "iron valley".into(),
        })
        .unwrap();
        assert_eq!(a.saves.shown.len(), 6);
        assert!(a.notice.starts_with("Iron Valley: 3 mods missing"));
        a.apply(&Action::SavesShowAll { on: true }).unwrap();
        assert!(a.saves.show_all);
        a.apply(&Action::SavesKeepList {
            name: "Valley run".into(),
            save: None,
        })
        .unwrap();
        let kept = a.lists.find("Valley run").unwrap();
        assert_eq!(
            kept.ids.len(),
            51,
            "50 now, less 2 dropped, plus 3 inactive"
        );
        a.apply(&Action::ListLoad {
            name: "Valley run".into(),
        })
        .unwrap();
        assert_eq!(said_of(&a, "Iron Valley").verdict, Some(Verdict::Same));
        assert!(
            a.apply(&Action::SavesFolder {
                folder: "Nowhere".into()
            })
            .is_err()
        );
        let open = a.apply(&Action::SavesOpenFolder).unwrap_err();
        assert!(open.contains("made-up"), "{open}");
    }

    const SAVE: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<savegame><meta><gameVersion>1.6.4633 rev1260</gameVersion>
<modIds><li>test.mod1</li><li>test.mod0_steam</li><li>gone.mod</li></modIds>
<modNames><li>One</li><li>Zero</li><li>Gone</li></modNames></meta><game/></savegame>";

    /// A game whose settings folder is a temp dir: saves in `Saves`, one in a RimSaves folder.
    #[test]
    fn an_installed_games_saves_are_read_from_its_folder_with_rimsaves_folders() {
        let dir = tempfile::tempdir().unwrap();
        let saves = dir.path().join("Saves");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::create_dir_all(dir.path().join("Config")).unwrap();
        std::fs::write(saves.join("Colony.rws"), SAVE).unwrap();
        std::fs::write(saves.join("Raids#§#Second.rws"), SAVE).unwrap();
        std::fs::write(saves.join("notes.txt"), "not a save").unwrap();
        std::fs::write(
            dir.path().join("Config").join("Mod_123_RimSaves.xml"),
            "<SettingsBlock><ModSettings><folders><li>Default</li><li>Raids</li></folders>\
             <curFolder>Raids</curFolder></ModSettings></SettingsBlock>",
        )
        .unwrap();
        let mut active = demo::generate(3);
        for (i, m) in active.iter_mut().enumerate() {
            m.id = format!("test.mod{i}");
        }
        let mut library = Library::default();
        library.active = active.clone();
        let mut a = App::with(Mods::new(active, Vec::new()), "test");
        a.game = Some(Game::at(dir.path().join("Config/ModsConfig.xml"), library));
        a.apply(&Action::SavesRead).unwrap();
        assert_eq!(a.saves.len(), 2);
        let read = a.saves.read.as_ref().unwrap();
        assert!(read.rimsaves);
        assert_eq!(read.folders, ["Default", "Raids"]);
        assert_eq!(read.current_folder.as_deref(), Some("Raids"));
        let colony = said_of(&a, "Colony");
        // `_steam` is the same mod; `gone.mod` isn't installed; test.mod2 was added since.
        assert_eq!((colony.not_installed, colony.not_active), (1, 0));
        assert_eq!((colony.added, colony.reordered), (1, true));
        a.apply(&Action::SavesFolder {
            folder: "Raids".into(),
        })
        .unwrap();
        assert_eq!(a.saves.shown.len(), 1);
        assert_eq!(a.saves.chosen().unwrap().name, "Second");
        a.apply(&Action::SavesUseList { name: None }).unwrap();
        assert_eq!(a.mods.list(Side::Active).len(), 2);
        assert_eq!(a.saves.left_out, ["Gone"]);
        a.apply(&Action::SavesOpenFolder).unwrap();
        assert!(
            matches!(&a.opening[..], [crate::info::Opening::Folder(f)] if *f == saves),
            "the folder is queued for the window, never opened by a test"
        );
        let backups = dir.path().join("backups");
        a.saves.backups_at = Some(backups.clone());
        a.opening.clear();
        a.apply(&Action::SavesOpenBackups).unwrap();
        assert_eq!(a.opening, [crate::info::Opening::Folder(backups)]);
    }

    #[test]
    fn ui_rethemed_saves_folders_facts_previews_and_earlier_versions_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path();
        let put = |file: &str, text: &str| {
            let file = config.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        put("Saves/Run#§#Base.rws", SAVE);
        put(
            "Config/Mod_123_UIRethemedSavesMod.xml",
            "\u{feff}<SettingsBlock><ModSettings><folders><li>Default</li><li>Run</li></folders>\
             <folder>Run</folder></ModSettings></SettingsBlock>",
        );
        put(
            "UIRethemedSaves/Notes/Run#§#Base.dat",
            "faction:New%20Hope,uirBiome:Desert,uirWealth:16643",
        );
        put("UIRethemedSaves/Previews/Run#§#Base.dat", "picture");
        let backups_of = "UIRethemedSaves/Backups/Run#§#Base";
        put(&format!("{backups_of}/2026-12-09 01.42.16.rws"), "");
        put(&format!("{backups_of}/2026-12-12 01.31.35.rws"), "");
        put(&format!("{backups_of}/2026-12-12 01.31.35.notes"), "");

        let mut a = App::with(Mods::new(Vec::new(), Vec::new()), "test");
        a.game = Some(Game::at(
            config.join("Config/ModsConfig.xml"),
            Library::default(),
        ));
        a.apply(&Action::SavesRead).unwrap();
        let read = a.saves.read.as_ref().unwrap();
        assert!(read.rimsaves);
        assert_eq!(read.folders, ["Default", "Run"]);
        assert_eq!(read.current_folder.as_deref(), Some("Run"));
        let save = &read.saves[0];
        assert_eq!(save.folder, "Run");
        assert_eq!(save.name, "Base");
        assert_eq!(
            save.facts,
            [
                ("Colony", "New Hope".to_string()),
                ("Biome", "Desert".to_string()),
                ("Wealth", "16643".to_string()),
            ]
        );
        assert_eq!(
            save.preview.as_ref(),
            Some(&config.join("UIRethemedSaves/Previews/Run#§#Base.dat"))
        );
        let kept = save.backups.as_ref().unwrap();
        assert_eq!(kept.saved, ["2026-12-12 01:31", "2026-12-09 01:42"]);
        assert_eq!(Path::new(&kept.folder), config.join(backups_of));

        a.opening.clear();
        a.apply(&Action::SavesOpenVersions {
            name: "Base".into(),
        })
        .unwrap();
        assert_eq!(
            a.opening,
            [crate::info::Opening::Folder(config.join(backups_of))]
        );

        let mut made_up = app();
        made_up.apply(&Action::SavesRead).unwrap();
        let open = made_up
            .apply(&Action::SavesOpenVersions {
                name: "Ashfall Outpost".into(),
            })
            .unwrap_err();
        assert!(open.contains("Made-up"), "{open}");
    }
}
