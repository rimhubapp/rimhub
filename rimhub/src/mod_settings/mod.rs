//! Mod settings, read-only: the game's `Config/Mod_<folder>_<Class>.xml` files, whose mod each
//! is, and one file's XML shown on the Details view's Settings tab. Nothing here writes to the
//! game's folders.
//!
//! Listing and reading touch the disk, so a window does both on a thread and `App::poll` lands
//! them; without a window (tests) they run in place. Only a real window on the installed game
//! gets the `Config` folder (`attach`): headless runs on an installed game read nothing, and
//! made-up mods get made-up files kept in memory.
//!
//! Which mod a file belongs to, and whether that mod is on, is worked out from the lists as they
//! stand, so it follows every edit of the load order without reading anything again.

pub mod defaults;
pub mod dll;
pub mod keyed;
pub mod scan;
pub mod write;
pub mod xml;

use crate::language::tr;
use crate::{tr, tr_n};
use std::cell::{Ref, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use rimstack_core::base::translate::named;
use rune_kit::shell::DockEdge;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::{Action, App};
use crate::layout::{Panel, Screen};
use crate::model::Side;
use crate::workbench::{DetailsTab, Inspector};
use scan::{File, Problem};

/// Where the files come from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// Made up from the made-up mods; nothing is read.
    #[default]
    MadeUp,
    /// The game's `Config` folder.
    Folder(PathBuf),
    /// An installed game without a window: its folder is left alone.
    Off,
}

/// Which files the panel lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    #[default]
    All,
    Off,
    NotInstalled,
}

impl Filter {
    pub const ALL: [Filter; 3] = [Filter::All, Filter::Off, Filter::NotInstalled];

    pub fn label(self) -> &'static str {
        match self {
            Filter::All => named("All"),
            Filter::Off => named("Off"),
            Filter::NotInstalled => named("Not installed"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Filter::All => "all",
            Filter::Off => "off",
            Filter::NotInstalled => "not-installed",
        }
    }

    pub fn takes(self, status: Status) -> bool {
        match self {
            Filter::All => true,
            Filter::Off => status == Status::Off,
            Filter::NotInstalled => status == Status::NotInstalled,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Its mod is in the load order.
    Active,
    /// Its mod is installed and not in the load order.
    Off,
    /// No installed mod's folder starts its name.
    NotInstalled,
}

/// A file as the lists have it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// Into [`ModSettings::files`].
    pub at: usize,
    /// The mod's row; `None` for a mod that isn't listed.
    pub uid: Option<u32>,
    /// The mod's name, or the folder the file names.
    pub name: String,
    pub class: String,
    pub status: Status,
}

/// Why the files couldn't be listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// No window: see [`Source::Off`].
    Off,
    Unreadable(String),
}

impl Failed {
    pub fn said(&self) -> String {
        match self {
            Failed::Off => tr("Mod settings are read only in the window").into(),
            Failed::Unreadable(why) => tr!("The settings folder can't be read: {}", why),
        }
    }
}

/// The text of the file on show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub file: String,
    pub text: Result<Vec<String>, Problem>,
    /// The same bytes as the editor's model; the reason when they don't read as settings.
    pub doc: Result<xml::Doc, String>,
}

impl View {
    pub fn of(file: String, read: Result<Vec<u8>, Problem>) -> View {
        match read {
            Ok(bytes) => View {
                file,
                text: Ok(scan::lines(&String::from_utf8_lossy(&bytes))),
                doc: xml::Doc::parse(&bytes),
            },
            Err(problem) => {
                let says = match &problem {
                    Problem::TooLarge => tr("Too large to show").to_owned(),
                    Problem::Unreadable(why) => why.clone(),
                };
                View {
                    file,
                    text: Err(problem),
                    doc: Err(says),
                }
            }
        }
    }
}

/// Changes to one file that aren't saved yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub file: String,
    /// What was read, whose hash a save expects on disk.
    pub base: xml::Doc,
    pub current: xml::Doc,
}

/// A line of the editor, with whether it differs from what was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flat {
    pub row: xml::Row,
    pub changed: bool,
    /// The mod's default for a top-level setting, when its DLL says.
    pub default: Option<FieldDefault>,
}

/// A setting's default, ready to show and to set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDefault {
    /// As the editor says it ("On", "0.25").
    pub said: String,
    /// What an edit sets the field to.
    pub set: String,
    /// The saved value isn't the default.
    pub differs: bool,
}

/// What the editor shows for one file: its rows and the raw text.
pub struct Shown {
    pub rows: Vec<Flat>,
    pub lines: Vec<String>,
    /// Some setting's default is known.
    pub known: bool,
    /// How many settings differ from their defaults.
    pub differing: usize,
}

/// A file that was there at the last scan and isn't now, for a mod that is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reset {
    pub file: String,
    pub uid: u32,
    pub name: String,
    pub class: String,
}

/// A line of the screen's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Heading(Status, usize),
    /// Into [`Cache::all`].
    File(usize),
    /// Into [`Cache::reset`].
    Reset(usize),
}

/// What `listed` worked out, for `(Mods::revision, ModSettings::revision)`.
pub struct Cache {
    key: (u64, u64),
    pub all: Vec<Listed>,
    /// Into `all`: what the filter and the search let through.
    pub shown: Vec<usize>,
    pub reset: Vec<Reset>,
    /// The screen's list: files grouped by state, a heading to each group.
    pub items: Vec<Item>,
}

/// What `shown` worked out, for `(file, edit_rev)`.
type ShownCache = ((String, u64), std::rc::Rc<Shown>);

type Listing = Result<Vec<File>, Failed>;
/// What a scan found, and which files were there last time and aren't now.
type Scanned = (Listing, Vec<String>);

#[derive(Default)]
pub struct ModSettings {
    pub source: Source,
    pub read: Option<Listing>,
    pub filter: Filter,
    /// Bumped when the files or the filter change, so rows re-key only then.
    pub revision: u64,
    /// The file picked on the Settings tab, for a mod with several.
    pub chosen: Option<String>,
    /// Only the file on show is kept, and it's at most [`scan::MOST_BYTES`].
    pub view: Option<View>,
    scanning: Option<Receiver<Scanned>>,
    loading: Option<(String, Receiver<View>)>,
    /// Say how many were read when the scan lands: only when it was asked for.
    announce: bool,
    cache: RefCell<Option<Cache>>,
    /// RimHub's folder in the data folder, where backups and set-aside copies go.
    pub own: Option<PathBuf>,
    /// A change to a settings file on its thread: `write::poll` lands it.
    pub writing: Option<write::Writing>,
    /// The file open on the Mod settings screen.
    pub open: Option<String>,
    pub search: rune::TextEdit,
    /// Unsaved changes: at most one file at a time.
    pub edit: Option<Edit>,
    /// The editor shows the XML, read-only, instead of the rows.
    pub raw: bool,
    /// The one number or text field being typed in, and what's wrong with what it holds.
    pub field: Option<String>,
    pub input: rune::TextEdit,
    pub field_error: Option<String>,
    /// Names seen at an earlier scan and not there now (an active mod's means "Reset?").
    pub gone: Vec<String>,
    /// Bumped when the file on show or its edits change.
    pub edit_rev: u64,
    shown: RefCell<Option<ShownCache>>,
    /// The mod's own wording of the open file's settings.
    pub labels: keyed::Slot,
    /// The defaults of the open file's settings, from the mod's DLL.
    pub defaults: defaults::Slot,
    /// Only the settings that differ from their defaults are listed.
    pub only_changed: bool,
    /// How wide the settings list was last laid out (0 until it has been), so a narrow panel
    /// can put each setting's control under its name.
    pub rows_w: f32,
}

impl ModSettings {
    pub fn set_view(&mut self, view: Option<View>) {
        self.view = view;
        self.edit_rev += 1;
    }

    pub fn at(source: Source) -> ModSettings {
        ModSettings {
            source,
            ..ModSettings::default()
        }
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.is_some()
    }

    pub fn files(&self) -> &[File] {
        match &self.read {
            Some(Ok(files)) => files,
            _ => &[],
        }
    }

    fn landed(&mut self, listing: Listing, gone: Vec<String>) -> Option<String> {
        let said = match &listing {
            Ok(files) => tr_n!(files.len(), "{} file", "{} files"),
            Err(failed) => failed.said(),
        };
        self.read = Some(listing);
        self.gone = gone;
        self.revision += 1;
        // What's on show may have changed on disk.
        self.set_view(None);
        self.loading = None;
        std::mem::take(&mut self.announce).then_some(said)
    }
}

/// Gives a real window on the installed game its `Config` folder.
pub fn attach(app: &mut App, headless: bool) {
    let Some(game) = &app.game else {
        return;
    };
    let source = match game.config.parent() {
        Some(config) if !headless => Source::Folder(config.to_path_buf()),
        _ => Source::Off,
    };
    app.mod_settings = ModSettings::at(source);
    app.mod_settings.own = crate::lists::default_dirs()
        .0
        .and_then(|lists| lists.parent().map(PathBuf::from));
}

