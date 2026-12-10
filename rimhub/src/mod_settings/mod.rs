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

pub mod scan;
pub mod write;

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
}

/// What `listed` worked out, for `(Mods::revision, ModSettings::revision)`.
pub struct Cache {
    key: (u64, u64),
    pub all: Vec<Listed>,
    /// Into `all`: what the filter lets through.
    pub shown: Vec<usize>,
}

type Listing = Result<Vec<File>, Failed>;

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
    scanning: Option<Receiver<Listing>>,
    loading: Option<(String, Receiver<View>)>,
    /// Say how many were read when the scan lands: only when it was asked for.
    announce: bool,
    cache: RefCell<Option<Cache>>,
    /// RimHub's folder in the data folder, where backups and set-aside copies go.
    pub own: Option<PathBuf>,
    /// A change to a settings file on its thread: `write::poll` lands it.
    pub writing: Option<write::Writing>,
}

impl ModSettings {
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

    fn landed(&mut self, listing: Listing) -> Option<String> {
        let said = match &listing {
            Ok(files) => tr_n!(files.len(), "{} file", "{} files"),
            Err(failed) => failed.said(),
        };
        self.read = Some(listing);
        self.revision += 1;
        // What's on show may have changed on disk.
        self.view = None;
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
    app.mod_settings.view = None;
    start_scan(app);
}

/// A made-up mod's folder name: its name's letters and digits.
pub fn made_up_folder(name: &str) -> String {
    name.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Every installed folder, lower case, with the row it is and whether that row is on.
fn folders(app: &App) -> HashMap<String, Option<(u32, bool)>> {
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

/// The files with their mods, worked out when the files, the lists or the filter change.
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
        let mut shown: Vec<usize> = (0..all.len())
            .filter(|&i| app.mod_settings.filter.takes(all[i].status))
            .collect();
        // By name: on disk a Workshop mod's files sort by its number.
        shown.sort_by_cached_key(|&i| (all[i].name.to_lowercase(), all[i].class.to_lowercase()));
        *app.mod_settings.cache.borrow_mut() = Some(Cache { key, all, shown });
    }
    Ref::map(app.mod_settings.cache.borrow(), |c| {
        c.as_ref().expect("filled above")
    })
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

/// Starts what's on screen and not read yet: the listing, then the Settings tab's file.
pub fn sync(app: &mut App) -> bool {
    let tab = tab_on_show(app);
    let wanted = tab || app.layout.contains(&Panel::ModSettings);
    let mut changed = false;
    if wanted && app.mod_settings.read.is_none() && !app.mod_settings.is_scanning() {
        start_scan(app);
        changed = true;
    }
    if !tab {
        return changed;
    }
    let Some(file) = on_show(app).map(|at| app.mod_settings.files()[at].clone()) else {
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
            Ok(listing) => Some(listing),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Failed::Unreadable(String::new()))),
        };
        if let Some(listing) = landed {
            app.mod_settings.scanning = None;
            if let Some(said) = app.mod_settings.landed(listing) {
                app.notice = said;
            }
            changed = true;
        }
    }
    if let Some((_, rx)) = &app.mod_settings.loading
        && let Ok(view) = rx.try_recv()
    {
        app.mod_settings.loading = None;
        app.mod_settings.view = Some(view);
        changed = true;
    }
    changed |= write::poll(app);
    changed | sync(app)
}

/// Lists the files; the sentence for the status bar when that finished here and was asked for.
fn start_scan(app: &mut App) -> Option<String> {
    let dir = match &app.mod_settings.source {
        Source::MadeUp => {
            let made_up = made_up(app);
            return app.mod_settings.landed(Ok(made_up));
        }
        Source::Off => return app.mod_settings.landed(Err(Failed::Off)),
        Source::Folder(dir) => dir.clone(),
    };
    let list = move || scan::list(&dir).map_err(Failed::Unreadable);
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
        None => app.mod_settings.landed(list()),
    }
}

fn load(app: &mut App, file: File) {
    let name = file.name.clone();
    app.mod_settings.loading = None;
    let known = if file.bytes > scan::MOST_BYTES {
        Some(Err(Problem::TooLarge))
    } else {
        file.made_up.as_deref().map(|text| Ok(scan::lines(text)))
    };
    let path = match (&app.mod_settings.source, known) {
        (_, Some(text)) => {
            app.mod_settings.view = Some(View { file: name, text });
            return;
        }
        (Source::Folder(dir), None) => dir.join(&name),
        _ => return,
    };
    let read = {
        let name = name.clone();
        move || View {
            file: name,
            text: scan::text(&path),
        }
    };
    match app.waker.clone() {
        Some(wake) => {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(read());
                wake();
            });
            app.mod_settings.view = None;
            app.mod_settings.loading = Some((name, rx));
        }
        None => app.mod_settings.view = Some(read()),
    }
}

/// The panel on the Mods screen, opened if it was closed.
fn show_panel(app: &mut App) {
    app.show(Screen::Mods);
    if !app.layout.contains(&Panel::ModSettings) {
        app.layout
            .dock_at_root(Panel::ModSettings, DockEdge::Right, 0.3);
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
        _ => unreachable!("only mod settings actions come here"),
    })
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
        "files": all,
        "viewing": viewing,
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
        assert_eq!(scan::text(&big), Err(Problem::TooLarge));
        assert_eq!(
            scan::text(&dir.path().join("Mod_a_B.xml")),
            Ok(vec!["<x/>".to_owned()])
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
}