/// The folder changed under the lists: reads it again and drops the text on show.
fn refresh(app: &mut App) {
    app.mod_settings.set_view(None);
    start_scan(app);
}

/// A made-up mod's folder name: its name's letters and digits.
pub fn made_up_folder(name: &str) -> String {
    name.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Every installed folder, lower case, with the row it is and whether that row is on.
pub(crate) fn folders(app: &App) -> HashMap<String, Option<(u32, bool)>> {
    let library = app.game.as_ref().map(|g| &g.library);
    let mut folders = HashMap::new();
    // The load order first: of two rows sharing a folder name, the one that's on counts.
    for side in [Side::Active, Side::Inactive] {
        for &uid in app.mods.list(side) {
            let Some(m) = app.mods.get(uid) else {
                continue;
            };
            let folder = match m.installed.and_then(|id| library?.get(id)) {
                Some(installed) if installed.leftover => continue,
                Some(installed) => installed.folder.clone(),
                // Made-up mods have no folder; their name stands in for one.
                None if m.id.is_empty() && m.installed.is_none() => made_up_folder(&m.name),
                None => continue,
            };
            folders
                .entry(folder.to_lowercase())
                .or_insert(Some((uid, side == Side::Active)));
        }
    }
    // A copy the lists leave out is still installed, so its settings aren't orphaned.
    for installed in library.iter().flat_map(|l| &l.installed) {
        if !installed.leftover {
            folders
                .entry(installed.folder.to_lowercase())
                .or_insert(None);
        }
    }
    folders
}

fn listing_of(app: &App) -> Vec<Listed> {
    let folders = folders(app);
    app.mod_settings
        .files()
        .iter()
        .enumerate()
        .map(|(at, file)| {
            let found = scan::folder_of(&file.name, &folders);
            let (folder, class) = scan::parts(&file.name, found.map(|(folder, _)| folder));
            let row = found.and_then(|(_, row)| *row);
            Listed {
                at,
                uid: row.map(|(uid, _)| uid),
                name: row
                    .and_then(|(uid, _)| app.mods.get(uid))
                    .map_or_else(|| folder.to_owned(), |m| m.name.clone()),
                class: class.to_owned(),
                status: match (found, row) {
                    (None, _) => Status::NotInstalled,
                    (_, Some((_, true))) => Status::Active,
                    _ => Status::Off,
                },
            }
        })
        .collect()
}

/// The files with their mods, worked out when the files, the lists, the filter or the search
/// change.
pub fn listed(app: &App) -> Ref<'_, Cache> {
    let key = (app.mods.revision(), app.mod_settings.revision);
    let stale = app
        .mod_settings
        .cache
        .borrow()
        .as_ref()
        .is_none_or(|c| c.key != key);
    if stale {
        let all = listing_of(app);
        let needle = app.mod_settings.search.text.trim().to_lowercase();
        let matches = |name: &str, class: &str, file: &str| {
            needle.is_empty()
                || [name, class, file]
                    .iter()
                    .any(|t| t.to_lowercase().contains(&needle))
        };
        let files = app.mod_settings.files();
        let mut shown: Vec<usize> = (0..all.len())
            .filter(|&i| app.mod_settings.filter.takes(all[i].status))
            .filter(|&i| matches(&all[i].name, &all[i].class, &files[all[i].at].name))
            .collect();
        // By name: on disk a Workshop mod's files sort by its number.
        shown.sort_by_cached_key(|&i| (all[i].name.to_lowercase(), all[i].class.to_lowercase()));
        let reset = resets(app);
        let reset_shown: Vec<usize> = (0..reset.len())
            .filter(|&i| {
                matches!(app.mod_settings.filter, Filter::All)
                    && matches(&reset[i].name, &reset[i].class, &reset[i].file)
            })
            .collect();
        let mut items = Vec::new();
        for status in [Status::Active, Status::Off, Status::NotInstalled] {
            let of: Vec<usize> = shown
                .iter()
                .copied()
                .filter(|&i| all[i].status == status)
                .collect();
            let gone: &[usize] = if status == Status::Active {
                &reset_shown
            } else {
                &[]
            };
            if of.len() + gone.len() == 0 {
                continue;
            }
            items.push(Item::Heading(status, of.len() + gone.len()));
            items.extend(of.into_iter().map(Item::File));
            items.extend(gone.iter().map(|&i| Item::Reset(i)));
        }
        *app.mod_settings.cache.borrow_mut() = Some(Cache {
            key,
            all,
            shown,
            reset,
            items,
        });
    }
    Ref::map(app.mod_settings.cache.borrow(), |c| {
        c.as_ref().expect("filled above")
    })
}

/// The files that were there and aren't, whose mod is still on.
fn resets(app: &App) -> Vec<Reset> {
    if app.mod_settings.gone.is_empty() {
        return Vec::new();
    }
    let folders = folders(app);
    let mut out: Vec<Reset> = app
        .mod_settings
        .gone
        .iter()
        .filter_map(|file| {
            let (folder, row) = scan::folder_of(file, &folders)?;
            let (uid, true) = (*row)? else {
                return None;
            };
            let (_, class) = scan::parts(file, Some(folder));
            Some(Reset {
                file: file.clone(),
                uid,
                name: app.mods.get(uid)?.name.clone(),
                class: class.to_owned(),
            })
        })
        .collect();
    out.sort_by_cached_key(|r| (r.name.to_lowercase(), r.class.to_lowercase()));
    out
}

/// The selected mod's files.
pub fn of_selected(app: &App) -> Vec<Listed> {
    let Some(uid) = app.selected else {
        return Vec::new();
    };
    listed(app)
        .all
        .iter()
        .filter(|l| l.uid == Some(uid))
        .cloned()
        .collect()
}

/// The file the Settings tab shows: the picked one when it's the selected mod's, else its first.
pub fn on_show(app: &App) -> Option<usize> {
    let of = of_selected(app);
    let files = app.mod_settings.files();
    of.iter()
        .find(|l| Some(&files[l.at].name) == app.mod_settings.chosen.as_ref())
        .or_else(|| of.first())
        .map(|l| l.at)
}

fn tab_on_show(app: &App) -> bool {
    app.details_tab == DetailsTab::Settings
        && app.inspector == Inspector::Details
        && app.layout.contains(&Panel::Details)
}

/// The screen showing the editor: its panel is on it, and it's the one in front.
fn screen_on_show(app: &App) -> bool {
    app.screen == Screen::ModSettings && app.layout.contains(&Panel::ModSettings)
}

/// The file whose text is wanted: the one open on the screen, else the Settings tab's.
fn wanted_file(app: &App) -> Option<File> {
    let files = app.mod_settings.files();
    if screen_on_show(app) {
        let open = app.mod_settings.open.as_ref()?;
        return files.iter().find(|f| &f.name == open).cloned();
    }
    tab_on_show(app).then(|| on_show(app).map(|at| files[at].clone()))?
}

/// Starts what's on screen and not read yet: the listing, then the file on show.
pub fn sync(app: &mut App) -> bool {
    let changed = sync_files(app);
    keyed::sync(app) | defaults::sync(app) | changed
}

fn sync_files(app: &mut App) -> bool {
    let wanted = tab_on_show(app) || app.layout.contains(&Panel::ModSettings);
    let mut changed = false;
    if wanted && app.mod_settings.read.is_none() && !app.mod_settings.is_scanning() {
        start_scan(app);
        changed = true;
    }
    let Some(file) = wanted_file(app) else {
        return changed;
    };
    let settings = &app.mod_settings;
    let have = settings.view.as_ref().is_some_and(|v| v.file == file.name)
        || settings
            .loading
            .as_ref()
            .is_some_and(|(name, _)| *name == file.name);
    if !have {
        load(app, file);
        changed = true;
    }
    changed
}

/// Lands finished reading; true when the screen changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if let Some(rx) = &app.mod_settings.scanning {
        let landed = match rx.try_recv() {
            Ok(scanned) => Some(scanned),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some((Err(Failed::Unreadable(String::new())), Vec::new()))
            }
        };
        if let Some((listing, gone)) = landed {
            app.mod_settings.scanning = None;
            if let Some(said) = app.mod_settings.landed(listing, gone) {
                app.notice = said;
            }
            changed = true;
        }
    }
    if let Some((_, rx)) = &app.mod_settings.loading
        && let Ok(view) = rx.try_recv()
    {
        app.mod_settings.loading = None;
        app.mod_settings.set_view(Some(view));
        changed = true;
    }
    changed |= write::poll(app);
    changed |= keyed::poll(app);
    changed |= defaults::poll(app);
    changed | sync(app)
}

/// Lists the files; the sentence for the status bar when that finished here and was asked for.
pub(crate) fn start_scan(app: &mut App) -> Option<String> {
    let dir = match &app.mod_settings.source {
        Source::MadeUp => {
            let made_up = made_up(app);
            let gone = made_up_gone(app);
            return app.mod_settings.landed(Ok(made_up), gone);
        }
        Source::Off => return app.mod_settings.landed(Err(Failed::Off), Vec::new()),
        Source::Folder(dir) => dir.clone(),
    };
    // The names seen last time are read and the new ones written with the listing, off the
    // window's thread.
    let own = app.mod_settings.own.clone();
    let before = app.mod_settings.gone.clone();
    let list = move || -> Scanned {
        match scan::list(&dir) {
            Ok(files) => {
                let gone = own
                    .as_deref()
                    .map(|own| scan::note_seen(own, &files, &before))
                    .unwrap_or_default();
                (Ok(files), gone)
            }
            Err(why) => (Err(Failed::Unreadable(why)), before),
        }
    };
    match app.waker.clone() {
        Some(wake) => {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(list());
                wake();
            });
            app.mod_settings.scanning = Some(rx);
            None
        }
        None => {
            let (listing, gone) = list();
            app.mod_settings.landed(listing, gone)
        }
    }
}

fn load(app: &mut App, file: File) {
    let name = file.name.clone();
    app.mod_settings.loading = None;
    let known = if file.bytes > scan::MOST_BYTES {
        Some(Err(Problem::TooLarge))
    } else {
        file.made_up.clone().map(|text| Ok(text.into_bytes()))
    };
    let path = match (&app.mod_settings.source, known) {
        (_, Some(read)) => {
            app.mod_settings.set_view(Some(View::of(name, read)));
            return;
        }
        (Source::Folder(dir), None) => dir.join(&name),
        _ => return,
    };
    let read = {
        let name = name.clone();
        move || View::of(name, scan::read(&path))
    };
    match app.waker.clone() {
        Some(wake) => {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(read());
                wake();
            });
            app.mod_settings.set_view(None);
            app.mod_settings.loading = Some((name, rx));
        }
        None => app.mod_settings.set_view(Some(read())),
    }
}

/// The Mod settings screen, with its panel back if it was closed.
fn show_panel(app: &mut App) {
    app.show(Screen::ModSettings);
    if !app.layout.contains(&Panel::ModSettings) {
        app.layout = Screen::ModSettings.default_layout();
        app.layout_changed();
    }
}

/// The file `name` names, case-blind, reading the listing first if need be.
fn find(app: &mut App, name: &str) -> Result<usize, String> {
    if app.mod_settings.read.is_none() && !app.mod_settings.is_scanning() {
        start_scan(app);
    }
    match &app.mod_settings.read {
        Some(Err(failed)) => return Err(failed.said()),
        None => return Err(tr("Mod settings are still being read").into()),
        Some(Ok(_)) => {}
    }
    let wanted = name.trim().to_lowercase();
    app.mod_settings
        .files()
        .iter()
        .position(|f| f.name.to_lowercase() == wanted)
        .ok_or_else(|| tr!("No settings file is named {}", format!("{name:?}")))
}

/// The game's `Config` folder, for the actions that need a real one.
fn folder(app: &App) -> Result<&PathBuf, String> {
    match &app.mod_settings.source {
        Source::Folder(dir) => Ok(dir),
        Source::MadeUp => Err(tr("Made-up settings have no folder: start with --installed").into()),
        Source::Off => Err(Failed::Off.said()),
    }
}

/// A settings file whose mod isn't installed: its name and what the listing read of it. Any
/// other is refused.
fn orphan(app: &mut App, name: &str) -> Result<(String, Option<String>), String> {
    let at = find(app, name)?;
    let file = app.mod_settings.files()[at].clone();
    if listed(app).all[at].status != Status::NotInstalled {
        return Err(tr!(
            "{}'s mod is installed, so its settings stay where they are",
            file.name
        ));
    }
    Ok((file.name, file.sha256))
}

/// Handles the mod settings actions for `App::run`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    Ok(match action {
        Action::ModSettingsScan => {
            if app.mod_settings.is_scanning() {
                return Err(tr("Already reading mod settings").into());
            }
            show_panel(app);
            app.mod_settings.announce = true;
            // Without a window it has landed already; otherwise `poll` says what was read.
            start_scan(app).unwrap_or_else(|| tr("Reading mod settings…").into())
        }
        Action::ModSettingsFilter { show } => {
            show_panel(app);
            app.mod_settings.filter = *show;
            app.mod_settings.revision += 1;
            tr!("Mod settings: {}", tr(show.label()))
        }
        Action::ModSettingsShow { file } => {
            let at = find(app, file)?;
            let name = app.mod_settings.files()[at].name.clone();
            let uid = listed(app).all[at]
                .uid
                .ok_or_else(|| tr!("{} belongs to no installed mod", name))?;
            app.show(Screen::Mods);
            app.layout.restore();
            // Picking among the selected mod's files leaves the lists and their filter alone.
            if app.selected != Some(uid) {
                crate::palette::go_to(app, uid)?;
            }
            if !app.layout.contains(&Panel::Details) {
                app.layout
                    .dock_at_root(Panel::Details, DockEdge::Right, 0.35);
                app.layout_changed();
            }
            app.details_tab = DetailsTab::Settings;
            app.inspector = Inspector::Details;
            app.mod_settings.chosen = Some(name.clone());
            tr!("Showing {}", name)
        }
        Action::ModSettingsOpenFolder => {
            let dir = folder(app)?.clone();
            app.opening.push(crate::info::Opening::Folder(dir));
            tr("Opened the settings folder").into()
        }
        Action::ModSettingsCopyPath { file } => {
            let at = find(app, file)?;
            let name = app.mod_settings.files()[at].name.clone();
            let path = folder(app)?.join(&name);
            app.clipboard = Some(path.display().to_string());
            tr!("Copied the path of {}", name)
        }
        Action::ModSettingsSetAsideAsk { file } => {
            let (name, _) = orphan(app, file)?;
            app.confirm = Some(crate::confirm::Ask {
                setting: None,
                title: tr("Set this settings file aside").into(),
                lines: vec![tr!(
                    "{} is moved out of the game's Config folder: its mod isn't installed. A copy stays in RimHub's folder, and History can put it back.",
                    name
                )],
                go_label: named("Set aside"),
                danger: false,
                go: Action::ModSettingsSetAside { file: name },
                cancel: Action::ModSettingsAsideCancel,
                dont_ask: false,
            });
            tr("Waiting for your answer").into()
        }
        Action::ModSettingsSetAside { file } => {
            folder(app)?;
            let (name, sha) = orphan(app, file)?;
            return write::set_aside(app, &name, sha);
        }
        Action::ModSettingsSearch { text } => {
            show_panel(app);
            app.mod_settings.search = rune::TextEdit::new(text.as_str());
            app.mod_settings.revision += 1;
            if text.trim().is_empty() {
                tr("Showing every settings file").into()
            } else {
                tr!(
                    "Searching mod settings for {}",
                    format!("{:?}", text.trim())
                )
            }
        }
        Action::ModSettingsOpen { file } => {
            let at = find(app, file)?;
            let name = app.mod_settings.files()[at].name.clone();
            if let Some(edit) = &app.mod_settings.edit
                && edit.file != name
            {
                return Err(tr!("Save or discard the changes to {} first", edit.file));
            }
            show_panel(app);
            app.mod_settings.open = Some(name.clone());
            app.mod_settings.chosen = Some(name.clone());
            app.mod_settings.field = None;
            app.mod_settings.field_error = None;
            sync(app);
            tr!("Opened {}", name)
        }
        Action::ModSettingsEdit { file, path, value } => {
            let at = find(app, file)?;
            let name = app.mod_settings.files()[at].name.clone();
            editable(app, at)?;
            let said = edit(app, &name, path, value);
            app.mod_settings.field_error = said.as_ref().err().cloned();
            said?;
            tr("Changed, not saved yet").into()
        }
        Action::ModSettingsAddItem { path } | Action::ModSettingsRemoveItem { path } => {
            let name = app
                .mod_settings
                .view
                .as_ref()
                .map(|v| v.file.clone())
                .ok_or_else(|| tr("Open a settings file first"))?;
            let at = find(app, &name)?;
            editable(app, at)?;
            let adding = matches!(action, Action::ModSettingsAddItem { .. });
            // Items after a removed one have new paths, so whatever was being typed is stale;
            // and a refusal goes to the status bar, not under some other row's field.
            app.mod_settings.field = None;
            app.mod_settings.field_error = None;
            edit_with(app, &name, |doc| match adding {
                true => doc.add_item(path),
                false => doc.remove_item(path),
            })?;
            match adding {
                true => tr("Added an item, not saved yet").into(),
                false => tr("Removed the item, not saved yet").into(),
            }
        }
        Action::ModSettingsResetField { path } => {
            let name = app
                .mod_settings
                .view
                .as_ref()
                .map(|v| v.file.clone())
                .ok_or_else(|| tr("Open a settings file first"))?;
            let at = find(app, &name)?;
            editable(app, at)?;
            let value = shown(app, &name)
                .and_then(|sh| {
                    sh.rows
                        .iter()
                        .find(|f| f.row.path == *path)
                        .and_then(|f| f.default.as_ref().map(|d| d.set.clone()))
                })
                .ok_or_else(|| tr!("No default is known for {}", path))?;
            let said = edit(app, &name, path, &value);
            app.mod_settings.field_error = said.as_ref().err().cloned();
            said?;
            tr("Reset to the default, not saved yet").into()
        }
        Action::ModSettingsOnlyChanged { on } => {
            app.mod_settings.only_changed = *on;
            app.mod_settings.edit_rev += 1;
            match on {
                true => tr("Showing only settings changed from their defaults").into(),
                false => tr("Showing every setting").into(),
            }
        }
        Action::ModSettingsField { file, path } => {
            let at = find(app, file)?;
            let name = app.mod_settings.files()[at].name.clone();
            editable(app, at)?;
            let doc = shown_doc(app, &name)?;
            let node = doc
                .find(path)
                .filter(|n| n.kind.is_leaf())
                .ok_or_else(|| tr!("No setting is at {}", path))?;
            let value = node.value.clone();
            app.mod_settings.input = rune::TextEdit::new(value.as_str());
            app.mod_settings.field = Some(path.clone());
            app.mod_settings.field_error = None;
            tr("Typing in a setting").into()
        }
        Action::ModSettingsRawToggle => {
            app.mod_settings.raw = !app.mod_settings.raw;
            match app.mod_settings.raw {
                true => tr("Showing the XML").into(),
                false => tr("Showing the settings").into(),
            }
        }
        Action::ModSettingsDiscard => {
            if app.mod_settings.edit.take().is_none() {
                return Err(tr("There are no unsaved changes").into());
            }
            app.mod_settings.field = None;
            app.mod_settings.field_error = None;
            app.mod_settings.edit_rev += 1;
            tr("Discarded the changes").into()
        }
        Action::ModSettingsSave => {
            let Some(changes) = &app.mod_settings.edit else {
                return Err(tr("There are no unsaved changes").into());
            };
            let name = changes.file.clone();
            let (bytes, hash) = (changes.current.render(), changes.base.hash().to_owned());
            let at = find(app, &name)?;
            editable(app, at)?;
            let mod_name = listed(app).all[at].name.clone();
            return write::save(app, &name, hash, bytes, mod_name);
        }
        _ => unreachable!("only mod settings actions come here"),
    })
}

/// Why the file at `at` can't be changed, if it can't: only a mod that's on is edited, and
/// never while the game runs.
pub fn editable(app: &App, at: usize) -> Result<(), String> {
    match listed(app).all.get(at).map(|l| l.status) {
        Some(Status::Active) => {}
        Some(Status::Off) => {
            return Err(
                tr("This mod is off. Its settings can be read, and changed once it's on").into(),
            );
        }
        _ => return Err(tr("This mod isn't installed, so its settings can only be read").into()),
    }
    if app.live.running {
        return Err(write::running_says());
    }
    Ok(())
}

/// The file's document as it stands now: with its unsaved changes, if it has any.
pub fn shown_doc<'a>(app: &'a App, file: &str) -> Result<&'a xml::Doc, String> {
    if let Some(edit) = app.mod_settings.edit.as_ref().filter(|e| e.file == file) {
        return Ok(&edit.current);
    }
    match &app.mod_settings.view {
        Some(v) if v.file == file => v.doc.as_ref().map_err(Clone::clone),
        _ => Err(tr("That file hasn't been read yet").into()),
    }
}

/// Sets one value; `edit` keeps what was read so a save can prove the file hasn't moved and the
/// editor can tell what changed.
fn edit(app: &mut App, file: &str, path: &str, value: &str) -> Result<(), String> {
    edit_with(app, file, |doc| doc.set(path, value))
}

/// Any change to the file's document, through the same unsaved-edit slot as `edit`.
fn edit_with(
    app: &mut App,
    file: &str,
    change: impl FnOnce(&xml::Doc) -> Result<xml::Doc, String>,
) -> Result<(), String> {
    if let Some(edit) = &app.mod_settings.edit
        && edit.file != file
    {
        return Err(tr!("Save or discard the changes to {} first", edit.file));
    }
    let next = change(shown_doc(app, file)?)?;
    let settings = &mut app.mod_settings;
    match settings.edit.as_mut() {
        Some(edit) => edit.current = next,
        None => {
            let base = settings
                .view
                .as_ref()
                .and_then(|v| v.doc.as_ref().ok())
                .cloned()
                .ok_or_else(|| tr("That file hasn't been read yet"))?;
            settings.edit = Some(Edit {
                file: file.to_owned(),
                base,
                current: next,
            });
        }
    }
    // Back to what was read, byte for byte: nothing left to save. (Counting changed values
    // isn't enough: a list edit can change what no value shows, like an attribute.)
    if settings
        .edit
        .as_ref()
        .is_some_and(|e| e.current.render() == e.base.render())
    {
        settings.edit = None;
    }
    settings.edit_rev += 1;
    Ok(())
}

/// What the editor shows for `file`, worked out when it or its changes do.
pub fn shown(app: &App, file: &str) -> Option<std::rc::Rc<Shown>> {
    let key = (file.to_owned(), app.mod_settings.edit_rev);
    if let Some((k, shown)) = &*app.mod_settings.shown.borrow()
        && *k == key
    {
        return Some(shown.clone());
    }
    let doc = shown_doc(app, file).ok()?;
    let base = app.mod_settings.edit.as_ref().filter(|e| e.file == file);
    let was: HashMap<&str, &str> = base
        .map(|e| {
            e.base
                .leaves()
                .into_iter()
                .map(|n| (n.path.as_str(), n.value.as_str()))
                .collect()
        })
        .unwrap_or_default();
    // Lists with fewer items than before: which item is which is no longer known there.
    let shrunk: Vec<String> = base
        .map(|e| {
            doc.reshaped(&e.base)
                .into_iter()
                .filter(|(_, fewer)| *fewer)
                .map(|(path, _)| format!("{path}/"))
                .collect()
        })
        .unwrap_or_default();
    let defaults = app.mod_settings.defaults.of(file);
    let mut rows: Vec<Flat> = doc
        .rows()
        .into_iter()
        .map(|row| Flat {
            // A new item has no earlier value, which counts as a change.
            changed: base.is_some()
                && !row.heading
                && !shrunk.iter().any(|l| row.path.starts_with(l.as_str()))
                && was.get(row.path.as_str()) != Some(&row.value.as_str()),
            default: defaults
                .filter(|_| row.depth == 0 && !row.heading)
                .and_then(|d| d.get(&row.raw))
                .map(|v| FieldDefault {
                    said: defaults::said(v),
                    set: defaults::as_text(v),
                    differs: !defaults::is_default(&row.value, v),
                }),
            row,
        })
        .collect();
    let known = rows.iter().any(|f| f.default.is_some());
    let differing = rows
        .iter()
        .filter(|f| f.default.as_ref().is_some_and(|d| d.differs))
        .count();
    if app.mod_settings.only_changed && known {
        rows.retain(|f| f.default.as_ref().is_some_and(|d| d.differs));
    }
    let lines = scan::lines(&String::from_utf8_lossy(&doc.render()));
    let shown = std::rc::Rc::new(Shown {
        rows,
        lines,
        known,
        differing,
    });
    *app.mod_settings.shown.borrow_mut() = Some((key, shown.clone()));
    Some(shown)
}

/// For `--describe`.
pub fn describe(app: &App) -> Value {
    let settings = &app.mod_settings;
    let cache = listed(app);
    let files = settings.files();
    let all: Vec<Value> = cache
        .all
        .iter()
        .take(100)
        .map(|l| {
            let file = &files[l.at];
            json!({
                "file": file.name, "mod": l.name, "uid": l.uid, "class": l.class,
                "state": l.status, "bytes": file.bytes, "modified": file.modified,
            })
        })
        .collect();
    let viewing = settings.view.as_ref().map(|v| {
        json!({
            "file": v.file,
            "lines": v.text.as_ref().ok().map(Vec::len),
            "problem": v.text.as_ref().err().map(|p| match p {
                Problem::TooLarge => "too_large",
                Problem::Unreadable(_) => "unreadable",
            }),
        })
    });
    json!({
        "source": match settings.source {
            Source::MadeUp => "made_up",
            Source::Folder(_) => "folder",
            Source::Off => "off",
        },
        "read": settings.read.is_some(),
        "reading": settings.is_scanning(),
        "error": settings.read.as_ref().and_then(|r| r.as_ref().err()).map(Failed::said),
        "filter": settings.filter,
        "count": files.len(),
        "bytes": files.iter().map(|f| f.bytes).sum::<u64>(),
        "shown": cache.shown.len(),
        "search": settings.search.text,
        "files": all,
        "viewing": viewing,
        "reset": cache.reset.iter().map(|r| json!({"file": r.file, "mod": r.name})).collect::<Vec<_>>(),
        "open": settings.open,
        "raw": settings.raw,
        "only_changed": settings.only_changed,
        "editing": settings.edit.as_ref().map(|e| json!({
            "file": e.file,
            "changes": e.current.changes_from(&e.base),
        })),
    })
}

/// A settings block as the game writes one, with `extra` more entries to make it long.
fn made_up_xml(folder: &str, class: &str, extra: usize) -> String {
    let mut text = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<SettingsBlock>\n\t<ModSettings Class=\"{folder}.{class}\">\n\t\t<steelCostFactor>1.25</steelCostFactor>\n\t\t<showLetters>True</showLetters>\n\t\t<alertSound>Quiet</alertSound>\n"
    );
    if extra > 0 {
        text.push_str("\t\t<perDef>\n");
        for n in 0..extra {
            text.push_str(&format!(
                "\t\t\t<li>\n\t\t\t\t<defName>MadeUpThing{n}</defName>\n\t\t\t\t<allowed>True</allowed>\n\t\t\t</li>\n"
            ));
        }
        text.push_str("\t\t</perDef>\n");
    }
    text.push_str("\t</ModSettings>\n</SettingsBlock>\n");
    text
}

/// Made-up files for a few made-up mods that are on, a few that are off, and two that are gone.
fn made_up(app: &App) -> Vec<File> {
    const HOUR: u64 = 3600;
    let now = crate::launches::now();
    let folder = |side: Side, at: usize| {
        let uid = *app.mods.list(side).get(at)?;
        Some(made_up_folder(&app.mods.get(uid)?.name))
    };
    let file = |folder: &str, class: &str, extra: usize, hours: u64| {
        let text = made_up_xml(folder, class, extra);
        File {
            name: format!("Mod_{folder}_{class}.xml"),
            bytes: text.len() as u64,
            modified: now.saturating_sub(hours * HOUR),
            made_up: Some(text),
            sha256: None,
        }
    };
    let mut files = Vec::new();
    // (side, place in it, class, extra entries, hours ago)
    for (side, at, class, extra, hours) in [
        (Side::Active, 1, "Settings", 0, 2),
        (Side::Active, 1, "PresetSettings", 4, 30),
        (Side::Active, 3, "Settings", 0, 26),
        (Side::Active, 5, "Settings", 300, 220),
        (Side::Inactive, 0, "Settings", 2, 900),
        (Side::Inactive, 4, "Settings", 0, 4000),
    ] {
        if let Some(folder) = folder(side, at) {
            files.push(file(&folder, class, extra, hours));
        }
    }
    // One over the limit, listed but not shown.
    if let Some(folder) = folder(Side::Active, 6) {
        files.push(File {
            name: format!("Mod_{folder}_CacheSettings.xml"),
            bytes: scan::MOST_BYTES + 1_900_000,
            modified: now.saturating_sub(5 * HOUR),
            made_up: None,
            sha256: None,
        });
    }
    files.push(file("2884210001", "HaulingSettings", 1, 6000));
    files.push(file("RetiredTweaks", "TweakSettings", 0, 9000));
    files.sort_by_cached_key(|f| f.name.to_lowercase());
    files
}

/// A made-up file an active mod had and doesn't now, so the made-up screen shows "Reset?".
fn made_up_gone(app: &App) -> Vec<String> {
    let folder = app
        .mods
        .list(Side::Active)
        .get(2)
        .and_then(|&uid| app.mods.get(uid))
        .map(|m| made_up_folder(&m.name));
    folder
        .map(|f| vec![format!("Mod_{f}_Settings.xml")])
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made-up mods reading a temp `Config`, with files for an active and an inactive one.
    fn app() -> (App, tempfile::TempDir, [String; 2]) {
        let mut app = App::demo();
        let dir = tempfile::tempdir().unwrap();
        let folder = |app: &App, side: Side| {
            let uid = app.mods.list(side)[1];
            made_up_folder(&app.mods.get(uid).unwrap().name)
        };
        let names = [
            format!("Mod_{}_Settings.xml", folder(&app, Side::Active)),
            format!("Mod_{}_Settings.xml", folder(&app, Side::Inactive)),
        ];
        app.mod_settings = ModSettings::at(Source::Folder(dir.path().to_path_buf()));
        for name in &names {
            std::fs::write(
                dir.path().join(name),
                "<SettingsBlock>\n\t<a>1</a>\n</SettingsBlock>",
            )
            .unwrap();
        }
        (app, dir, names)
    }

    #[test]
    fn the_longest_folder_that_starts_the_name_takes_it_case_blind() {
        let folders = HashMap::from([("123".to_owned(), 1), ("123_456".to_owned(), 2)]);
        let of = |name| scan::folder_of(name, &folders).map(|(_, v)| *v);
        assert_eq!(of("Mod_123_456_X.xml"), Some(2));
        assert_eq!(of("MOD_123_Other.XML"), Some(1));
        assert_eq!(of("Mod_999_X.xml"), None);
        assert_eq!(
            scan::parts("Mod_123_456_My_Class.xml", Some("123_456")),
            ("123_456", "My_Class")
        );
        assert_eq!(
            scan::parts("Mod_Gone_Mod_Settings.xml", None),
            ("Gone_Mod", "Settings")
        );
    }

    #[test]
    fn only_settings_files_are_listed_and_large_ones_are_not_read() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "Mod_a_B.xml",
            "mod_a_C.XML",
            "Prefs.xml",
            "KeyPrefs.xml",
            "ModsConfig.xml",
            "Mod_a_B.xml.bak",
            "notes.txt",
        ] {
            std::fs::write(dir.path().join(name), "<x/>").unwrap();
        }
        std::fs::create_dir(dir.path().join("Mod_folder_Not.xml")).unwrap();
        let names: Vec<String> = scan::list(dir.path())
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(names, ["Mod_a_B.xml", "mod_a_C.XML"]);
        assert_eq!(scan::list(&dir.path().join("none")), Ok(Vec::new()));

        let big = dir.path().join("Mod_big_B.xml");
        std::fs::write(&big, vec![b'x'; scan::MOST_BYTES as usize + 1]).unwrap();
        assert_eq!(scan::read(&big), Err(Problem::TooLarge));
        assert_eq!(
            scan::read(&dir.path().join("Mod_a_B.xml")),
            Ok(b"<x/>".to_vec())
        );
    }

    #[test]
    fn made_up_files_cover_every_state_and_follow_the_load_order() {
        let mut app = App::demo();
        app.apply(&Action::ModSettingsScan).unwrap();
        assert!(app.layout.contains(&Panel::ModSettings));
        let count = |app: &App, status| {
            listed(app)
                .all
                .iter()
                .filter(|l| l.status == status)
                .count()
        };
        assert_eq!(count(&app, Status::Active), 5);
        assert_eq!(count(&app, Status::Off), 2);
        assert_eq!(count(&app, Status::NotInstalled), 2);

        for (show, n) in [
            (Filter::Off, 2),
            (Filter::NotInstalled, 2),
            (Filter::All, 9),
        ] {
            app.apply(&Action::ModSettingsFilter { show }).unwrap();
            assert_eq!(listed(&app).shown.len(), n, "{show:?}");
        }

        let off = listed(&app)
            .all
            .iter()
            .find(|l| l.status == Status::Off)
            .and_then(|l| l.uid)
            .unwrap();
        app.apply(&Action::Activate {
            name: format!("#{off}"),
        })
        .unwrap();
        assert_eq!(count(&app, Status::Off), 1);

        let said = describe(&app);
        assert_eq!(said["count"], 9);
        assert!(
            said["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["state"] == "not_installed")
        );
    }

    #[test]
    fn showing_a_file_selects_its_mod_and_reads_it() {
        let mut app = App::demo();
        app.apply(&Action::ModSettingsScan).unwrap();
        let uid = app.mods.list(Side::Active)[1];
        let folder = made_up_folder(&app.mods.get(uid).unwrap().name);
        let file = format!("mod_{folder}_presetsettings.xml");
        app.apply(&Action::ModSettingsShow { file }).unwrap();
        assert_eq!(app.selected, Some(uid));
        assert_eq!(app.details_tab, DetailsTab::Settings);
        let view = app.mod_settings.view.as_ref().unwrap();
        assert!(view.file.ends_with("_PresetSettings.xml"));
        assert!(view.text.as_ref().unwrap().len() > 8);

        let orphan = Action::ModSettingsShow {
            file: "Mod_RetiredTweaks_TweakSettings.xml".into(),
        };
        assert!(app.apply(&orphan).is_err());
        assert!(app.apply(&Action::ModSettingsOpenFolder).is_err());

        // The tab on a mod with a file over the limit says so without reading it.
        let big = app.mods.list(Side::Active)[6];
        app.apply(&Action::Select {
            name: format!("#{big}"),
        })
        .unwrap();
        let view = app.mod_settings.view.as_ref().unwrap();
        assert_eq!(view.text, Err(Problem::TooLarge));
    }

    #[test]
    fn a_config_folder_is_listed_read_and_revealed_but_never_written() {
        let (mut app, dir, [on, _]) = app();
        let before: Vec<_> = scan::list(dir.path()).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        let states: Vec<Status> = listed(&app).all.iter().map(|l| l.status).collect();
        assert_eq!(states.len(), 2);
        assert!(states.contains(&Status::Active) && states.contains(&Status::Off));

        app.apply(&Action::ModSettingsOpenFolder).unwrap();
        assert_eq!(
            app.opening.last(),
            Some(&crate::info::Opening::Folder(dir.path().to_path_buf()))
        );
        app.apply(&Action::ModSettingsCopyPath { file: on.clone() })
            .unwrap();
        assert_eq!(
            app.clipboard,
            Some(dir.path().join(&on).display().to_string())
        );
        assert_eq!(scan::list(dir.path()).unwrap(), before);

        std::fs::remove_file(dir.path().join(&on)).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        assert_eq!(app.mod_settings.files().len(), 1);
    }

    #[test]
    fn a_window_reads_off_its_thread_and_poll_lands_it() {
        let (mut app, _dir, [on, _]) = app();
        let (woke, waited) = channel();
        app.waker = Some(std::sync::Arc::new(move || {
            let _ = woke.send(());
        }));
        app.apply(&Action::ModSettingsScan).unwrap();
        assert!(app.mod_settings.read.is_none());
        waited.recv().unwrap();
        assert!(poll(&mut app));
        assert!(app.mod_settings.files().iter().any(|f| f.name == on));
    }

    #[test]
    fn opening_a_file_lands_the_mods_own_labels_off_the_window_thread() {
        let (mut app, dir, [on, _]) = app();
        std::fs::write(
            dir.path().join(&on),
            "<SettingsBlock>
	<ModSettings>
		<steelCostFactor>1.25</steelCostFactor>
		<alertSound>Quiet</alertSound>
	</ModSettings>
</SettingsBlock>",
        )
        .unwrap();
        let (woke, waited) = channel();
        app.waker = Some(std::sync::Arc::new(move || {
            let _ = woke.send(());
        }));
        app.apply(&Action::ModSettingsScan).unwrap();
        waited.recv().unwrap();
        poll(&mut app);
        app.apply(&Action::ModSettingsOpen { file: on.clone() })
            .unwrap();
        // Nothing is read on this thread: no labels yet.
        assert!(app.mod_settings.labels.of(&on, "steelCostFactor").is_none());
        for _ in 0..50 {
            if app.mod_settings.labels.of(&on, "steelCostFactor").is_some() {
                break;
            }
            let _ = waited.recv_timeout(std::time::Duration::from_millis(200));
            poll(&mut app);
        }
        let found = app.mod_settings.labels.of(&on, "steelCostFactor").unwrap();
        assert_eq!(found.label, "Steel cost factor");
        assert_eq!(
            found.tip.as_deref(),
            Some(
                "How much steel a building costs, as a multiple of the usual. Applies to new orders."
            )
        );
        // A setting the mod has no words for keeps its readable name.
        assert!(app.mod_settings.labels.of(&on, "alertSound").is_none());
        assert!(
            app.mod_settings
                .labels
                .any(&on, ["alertSound", "steelCostFactor"])
        );
    }

    #[test]
    fn a_headless_installed_game_reads_nothing() {
        let mut app = App::demo();
        app.mod_settings = ModSettings::at(Source::Off);
        app.apply(&Action::ModSettingsScan).unwrap();
        assert_eq!(app.mod_settings.read, Some(Err(Failed::Off)));
    }

    #[test]
    fn a_file_without_its_mod_is_set_aside_after_asking_and_history_puts_it_back() {
        let (mut app, dir, [on, off]) = app();
        let own = tempfile::tempdir().unwrap();
        app.mod_settings.own = Some(own.path().to_path_buf());
        app.options.running = |_, _| false;
        let gone = "Mod_GoneModForGood_Settings.xml".to_owned();
        let bytes: &[u8] = b"\xEF\xBB\xBF<SettingsBlock>\r\n\t<a>1</a>\r\n</SettingsBlock>";
        std::fs::write(dir.path().join(&gone), bytes).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();

        // Only a file whose mod isn't installed may be set aside.
        for kept in [&on, &off] {
            let why = app
                .apply(&Action::ModSettingsSetAsideAsk { file: kept.clone() })
                .unwrap_err();
            assert!(why.contains("installed"), "{why}");
        }
        assert!(app.confirm.is_none());
        // Nothing moves until the question is answered.
        app.apply(&Action::ModSettingsSetAsideAsk { file: gone.clone() })
            .unwrap();
        assert!(dir.path().join(&gone).exists());
        app.apply(&Action::ConfirmNo).unwrap();
        assert!(dir.path().join(&gone).exists() && app.history.kept.journal.is_empty());

        // The game is running: refused, and nothing is kept.
        app.apply(&Action::ModSettingsSetAsideAsk { file: gone.clone() })
            .unwrap();
        app.live.running = true;
        let why = app.apply(&Action::ConfirmYes).unwrap_err();
        assert!(why.contains("Close RimWorld"), "{why}");
        app.live.running = false;
        assert!(dir.path().join(&gone).exists());
        assert!(!write::backups_in(own.path()).exists());

        // The file changed after the listing read it: refused.
        std::fs::write(dir.path().join(&gone), b"<SettingsBlock/>").unwrap();
        let why = app
            .apply(&Action::ModSettingsSetAside { file: gone.clone() })
            .unwrap_err();
        assert!(why.contains("changed outside RimHub"), "{why}");
        std::fs::write(dir.path().join(&gone), bytes).unwrap();

        app.apply(&Action::ModSettingsSetAsideAsk { file: gone.clone() })
            .unwrap();
        app.apply(&Action::ConfirmYes).unwrap();
        assert!(!dir.path().join(&gone).exists());
        assert!(!app.mod_settings.files().iter().any(|f| f.name == gone));
        let entry = app.history.kept.journal.last().cloned().unwrap();
        assert_eq!(entry.kind, write::JOURNAL);
        let undo: write::Undo = serde_json::from_value(entry.undo.clone()).unwrap();
        let kept = write::backups_in(own.path()).join(&undo.backup_id);
        assert_eq!(std::fs::read(kept.join(&gone)).unwrap(), bytes);
        let aside = write::aside_in(own.path()).join(&undo.backup_id);
        assert_eq!(std::fs::read(aside.join(&gone)).unwrap(), bytes);

        app.apply(&Action::HistoryTakeBack { id: entry.id })
            .unwrap();
        assert_eq!(std::fs::read(dir.path().join(&gone)).unwrap(), bytes);
        assert!(app.mod_settings.files().iter().any(|f| f.name == gone));
        assert!(app.history.entry(entry.id).unwrap().taken_back);
    }

    const BEFORE: &str = "<SettingsBlock>\n\t<a>1</a>\n\t<on>True</on>\n</SettingsBlock>";
    const A: &str = "SettingsBlock/a";

    /// The app of `app()` with its own folder and a game that isn't running, and the two files
    /// holding `BEFORE`.
    fn editing() -> (App, tempfile::TempDir, tempfile::TempDir, [String; 2]) {
        let (mut app, dir, names) = app();
        let own = tempfile::tempdir().unwrap();
        app.mod_settings.own = Some(own.path().to_path_buf());
        app.options.running = |_, _| false;
        for name in &names {
            std::fs::write(dir.path().join(name), BEFORE).unwrap();
        }
        app.apply(&Action::ModSettingsScan).unwrap();
        (app, dir, own, names)
    }

    fn edit_of(app: &mut App, file: &str, path: &str, value: &str) -> Result<(), String> {
        app.apply(&Action::ModSettingsEdit {
            file: file.into(),
            path: path.into(),
            value: value.into(),
        })
    }

    fn open(app: &mut App, file: &str) {
        app.apply(&Action::ModSettingsOpen { file: file.into() })
            .unwrap();
    }

    #[test]
    fn editing_is_unsaved_until_save_and_discard_puts_it_back() {
        let (mut app, dir, _own, [on, _]) = editing();
        // Nothing is read until the file is opened.
        assert!(edit_of(&mut app, &on, A, "5").is_err());
        open(&mut app, &on);
        assert_eq!(app.screen, Screen::ModSettings);
        assert!(app.apply(&Action::ModSettingsDiscard).is_err());
        assert!(app.apply(&Action::ModSettingsSave).is_err());

        // A value that isn't a whole number is refused and the file is left alone.
        let why = edit_of(&mut app, &on, A, "five").unwrap_err();
        assert!(why.contains("whole number"), "{why}");
        assert_eq!(app.mod_settings.field_error.as_deref(), Some(why.as_str()));
        assert!(app.mod_settings.edit.is_none());

        edit_of(&mut app, &on, A, "5").unwrap();
        edit_of(&mut app, &on, "SettingsBlock/on", "false").unwrap();
        let edit = app.mod_settings.edit.as_ref().unwrap();
        assert_eq!(edit.current.changes_from(&edit.base), 2);
        // Nothing is written until Save.
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&on)).unwrap(),
            BEFORE
        );
        let rows = shown(&app, &on).unwrap();
        assert_eq!(rows.rows.iter().filter(|r| r.changed).count(), 2);
        assert!(rows.lines.iter().any(|l| l.contains("<a>5</a>")));

        // Back to what was read: nothing left to save.
        edit_of(&mut app, &on, A, "1").unwrap();
        edit_of(&mut app, &on, "SettingsBlock/on", "True").unwrap();
        assert!(app.mod_settings.edit.is_none());
        edit_of(&mut app, &on, A, "9").unwrap();
        app.apply(&Action::ModSettingsDiscard).unwrap();
        assert!(app.mod_settings.edit.is_none());
        assert_eq!(
            shown(&app, &on)
                .unwrap()
                .rows
                .iter()
                .filter(|r| r.changed)
                .count(),
            0
        );
        // The typed field starts from the setting's value.
        app.apply(&Action::ModSettingsField {
            file: on.clone(),
            path: A.into(),
        })
        .unwrap();
        assert_eq!(app.mod_settings.input.text, "1");
        assert!(!app.mod_settings.raw);
        app.apply(&Action::ModSettingsRawToggle).unwrap();
        assert!(app.mod_settings.raw);
    }

    #[test]
    fn list_edits_keep_the_edit_mark_new_items_and_clear_a_stale_field() {
        const ATTRS: &str = "<SettingsBlock>\n\t<n>1</n>\n\t<l>\n\t\t<li Class=\"A\">x</li>\n\t\t<li Class=\"B\">x</li>\n\t</l>\n</SettingsBlock>";
        let (mut app, dir, _own, [on, _]) = editing();
        std::fs::write(dir.path().join(&on), ATTRS).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        open(&mut app, &on);
        let (list, n) = ("SettingsBlock/l", "SettingsBlock/n");
        // A value being typed, then a refused remove: the typed field is let go and no error
        // is left under it.
        app.apply(&Action::ModSettingsField {
            file: on.clone(),
            path: n.into(),
        })
        .unwrap();
        app.apply(&Action::ModSettingsRemoveItem {
            path: "SettingsBlock/l/li[9]".into(),
        })
        .unwrap_err();
        assert!(app.mod_settings.field.is_none() && app.mod_settings.field_error.is_none());

        // [A, B] -> [B] -> [B, B]: no value differs, the file does, so the edit stays.
        app.apply(&Action::ModSettingsRemoveItem {
            path: format!("{list}/li[0]"),
        })
        .unwrap();
        // Which item is which isn't known after a removal: no marks inside the list.
        let rows = shown(&app, &on).unwrap();
        assert!(rows.rows.iter().all(|f| !f.changed));
        app.apply(&Action::ModSettingsAddItem { path: list.into() })
            .unwrap();
        assert!(app.mod_settings.edit.is_some());
        // (Remove then add leaves the same count of items.)
        let rows = shown(&app, &on).unwrap();
        let mark = |p: &str| rows.rows.iter().find(|f| f.row.path == p).unwrap().changed;
        assert!(!mark(&format!("{list}/li[0]")));
        // The count is back to two, and the values match by place: nothing is marked.
        assert!(!mark(&format!("{list}/li[1]")));
        app.apply(&Action::ModSettingsDiscard).unwrap();

        // A list that only grew marks just what is new.
        app.apply(&Action::ModSettingsAddItem { path: list.into() })
            .unwrap();
        let rows = shown(&app, &on).unwrap();
        let mark = |p: &str| rows.rows.iter().find(|f| f.row.path == p).unwrap().changed;
        assert!(mark(&format!("{list}/li[2]")));
        assert!(!mark(&format!("{list}/li[1]")) && !mark(n));
        let edit = app.mod_settings.edit.as_ref().unwrap();
        assert_eq!(edit.current.changes_from(&edit.base), 1);
    }

    #[test]
    fn list_items_are_unsaved_edits_that_save_through_the_same_write_path() {
        const LISTED: &str = "<SettingsBlock>\n\t<tags>\n\t\t<li>a</li>\n\t\t<li>b</li>\n\t</tags>\n</SettingsBlock>";
        let (mut app, dir, _own, [on, _]) = editing();
        std::fs::write(dir.path().join(&on), LISTED).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        let list = "SettingsBlock/tags";
        // Nothing is open yet.
        assert!(
            app.apply(&Action::ModSettingsAddItem { path: list.into() })
                .is_err()
        );
        open(&mut app, &on);
        app.apply(&Action::ModSettingsAddItem { path: list.into() })
            .unwrap();
        let edit = app.mod_settings.edit.as_ref().unwrap();
        assert_eq!(edit.current.find(list).unwrap().children.len(), 3);
        // The editor lists the new item and a way to take each out.
        let rows = shown(&app, &on).unwrap();
        assert_eq!(rows.rows.iter().filter(|r| r.row.removable).count(), 3);
        // Nothing is on disk until Save, and Discard puts the list back.
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&on)).unwrap(),
            LISTED
        );
        app.apply(&Action::ModSettingsDiscard).unwrap();
        assert!(app.mod_settings.edit.is_none());

        app.apply(&Action::ModSettingsRemoveItem {
            path: format!("{list}/li[0]"),
        })
        .unwrap();
        // The last one stays.
        app.apply(&Action::ModSettingsRemoveItem {
            path: format!("{list}/li[0]"),
        })
        .unwrap_err();
        assert!(app.mod_settings.field_error.is_none());
        app.apply(&Action::ModSettingsSave).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&on)).unwrap(),
            LISTED.replace("\t\t<li>a</li>\n", "")
        );
        let entry = app.history.kept.journal.last().cloned().unwrap();
        assert_eq!(entry.kind, write::JOURNAL);
    }

    #[test]
    fn save_goes_through_the_write_path_backed_up_and_journalled() {
        let (mut app, dir, own, [on, _]) = editing();
        open(&mut app, &on);
        edit_of(&mut app, &on, A, "5").unwrap();
        app.apply(&Action::ModSettingsSave).unwrap();
        let after = BEFORE.replace("<a>1</a>", "<a>5</a>");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&on)).unwrap(),
            after
        );
        assert!(app.mod_settings.edit.is_none());
        let entry = app.history.kept.journal.last().cloned().unwrap();
        assert_eq!(entry.kind, write::JOURNAL);
        let undo: write::Undo = serde_json::from_value(entry.undo.clone()).unwrap();
        let kept = write::backups_in(own.path())
            .join(&undo.backup_id)
            .join(&on);
        assert_eq!(std::fs::read_to_string(kept).unwrap(), BEFORE);
        assert!(app.notice.contains("Saved"), "{}", app.notice);
        // The editor shows what's on disk now, and History takes it back.
        assert!(
            shown(&app, &on)
                .unwrap()
                .lines
                .iter()
                .any(|l| l.contains("<a>5</a>"))
        );
        app.apply(&Action::HistoryTakeBack { id: entry.id })
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&on)).unwrap(),
            BEFORE
        );
    }

    #[test]
    fn a_file_that_changed_since_it_was_read_is_not_overwritten() {
        let (mut app, dir, own, [on, _]) = editing();
        open(&mut app, &on);
        edit_of(&mut app, &on, A, "5").unwrap();
        std::fs::write(
            dir.path().join(&on),
            "<SettingsBlock><a>2</a></SettingsBlock>",
        )
        .unwrap();
        let why = app.apply(&Action::ModSettingsSave).unwrap_err();
        assert!(why.contains("changed outside RimHub"), "{why}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&on)).unwrap(),
            "<SettingsBlock><a>2</a></SettingsBlock>"
        );
        assert!(app.mod_settings.edit.is_some(), "the edits are kept");
        assert!(!write::backups_in(own.path()).join("index.json").exists());
    }

    #[test]
    fn only_a_mod_that_is_on_is_edited_and_never_while_the_game_runs() {
        let (mut app, dir, _own, [on, off]) = editing();
        // Off: readable, not editable, with a reason.
        open(&mut app, &off);
        let why = edit_of(&mut app, &off, A, "5").unwrap_err();
        assert!(why.contains("off"), "{why}");
        assert!(shown(&app, &off).is_some());
        let at = app
            .mod_settings
            .files()
            .iter()
            .position(|f| f.name == off)
            .unwrap();
        assert!(editable(&app, at).is_err());
        assert!(
            app.apply(&Action::ModSettingsField {
                file: off.clone(),
                path: A.into()
            })
            .is_err()
        );
        // Not installed: the same.
        let gone = "Mod_GoneModForGood_Settings.xml".to_owned();
        std::fs::write(dir.path().join(&gone), BEFORE).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        open(&mut app, &gone);
        let why = edit_of(&mut app, &gone, A, "5").unwrap_err();
        assert!(why.contains("installed"), "{why}");

        // Running: no edit, and a save asked for before it started is refused too.
        open(&mut app, &on);
        app.live.running = true;
        let why = edit_of(&mut app, &on, A, "5").unwrap_err();
        assert!(why.contains("Close RimWorld"), "{why}");
        app.live.running = false;
        edit_of(&mut app, &on, A, "5").unwrap();
        app.live.running = true;
        let why = app.apply(&Action::ModSettingsSave).unwrap_err();
        assert!(why.contains("Close RimWorld"), "{why}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&on)).unwrap(),
            BEFORE
        );
        assert!(app.mod_settings.edit.is_some());
    }

    #[test]
    fn unsaved_changes_to_one_file_keep_another_from_being_opened() {
        let (mut app, dir, _own, [on, _]) = editing();
        let uid = of_selected_uid(&app, &on);
        let folder = made_up_folder(&app.mods.get(uid).unwrap().name);
        let other = format!("Mod_{folder}_Other.xml");
        std::fs::write(dir.path().join(&other), BEFORE).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        open(&mut app, &on);
        edit_of(&mut app, &on, A, "5").unwrap();
        let why = app
            .apply(&Action::ModSettingsOpen {
                file: other.clone(),
            })
            .unwrap_err();
        assert!(why.contains(&on), "{why}");
        assert!(edit_of(&mut app, &other, A, "5").is_err());
        app.apply(&Action::ModSettingsDiscard).unwrap();
        open(&mut app, &other);
    }

    fn of_selected_uid(app: &App, file: &str) -> u32 {
        let cache = listed(app);
        let files = app.mod_settings.files();
        cache
            .all
            .iter()
            .find(|l| files[l.at].name == file)
            .and_then(|l| l.uid)
            .unwrap()
    }

    #[test]
    fn an_active_mods_file_that_vanished_since_the_last_scan_is_flagged_reset() {
        let (mut app, dir, own, [on, off]) = editing();
        // The first scan wrote what it saw, and flagged nothing.
        let seen = scan::seen_in(own.path());
        let names: Vec<String> = serde_json::from_slice(&std::fs::read(&seen).unwrap()).unwrap();
        assert!(names.contains(&on) && names.contains(&off));
        assert!(listed(&app).reset.is_empty());

        // A file shrinking is not a file going.
        std::fs::write(dir.path().join(&on), "<a/>").unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        assert!(listed(&app).reset.is_empty());

        // An off mod's file and a file whose mod is gone: not flagged.
        let gone = "Mod_GoneModForGood_Settings.xml".to_owned();
        std::fs::write(dir.path().join(&gone), "<a/>").unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        std::fs::remove_file(dir.path().join(&off)).unwrap();
        std::fs::remove_file(dir.path().join(&gone)).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        assert!(listed(&app).reset.is_empty());

        // An active mod's file that was seen and is gone now.
        std::fs::remove_file(dir.path().join(&on)).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        let cache = listed(&app);
        assert_eq!(cache.reset.len(), 1);
        assert_eq!(cache.reset[0].file, on);
        assert!(cache.items.contains(&Item::Reset(0)));
        drop(cache);
        // It stays flagged on the next scan, until the file is back.
        app.apply(&Action::ModSettingsScan).unwrap();
        assert_eq!(listed(&app).reset.len(), 1);
        std::fs::write(dir.path().join(&on), "<a/>").unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        assert!(listed(&app).reset.is_empty());
        assert_eq!(describe(&app)["reset"], json!([]));
    }

    #[test]
    fn the_search_narrows_the_list_by_mod_class_and_file() {
        let (mut app, _dir, _own, [on, _]) = editing();
        let all = listed(&app).items.len();
        app.apply(&Action::ModSettingsSearch {
            text: "nothing like it".into(),
        })
        .unwrap();
        assert!(listed(&app).items.is_empty());
        let name = listed(&app).all[0].name.clone();
        app.apply(&Action::ModSettingsSearch {
            text: name.to_uppercase(),
        })
        .unwrap();
        assert!(!listed(&app).items.is_empty());
        app.apply(&Action::ModSettingsSearch {
            text: String::new(),
        })
        .unwrap();
        assert_eq!(listed(&app).items.len(), all);
        assert!(
            listed(&app)
                .items
                .iter()
                .any(|i| matches!(i, Item::Heading(Status::Active, _)))
        );
        let _ = on;
    }

    const CLASSED: &str = "<SettingsBlock>
	<ModSettings Class=\"Made.Up\">
		<steelCostFactor>2.0</steelCostFactor>
		<showLetters>true</showLetters>
		<alertSound>Loud</alertSound>
		<other>3</other>
	</ModSettings>
</SettingsBlock>";
    const M: &str = "SettingsBlock/ModSettings/";

    #[test]
    fn defaults_are_matched_by_key_and_changes_are_compared_by_type() {
        let (mut app, dir, _own, [on, _]) = editing();
        std::fs::write(dir.path().join(&on), CLASSED).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        open(&mut app, &on);
        let sh = shown(&app, &on).unwrap();
        let of = |raw: &str| sh.rows.iter().find(|f| f.row.raw == raw).unwrap();
        // 2.0 is not the default of 1; True and true are the same.
        let steel = of("steelCostFactor").default.as_ref().unwrap();
        assert_eq!((steel.said.as_str(), steel.differs), ("1", true));
        let letters = of("showLetters").default.as_ref().unwrap();
        assert_eq!((letters.said.as_str(), letters.differs), ("On", false));
        assert!(of("alertSound").default.as_ref().unwrap().differs);
        // Not in the class: no default, never "changed".
        assert!(of("other").default.is_none());
        assert!(sh.known);
        assert_eq!(sh.differing, 2);
        // No file edit is pending: a default is not an edit.
        assert!(app.mod_settings.edit.is_none());
    }

    #[test]
    fn reset_is_an_unsaved_edit_and_only_changed_lists_what_differs() {
        let (mut app, dir, _own, [on, off]) = editing();
        std::fs::write(dir.path().join(&on), CLASSED).unwrap();
        std::fs::write(dir.path().join(&off), CLASSED).unwrap();
        app.apply(&Action::ModSettingsScan).unwrap();
        open(&mut app, &on);
        let path = format!("{M}steelCostFactor");
        app.apply(&Action::ModSettingsResetField { path: path.clone() })
            .unwrap();
        let edit = app.mod_settings.edit.as_ref().unwrap();
        assert_eq!(edit.current.changes_from(&edit.base), 1);
        assert_eq!(edit.current.find(&path).unwrap().value, "1");
        // Written nowhere until Save.
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&on)).unwrap(),
            CLASSED
        );
        let sh = shown(&app, &on).unwrap();
        assert_eq!(sh.differing, 1);
        // A setting without a default can't be reset.
        assert!(
            app.apply(&Action::ModSettingsResetField {
                path: format!("{M}other")
            })
            .is_err()
        );

        app.apply(&Action::ModSettingsOnlyChanged { on: true })
            .unwrap();
        let sh = shown(&app, &on).unwrap();
        let raws: Vec<_> = sh.rows.iter().map(|f| f.row.raw.as_str()).collect();
        assert_eq!(raws, ["alertSound"]);
        assert!(app.mod_settings.only_changed);
        app.apply(&Action::ModSettingsOnlyChanged { on: false })
            .unwrap();
        assert_eq!(shown(&app, &on).unwrap().rows.len(), 4);

        // A mod that's off can be read with its defaults, not reset.
        app.apply(&Action::ModSettingsDiscard).unwrap();
        open(&mut app, &off);
        assert!(shown(&app, &off).unwrap().known);
        assert!(
            app.apply(&Action::ModSettingsResetField { path })
                .unwrap_err()
                .contains("off")
        );
        assert!(app.mod_settings.edit.is_none());
    }

    #[test]
    fn a_window_reads_defaults_off_its_thread() {
        let (mut app, dir, _own, [on, _]) = editing();
        std::fs::write(dir.path().join(&on), CLASSED).unwrap();
        let (woke, waited) = channel();
        app.waker = Some(std::sync::Arc::new(move || {
            let _ = woke.send(());
        }));
        app.apply(&Action::ModSettingsScan).unwrap();
        waited.recv().unwrap();
        poll(&mut app);
        open(&mut app, &on);
        for _ in 0..50 {
            if shown(&app, &on).is_some_and(|sh| sh.known) {
                break;
            }
            let _ = waited.recv_timeout(std::time::Duration::from_millis(200));
            poll(&mut app);
        }
        assert!(shown(&app, &on).unwrap().known);
    }

    #[test]
    fn a_file_without_a_class_has_no_defaults_and_no_problem() {
        let (mut app, _dir, _own, [on, _]) = editing();
        open(&mut app, &on);
        let sh = shown(&app, &on).unwrap();
        assert!(!sh.known);
        assert!(sh.rows.iter().all(|f| f.default.is_none()));
    }
}
