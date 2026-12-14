//! The app's side of modpacks: the export and import dialogs' state, the threads that make and
//! read a pack, and the actions. The format is in the parent module; the one write of the
//! game's settings goes through `mod_settings::write::import`.
//!
//! Export: `ModpackExportAsk` opens a dialog over the load order's settings files (those of the
//! mods that are on ticked); its button asks for a path and answers `ModpackExportTo`, which
//! gathers everything on a thread. Import: `ModpackImportFrom` reads and checks the zip on a
//! thread and works out, per settings file, whether it's new, changes yours or is the same;
//! `ModpackImportConfirm` adds the list to Lists (nothing reaches `ModsConfig.xml` until the
//! player uses it and saves) and writes the ticked files as one journal entry.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use rimstack_core::base::atomic_file;
use rimstack_core::rimworld::id::fold;
use rimstack_core::rimworld::workshop::is_id;

use super::{Manifest, ModEntry, Pack, SettingEntry, Source};
use crate::app::{Action, App};
use crate::downloads;
use crate::info::workshop_page;
use crate::language::tr;
use crate::layout::Screen;
use crate::mod_settings::scan::{self, Problem};
use crate::mod_settings::write::{self, Before};
use crate::mod_settings::{self, Source as Where};
use crate::model::Side;
use crate::{tr, tr_n};

mod drafts;
#[derive(Default)]
pub struct Modpack {
    pub editor: drafts::Editor,
    pub export: Option<Draft>,
    pub import: Option<Preview>,
    /// The screen an export workspace was opened from, when that wasn't the Lists page.
    pub return_to: Option<Screen>,
    /// The export workspace's narrow view: the pack's details instead of its mods.
    pub details: bool,
    /// A saved draft to open once the editor has read the library.
    pub open_draft: Option<String>,
    exporting: Option<Receiver<Result<String, String>>>,
    reading: Option<Receiver<Result<Preview, String>>>,
    /// Bumped when either dialog's rows change, so lists re-key only then.
    pub revision: u64,
}

impl Modpack {
    pub fn busy(&self) -> bool {
        self.exporting.is_some() || self.reading.is_some()
    }
}

/// Bind local settings to both the list name and its exact order. A name never becomes a path.
#[derive(Clone, PartialEq)]
pub struct Profile {
    name: String,
    ids: Vec<String>,
    path: PathBuf,
}

impl Profile {
    fn current(app: &App, name: &str) -> Result<Self, String> {
        let kept = app
            .lists
            .find(name)
            .ok_or_else(|| tr("Select a saved list first"))?;
        let ids = crate::lists::active_ids(app);
        if ids.is_empty() || !kept.ids.iter().map(|id| fold(id)).eq(ids.iter().cloned()) {
            return Err(tr("Load this list before using its settings").into());
        }
        let own = app
            .lists
            .own
            .as_ref()
            .ok_or_else(|| tr("Profile storage is unavailable in this session"))?;
        let key =
            serde_json::to_vec(&(kept.name.to_lowercase(), &ids)).map_err(|e| e.to_string())?;
        let path =
            own.join("profiles")
                .join(format!("{}.{}", write::sha256(&key), super::EXTENSION));
        Ok(Self {
            name: kept.name.clone(),
            ids,
            path,
        })
    }

    fn verify(&self, app: &App) -> Result<(), String> {
        if Self::current(app, &self.name)? != *self {
            return Err(tr("The profile changed. Open its settings again").into());
        }
        Ok(())
    }
}

/// The export dialog: the name and which settings files go in.
pub struct Draft {
    pub profile: Option<Profile>,
    pub name: String,
    /// The load order, in order, each with its tick.
    pub picks: Vec<DraftMod>,
    /// Waiting for the settings listing to land.
    pub waiting: bool,
    pub files: Vec<DraftFile>,
}

pub struct DraftMod {
    pub source: String,
    pub active: bool,
    pub query: String,
    pub uid: u32,
    pub name: String,
    pub package_id: String,
    pub on: bool,
}

impl Draft {
    pub fn mods_on(&self) -> usize {
        self.picks.iter().filter(|m| m.on).count()
    }

    /// Match the installed copy, including when multiple variants share a package ID.
    pub fn file_locked(&self, f: &DraftFile) -> bool {
        !self.picks.iter().any(|p| p.uid == f.uid && p.on)
    }

    fn follow_mods(&mut self, only: Option<&str>) {
        let selected: HashSet<_> = self.picks.iter().filter(|p| p.on).map(|p| p.uid).collect();
        for f in &mut self.files {
            if only.is_none_or(|id| id == f.package_id) {
                f.on = f.active && selected.contains(&f.uid);
            }
        }
    }
}

pub struct DraftFile {
    pub uid: u32,
    pub query: String,
    pub file: String,
    pub mod_name: String,
    pub package_id: String,
    /// The mod's folder in `Config`'s file names, as written.
    pub folder: String,
    pub bytes: u64,
    pub on: bool,
    /// The mod is in the load order (its file is ticked at first).
    pub active: bool,
    pub made_up: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    New,
    Changed,
    Same,
}

/// A settings file of a pack being imported.
pub struct Incoming {
    /// The name it would be written under here (the author's folder swapped for ours).
    pub file: String,
    pub mod_name: String,
    pub status: Status,
    pub on: bool,
    pub bytes: Vec<u8>,
    pub expected: Before,
}

pub struct Missing {
    pub package_id: String,
    pub name: String,
    pub source: Source,
    pub on: bool,
    usable: bool,
}

impl Missing {
    fn new(package_id: String, name: String, source: Source) -> Self {
        let usable = match &source {
            Source::Workshop { id } => id.len() <= 20 && is_id(id),
            Source::Git { url } => usable_git_link(url),
            Source::Local => false,
        };
        Self {
            package_id,
            name,
            source,
            on: usable,
            usable,
        }
    }

    pub fn usable(&self) -> bool {
        self.usable
    }

    fn link(&self) -> Option<String> {
        match &self.source {
            Source::Workshop { id } if self.usable => Some(workshop_page(id)),
            Source::Git { url } if self.usable => Some(url.clone()),
            _ => None,
        }
    }

    fn download(&self) -> Option<(downloads::Kind, &str, &str)> {
        match &self.source {
            Source::Workshop { id } if self.on && self.usable => {
                Some((downloads::Kind::Item, id, &self.name))
            }
            Source::Git { url } if self.on && self.usable => {
                Some((downloads::Kind::Git, url, &self.name))
            }
            _ => None,
        }
    }
}

fn usable_git_link(link: &str) -> bool {
    let Some(rest) = link.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // The Git downloader uses the final slash-delimited part as a folder name.
    // A colon there can address a drive or an alternate data stream on Windows.
    // It must be a plain name too: `..`, `.` or nothing would put the clone outside Mods
    // (or into Mods itself).
    let windows_path = link.rsplit('/').next().is_none_or(|leaf| {
        leaf.is_empty()
            || leaf.starts_with('.')
            || !leaf
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    });
    !authority.is_empty()
        && !authority.contains('@')
        && !windows_path
        && !link.contains('\\')
        && link.chars().count() <= 500
        && !link.chars().any(|c| c.is_whitespace() || c.is_control())
        && url::Url::parse(link).is_ok_and(|url| url.has_host())
}

/// A pack that passed its checks, as the preview dialog shows it.
pub struct Preview {
    pub profile: Option<Profile>,
    pub name: String,
    pub made_with: String,
    pub ids: Vec<String>,
    pub missing: Vec<Missing>,
    pub queued: Option<usize>,
    pub files: Vec<Incoming>,
    /// "Made on 1.5, you run 1.6", when they differ.
    pub warning: Option<String>,
}

// ---- Export ----

enum Kind {
    Workshop(String),
    Git(PathBuf),
    Local,
}

struct ModIn {
    package_id: String,
    name: String,
    version: Option<String>,
    kind: Kind,
}

struct FileIn {
    file: String,
    package_id: String,
    folder: String,
    made_up: Option<String>,
}

struct ExportJob {
    profile: bool,
    path: PathBuf,
    name: String,
    game_version: String,
    mods: Vec<ModIn>,
    files: Vec<FileIn>,
    config: Option<PathBuf>,
}

/// `<name>.rhml`: the extension is added when the player's name lacks it.
fn with_extension(path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    match path.extension() {
        Some(e) if e.eq_ignore_ascii_case(super::EXTENSION) => path,
        _ => {
            let mut name = path.into_os_string();
            name.push(".");
            name.push(super::EXTENSION);
            PathBuf::from(name)
        }
    }
}

fn made_with() -> String {
    format!("{} {}", crate::brand::NAME, env!("CARGO_PKG_VERSION"))
}

/// Blocks on the disk (settings files, `.git/config`): call it on a thread.
fn export(job: ExportJob) -> Result<String, String> {
    let mut files = Vec::new();
    let mut settings = Vec::new();
    for item in &job.files {
        let bytes = match (&item.made_up, &job.config) {
            (Some(text), _) => text.clone().into_bytes(),
            (None, Some(config)) => {
                scan::read(&config.join(&item.file)).map_err(|why| match why {
                    Problem::TooLarge => tr!("{} is too large to put in a modpack", item.file),
                    Problem::Unreadable(e) => tr!("{} can't be read: {}", item.file, e),
                })?
            }
            (None, None) => return Err(tr("There is no settings folder to read from").into()),
        };
        settings.push(SettingEntry {
            file: item.file.clone(),
            package_id: item.package_id.clone(),
            folder: Some(item.folder.clone()).filter(|f| !f.is_empty()),
            sha256: write::sha256(&bytes),
            bytes: bytes.len() as u64,
        });
        files.push(bytes);
    }
    let mods = job
        .mods
        .iter()
        .enumerate()
        .map(|(at, m)| ModEntry {
            package_id: m.package_id.clone(),
            name: m.name.clone(),
            source: match &m.kind {
                Kind::Workshop(id) => Source::Workshop { id: id.clone() },
                Kind::Git(path) => rimstack_core::sources::git::page(path)
                    .map_or(Source::Local, |url| Source::Git { url }),
                Kind::Local => Source::Local,
            },
            version: m.version.clone(),
            active_index: at,
        })
        .collect::<Vec<_>>();
    let ids = job.mods.iter().map(|m| m.package_id.clone()).collect();
    let manifest = Manifest {
        format: super::FORMAT.into(),
        format_version: super::VERSION,
        name: job.name.clone(),
        made_with: made_with(),
        game_version: job.game_version.clone(),
        mods,
        settings,
    };
    let (n_mods, n_files) = (manifest.mods.len(), manifest.settings.len());
    let bytes = super::write(&Pack::new(manifest, files, ids))?;
    if job.profile {
        // Never replace a usable local capture with an archive the reader would reject.
        super::read(&bytes)?;
    }
    atomic_file::write(&job.path, &bytes)
        .map_err(|e| tr!("The modpack couldn't be saved: {}", e))?;
    if job.profile {
        return Ok(tr!("Saved settings for {}", job.name));
    }
    Ok(crate::tr_count!(
        n_mods,
        "Exported {} to {}: {} mod, {} settings files",
        "Exported {} to {}: {} mods, {} settings files",
        job.name,
        job.path.display(),
        n_mods,
        n_files
    ))
}

fn source_name(app: &App, uid: u32) -> String {
    if app.mods.get(uid).is_some_and(crate::model::is_official) {
        return tr("Official").into();
    }
    match kind_of(app, uid) {
        Kind::Workshop(_) => tr("Workshop").into(),
        Kind::Git(_) => "Git".into(),
        Kind::Local => tr("Local").into(),
    }
}
fn ask_export(app: &mut App, profile: Option<Profile>) -> Result<String, String> {
    let mut picks: Vec<DraftMod> = app
        .mods
        .list(Side::Active)
        .iter()
        .filter_map(|&uid| {
            let m = app.mods.get(uid)?;
            let source = source_name(app, uid);
            Some(DraftMod {
                source: source.clone(),
                active: true,
                query: format!("{} {} {}", m.name, crate::lists::id_of(m), source).to_lowercase(),
                uid,
                name: m.name.clone(),
                package_id: crate::lists::id_of(m),
                on: true,
            })
        })
        .collect();
    if picks.is_empty() {
        return Err(tr("The load order is empty, so there is nothing to export").into());
    }
    if app.modpack.exporting.is_some() {
        return Err(tr("Already exporting a modpack").into());
    }
    let name = profile
        .as_ref()
        .map(|p| p.name.clone())
        .or_else(|| app.lists.chosen.clone())
        .unwrap_or_else(|| tr("My modpack").to_owned());
    let editing = profile.is_none();
    if editing {
        let mut seen: HashSet<_> = picks.iter().map(|p| p.package_id.clone()).collect();
        for &uid in app.mods.list(Side::Inactive) {
            let Some(m) = app.mods.get(uid) else { continue };
            let package_id = crate::lists::id_of(m);
            if !seen.insert(package_id.clone()) {
                continue;
            }
            let source = source_name(app, uid);
            picks.push(DraftMod {
                uid,
                name: m.name.clone(),
                query: format!("{} {} {}", m.name, package_id, source).to_lowercase(),
                package_id,
                source,
                active: false,
                on: false,
            });
        }
        app.modpack.editor.start(&name);
    }
    app.modpack.export = Some(Draft {
        profile,
        name,
        picks,
        waiting: true,
        files: Vec::new(),
    });
    app.modpack.revision += 1;
    if app.mod_settings.read.is_none() && !app.mod_settings.is_scanning() {
        mod_settings::start_scan(app);
    }
    fill(app);
    if editing && app.lists.own.is_some() && !app.modpack.editor.busy() {
        let _ = drafts::run(app, &Action::ModpackDraftRefresh);
    }
    if editing {
        // The workspace lives on the Lists page: go there, and back to here when it closes.
        app.modpack.details = false;
        app.modpack.return_to = (app.screen != Screen::Lists).then_some(app.screen);
        if app.modpack.return_to.is_some() {
            app.show(Screen::Lists);
        }
    }
    Ok(tr("Choose what goes in the modpack").into())
}

/// Goes back to the screen an export was opened from, taking that visit off the history the way
/// Back does (`show` records the Lists visit it leaves; that isn't one to go back to).
fn back_to(app: &mut App, from: Screen) {
    if app.screen == from {
        return;
    }
    if app.screen_history.last() == Some(&from) {
        app.screen_history.pop();
    }
    app.show(from);
    app.screen_history.pop();
    match from {
        Screen::Saves => crate::saves::wanted(app),
        Screen::Stats => crate::stats::wanted(app),
        _ => {}
    }
}

/// Fills the open export dialog once the settings listing has landed.
fn fill(app: &mut App) -> bool {
    if !app.modpack.export.as_ref().is_some_and(|d| d.waiting) || app.mod_settings.read.is_none() {
        return false;
    }
    let folders = mod_settings::folders(app);
    let files: Vec<DraftFile> = {
        let listed = mod_settings::listed(app);
        listed
            .all
            .iter()
            .filter_map(|l| {
                let uid = l.uid?;
                let file = app.mod_settings.files().get(l.at)?;
                let m = app.mods.get(uid)?;
                let folder = scan::folder_of(&file.name, &folders)
                    .map(|(folder, _)| scan::parts(&file.name, Some(folder)).0.to_owned())
                    .unwrap_or_default();
                Some(DraftFile {
                    uid,
                    query: format!(
                        "{} {} {} {}",
                        m.name,
                        crate::lists::id_of(m),
                        file.name,
                        source_name(app, uid)
                    )
                    .to_lowercase(),
                    file: file.name.clone(),
                    mod_name: m.name.clone(),
                    package_id: crate::lists::id_of(m),
                    folder,
                    bytes: file.bytes,
                    on: l.status == mod_settings::Status::Active,
                    active: l.status == mod_settings::Status::Active,
                    made_up: file.made_up.clone(),
                })
            })
            .collect()
    };
    if let Some(draft) = &mut app.modpack.export {
        draft.files = files;
        let offered: HashSet<_> = draft.picks.iter().map(|p| p.uid).collect();
        draft.files.retain(|f| offered.contains(&f.uid));
        if draft.profile.is_some() {
            draft.files.retain(|f| f.active);
            for f in &mut draft.files {
                f.on = false;
            }
        }
        if draft.profile.is_none() {
            draft.follow_mods(None);
        }
        draft.waiting = false;
    }
    app.modpack.revision += 1;
    true
}

/// What the Workshop, Git or nothing says about where a mod came from, from what is in memory;
/// the Git remote is read on the export thread.
fn kind_of(app: &App, uid: u32) -> Kind {
    if let Some(id) = crate::unsubscribe::workshop_id(app, uid) {
        return Kind::Workshop(id);
    }
    let installed = app
        .mods
        .get(uid)
        .and_then(|m| m.installed)
        .zip(app.game.as_ref())
        .and_then(|(at, game)| game.library.get(at));
    match installed {
        Some(i) if i.git => Kind::Git(i.path.clone()),
        _ => Kind::Local,
    }
}

fn export_to(app: &mut App, path: Option<&str>) -> Result<String, String> {
    let draft = app
        .modpack
        .export
        .as_ref()
        .ok_or_else(|| tr("No modpack is being made; ask for Export modpack first"))?;
    if app.modpack.exporting.is_some() {
        return Err(tr("Already exporting a modpack").into());
    }
    if draft.waiting {
        return Err(tr("Still reading the mod settings").into());
    }
    if draft.profile.is_none() && app.modpack.editor.name.text.trim().is_empty() {
        return Err(tr("Enter a modpack name").into());
    }
    let path = match (&draft.profile, path) {
        (None, Some(path)) => with_extension(path),
        (Some(profile), None) => {
            profile.verify(app)?;
            if !draft.files.iter().any(|f| f.on) {
                return Err(tr("Select at least one settings file").into());
            }
            profile.path.clone()
        }
        _ => return Err(tr("Open the matching settings dialog first").into()),
    };
    let mods: Vec<ModIn> = draft
        .picks
        .iter()
        .filter(|p| p.on)
        .filter_map(|p| {
            let uid = p.uid;
            let m = app.mods.get(uid)?;
            Some(ModIn {
                package_id: crate::lists::id_of(m),
                name: m.name.clone(),
                version: Some(m.version.clone()).filter(|v| !v.is_empty()),
                kind: kind_of(app, uid),
            })
        })
        .collect();
    if !mods.iter().map(|m| &m.package_id).eq(draft
        .picks
        .iter()
        .filter(|p| p.on)
        .map(|p| &p.package_id))
    {
        return Err(tr("Installed mods changed. Reopen the modpack editor.").into());
    }
    if let Some(profile) = &draft.profile
        && !mods.iter().map(|m| &m.package_id).eq(&profile.ids)
    {
        return Err(tr("The profile changed. Open its settings again").into());
    }
    let files = draft
        .files
        .iter()
        .filter(|f| f.on && !draft.file_locked(f))
        .map(|f| FileIn {
            file: f.file.clone(),
            package_id: f.package_id.clone(),
            folder: f.folder.clone(),
            made_up: f.made_up.clone(),
        })
        .collect::<Vec<_>>();
    if mods.is_empty() && files.is_empty() {
        return Err(tr("Nothing is ticked, so there is nothing to put in the modpack").into());
    }
    let config = match &app.mod_settings.source {
        Where::Folder(dir) => Some(dir.clone()),
        _ => None,
    };
    let job = ExportJob {
        path,
        profile: draft.profile.is_some(),
        name: if draft.profile.is_some() {
            draft.name.clone()
        } else {
            app.modpack.editor.name.text.trim().to_owned()
        },
        game_version: app
            .game
            .as_ref()
            .map(|g| g.library.game_version.clone())
            .unwrap_or_default(),
        mods,
        files,
        config,
    };
    match app.waker.clone() {
        Some(wake) => {
            let (send, receive) = channel();
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                let _ = send.send(export(job));
                wake();
            });
            app.modpack.exporting = Some(receive);
            Ok(tr("Making the modpack…").into())
        }
        None => {
            let said = export(job)?;
            app.modpack.export = None;
            app.modpack.revision += 1;
            Ok(said)
        }
    }
}

// ---- Import ----

/// What this install has, for working out a pack's differences off the window's thread.
pub struct Local {
    /// Folded package ids of the installed mods.
    pub installed: HashSet<String>,
    /// Folded package id to the folder name the mod has in `Config`'s file names.
    pub folders: HashMap<String, String>,
    pub config: Option<PathBuf>,
    /// A made-up game's settings text, by file name.
    pub made_up: HashMap<String, String>,
    pub game_version: String,
}

fn local_of(app: &App) -> Local {
    let by_id = crate::lists::by_id(app);
    let library = app.game.as_ref().map(|g| &g.library);
    let mut folders = HashMap::new();
    for (id, &uid) in &by_id {
        let Some(m) = app.mods.get(uid) else { continue };
        let folder = match m.installed.and_then(|at| library?.get(at)) {
            Some(installed) => installed.folder.clone(),
            None if m.installed.is_none() => mod_settings::made_up_folder(&m.name),
            None => continue,
        };
        folders.insert(id.clone(), folder);
    }
    let (config, made_up) = match &app.mod_settings.source {
        Where::Folder(dir) => (Some(dir.clone()), HashMap::new()),
        _ => (
            None,
            app.mod_settings
                .files()
                .iter()
                .filter_map(|f| Some((f.name.clone(), f.made_up.clone()?)))
                .collect(),
        ),
    };
    Local {
        installed: by_id.keys().cloned().collect(),
        folders,
        config,
        made_up,
        game_version: library.map(|l| l.game_version.clone()).unwrap_or_default(),
    }
}

/// `1.6.4871 rev598` is `1.6`.
fn short_version(version: &str) -> String {
    version
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()
        .unwrap_or_default()
        .split('.')
        .take(2)
        .collect::<Vec<_>>()
        .join(".")
}

/// The name a pack's settings file takes here: the author's folder in it swapped for the folder
/// the mod has on this install. Left as it is when the mod isn't installed, the folder isn't
/// known, or the result wouldn't be a settings file's name.
pub fn destination(entry: &SettingEntry, source: Option<&Source>, local: Option<&str>) -> String {
    let Some(local) = local else {
        return entry.file.clone();
    };
    let lower = entry.file.to_lowercase();
    let mut candidates: Vec<String> = Vec::new();
    candidates.extend(entry.folder.clone());
    if let Some(Source::Workshop { id }) = source {
        candidates.push(id.clone());
    }
    // Longest first: `123_456` before `123`.
    candidates.sort_by_key(|c| std::cmp::Reverse(c.len()));
    let class = candidates.iter().find_map(|folder| {
        let start = format!("mod_{}_", folder.to_lowercase());
        let rest = lower.strip_prefix(&start)?;
        let class = entry.file.get(entry.file.len() - rest.len()..)?;
        Some(class.to_owned())
    });
    match class {
        Some(class) => {
            let name = format!("Mod_{local}_{class}");
            if write::check_name(&name).is_ok() {
                name
            } else {
                entry.file.clone()
            }
        }
        None => entry.file.clone(),
    }
}

/// Blocks on the disk (the files here that would be changed): call it on a thread.
fn preview(pack: Pack, local: &Local) -> Preview {
    let Pack {
        manifest,
        ids,
        list_version: _,
        files,
    } = pack;
    let entry_of = |id: &str| {
        manifest
            .mods
            .iter()
            .find(|m| fold(&m.package_id) == fold(id))
    };
    let mut missing: Vec<Missing> = Vec::new();
    for id in &ids {
        if local.installed.contains(&fold(id))
            || missing.iter().any(|m| fold(&m.package_id) == fold(id))
        {
            continue;
        }
        let entry = entry_of(id);
        missing.push(Missing::new(
            id.clone(),
            entry.map_or_else(|| id.clone(), |e| e.name.clone()),
            entry.map_or(Source::Local, |e| e.source.clone()),
        ));
    }
    let mut incoming: Vec<Incoming> = Vec::new();
    for (entry, bytes) in manifest.settings.iter().zip(files) {
        let mod_entry = entry_of(&entry.package_id);
        let file = destination(
            entry,
            mod_entry.map(|m| &m.source),
            local
                .folders
                .get(&fold(&entry.package_id))
                .map(String::as_str),
        );
        if incoming.iter().any(|i| i.file.eq_ignore_ascii_case(&file)) {
            continue;
        }
        let verdict = |old: &[u8]| {
            let hash = Before::Bytes(write::sha256(old));
            if old == bytes.as_slice() {
                (Status::Same, hash)
            } else {
                (Status::Changed, hash)
            }
        };
        let (status, expected) = match &local.config {
            Some(config) => match scan::read(&config.join(&file)) {
                Ok(old) => verdict(&old),
                // The write path refuses a file this large, and says so.
                Err(Problem::TooLarge) => (Status::Changed, Before::Bytes(String::new())),
                Err(Problem::Unreadable(_)) => (Status::New, Before::Absent),
            },
            None => match local.made_up.get(&file) {
                Some(old) => verdict(old.as_bytes()),
                None => (Status::New, Before::Absent),
            },
        };
        incoming.push(Incoming {
            file,
            mod_name: mod_entry.map_or_else(|| entry.package_id.clone(), |m| m.name.clone()),
            status,
            on: status != Status::Same,
            bytes,
            expected,
        });
    }
    let (theirs, ours) = (
        short_version(&manifest.game_version),
        short_version(&local.game_version),
    );
    let warning = (!theirs.is_empty() && !ours.is_empty() && theirs != ours)
        .then(|| tr!("Made on RimWorld {}; you run {}", theirs, ours));
    Preview {
        profile: None,
        name: manifest.name,
        made_with: manifest.made_with,
        ids,
        missing,
        queued: None,
        files: incoming,
        warning,
    }
}

/// Blocks on the disk: call it on a thread.
fn read_pack(path: &Path, local: &Local, profile: Option<Profile>) -> Result<Preview, String> {
    let about = std::fs::metadata(path).map_err(|e| {
        if profile.is_some() && e.kind() == std::io::ErrorKind::NotFound {
            tr("No settings saved for this list and load order").to_owned()
        } else {
            tr!("The modpack can't be read: {}", e)
        }
    })?;
    if about.len() > super::MOST_TOTAL {
        return Err(tr("The modpack is too large").into());
    }
    let bytes = std::fs::read(path).map_err(|e| tr!("The modpack can't be read: {}", e))?;
    let pack = super::read(&bytes)?;
    if let Some(profile) = profile {
        let members: HashSet<_> = profile.ids.iter().map(String::as_str).collect();
        if pack.ids != profile.ids
            || !pack.manifest.name.eq_ignore_ascii_case(&profile.name)
            || pack
                .manifest
                .settings
                .iter()
                .any(|entry| !members.contains(entry.package_id.as_str()))
        {
            return Err(tr("This settings archive does not match the selected profile").into());
        }
        let n = pack.manifest.settings.len();
        let mut shown = preview(pack, local);
        if !shown.missing.is_empty() || shown.files.len() != n {
            return Err(tr("Some profile settings no longer match this installation").into());
        }
        for file in &mut shown.files {
            file.on = false;
        }
        // Settings are optional and must never add another list or change the staged order.
        shown.ids.clear();
        shown.profile = Some(profile);
        Ok(shown)
    } else {
        Ok(preview(pack, local))
    }
}

fn import_from(app: &mut App, path: PathBuf, profile: Option<Profile>) -> Result<String, String> {
    if app.modpack.reading.is_some() {
        return Err(tr("Already reading a modpack").into());
    }
    let local = local_of(app);
    match app.waker.clone() {
        Some(wake) => {
            let (send, receive) = channel();
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                let _ = send.send(read_pack(&path, &local, profile));
                wake();
            });
            app.modpack.reading = Some(receive);
            Ok(tr("Reading the modpack…").into())
        }
        None => {
            let shown = read_pack(&path, &local, profile)?;
            Ok(open_preview(app, shown))
        }
    }
}

fn open_preview(app: &mut App, shown: Preview) -> String {
    let said = tr!("Read the modpack {}", shown.name);
    app.modpack.import = Some(shown);
    app.modpack.revision += 1;
    said
}

/// A list name that isn't taken: `name`, then `name 2`, `name 3`…
fn free_name(app: &App, name: &str) -> String {
    let name = name.trim();
    let name = if name.is_empty() {
        tr("Imported modpack").to_owned()
    } else {
        name.to_owned()
    };
    if app.lists.find(&name).is_none() {
        return name;
    }
    (2..)
        .map(|n| format!("{name} {n}"))
        .find(|n| app.lists.find(n).is_none())
        .expect("names don't run out")
}

fn import_confirm(app: &mut App) -> Result<String, String> {
    let Some(shown) = &app.modpack.import else {
        return Err(tr("No modpack is waiting to be imported").into());
    };
    if let Some(profile) = &shown.profile {
        profile.verify(app)?;
        if !shown.files.iter().any(|f| f.on) {
            return Err(tr("Select at least one settings file").into());
        }
    }
    let chosen: Vec<(String, Before, Vec<u8>)> = shown
        .files
        .iter()
        .filter(|f| f.on)
        .map(|f| (f.file.clone(), f.expected.clone(), f.bytes.clone()))
        .collect();
    if !chosen.is_empty() && app.live.running {
        return Err(write::running_says());
    }
    let (list, ids) = (shown.name.clone(), shown.ids.clone());
    let list_name = (!ids.is_empty()).then(|| free_name(app, &list));
    let n_files = chosen.len();
    let n_mods = ids.len();
    let mut said = Vec::new();
    if let Some(name) = &list_name {
        said.push(crate::tr_count!(
            n_mods,
            "added the list {} ({} mod)",
            "added the list {} ({} mods)",
            format!("{name:?}"),
            n_mods
        ));
    }
    let mut working = None;
    if !chosen.is_empty() {
        let what = tr!("Imported the settings of a modpack: {} files", n_files);
        let done = tr_n!(
            n_files,
            "Imported {} settings file. Take back in History",
            "Imported {} settings files. Take back in History"
        );
        // Refusals (the game, a folder, a file read since) come before anything is changed.
        working = Some(write::import(
            app,
            chosen,
            what,
            tr_n!(
                n_files,
                "Writing {} settings file…",
                "Writing {} settings files…"
            ),
            done,
        )?);
    }
    if let Some(name) = &list_name {
        let waker = app.waker.clone();
        app.lists.keep(name, ids, waker.as_ref())?;
    }
    app.modpack.import = None;
    app.modpack.revision += 1;
    // With a window the files are still being written: the status bar says so, then lands.
    let head = said.join("; ");
    Ok(match (head.is_empty(), working) {
        (true, Some(working)) => working,
        (false, Some(working)) => format!("{}; {}", capitalized(&head), working.to_lowercase()),
        (false, None) => capitalized(&head),
        (true, None) => tr("Nothing to import").into(),
    })
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn poll(app: &mut App) -> bool {
    let mut changed = fill(app) | app.modpack.editor.poll();
    // A draft opened from the Lists page waits for the library and the settings to land.
    if let Some(name) = app.modpack.open_draft.clone()
        && app
            .modpack
            .export
            .as_ref()
            .is_some_and(|d| d.profile.is_none() && !d.waiting)
        && app.modpack.editor.ready()
    {
        app.modpack.open_draft = None;
        app.notice = drafts::run(app, &Action::ModpackDraftOpen { name }).unwrap_or_else(|why| why);
        changed = true;
    }
    if let Some(receive) = &app.modpack.exporting {
        match receive.try_recv() {
            Err(TryRecvError::Empty) => {}
            other => {
                app.modpack.exporting = None;
                app.notice = match other {
                    Ok(Ok(said)) => {
                        app.modpack.export = None;
                        said
                    }
                    Ok(Err(why)) => why,
                    _ => tr("The export stopped before it finished").into(),
                };
                app.modpack.revision += 1;
                changed = true;
            }
        }
    }
    if let Some(receive) = &app.modpack.reading {
        match receive.try_recv() {
            Err(TryRecvError::Empty) => {}
            other => {
                app.modpack.reading = None;
                app.notice = match other {
                    Ok(Ok(shown)) => open_preview(app, shown),
                    Ok(Err(why)) => why,
                    _ => tr("Reading the modpack stopped before it finished").into(),
                };
                changed = true;
            }
        }
    }
    changed
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    Ok(match action {
        Action::ProfileCapture { name } | Action::ProfileReview { name } => {
            if app.modpack.busy() || app.modpack.export.is_some() || app.modpack.import.is_some() {
                return Err(tr("Finish the open modpack first").into());
            }
            let profile = Profile::current(app, name)?;
            if matches!(action, Action::ProfileCapture { .. }) {
                ask_export(app, Some(profile))?;
                tr("Choose which settings to keep with this list").into()
            } else {
                import_from(app, profile.path.clone(), Some(profile))?
            }
        }
        // From the Lists page, a draft opens the workspace first and then the draft once read.
        Action::ModpackDraftOpen { name } if app.modpack.export.is_none() => {
            ask_export(app, None)?;
            app.modpack.open_draft = Some(name.clone());
            tr("Opening the draft…").into()
        }
        Action::ModpackDraftEdit { .. }
        | Action::ModpackDraftSave
        | Action::ModpackDraftOpen { .. }
        | Action::ModpackDraftRefresh => match drafts::run(app, action) {
            Ok(s) => s,
            Err(err) => {
                app.modpack.editor.status = err.clone();
                return Err(err);
            }
        },
        Action::ProfileStore => export_to(app, None)?,
        Action::ModpackExportAsk => ask_export(app, None)?,
        Action::ModpackExportMod { .. } | Action::ModpackExportMods { .. }
            if app
                .modpack
                .export
                .as_ref()
                .is_some_and(|d| d.profile.is_some()) =>
        {
            return Err(tr("Profile settings use the entire saved list").into());
        }
        Action::ModpackExportToggle { file } => {
            let draft = app
                .modpack
                .export
                .as_mut()
                .ok_or_else(|| tr("No modpack is being made"))?;
            let item = draft
                .files
                .iter_mut()
                .find(|f| f.file.eq_ignore_ascii_case(file))
                .ok_or_else(|| tr!("{} isn't one of the settings files offered", file))?;
            let name = item.file.clone();
            if draft.file_locked(draft.files.iter().find(|f| f.file == name).unwrap()) {
                return Err(tr!("{} stays out because its mod is left out", name));
            }
            let item = draft.files.iter_mut().find(|f| f.file == name).unwrap();
            item.on = !item.on;
            let said = if item.on {
                tr!("{} goes in the modpack", item.file)
            } else {
                tr!("{} stays out of the modpack", item.file)
            };
            app.modpack.revision += 1;
            said
        }
        Action::ModpackExportMod { name } => {
            let uid = app.named(name)?;
            let draft = app
                .modpack
                .export
                .as_mut()
                .ok_or_else(|| tr("No modpack is being made"))?;
            let at = draft
                .picks
                .iter()
                .position(|p| p.uid == uid)
                .ok_or_else(|| tr!("{} isn't in the load order", name))?;
            draft.picks[at].on = !draft.picks[at].on;
            let (on, shown, id) = (
                draft.picks[at].on,
                draft.picks[at].name.clone(),
                draft.picks[at].package_id.clone(),
            );
            draft.follow_mods(Some(&id));
            app.modpack.revision += 1;
            if on {
                tr!("{} goes in the modpack", shown)
            } else {
                tr!("{} stays out of the modpack", shown)
            }
        }
        Action::ModpackExportMods { all } => {
            let draft = app
                .modpack
                .export
                .as_mut()
                .ok_or_else(|| tr("No modpack is being made"))?;
            for p in &mut draft.picks {
                p.on = *all && p.active;
            }
            draft.follow_mods(None);
            app.modpack.revision += 1;
            if *all {
                tr("Selected the active mods").into()
            } else {
                tr("No mod goes in the modpack").into()
            }
        }
        Action::ModpackExportCancel => {
            let draft = app
                .modpack
                .export
                .take()
                .ok_or_else(|| tr("No modpack is being made"))?;
            app.modpack.revision += 1;
            app.modpack.open_draft = None;
            app.modpack.details = false;
            // A workspace opened from another screen goes back to it.
            if let Some(from) = app.modpack.return_to.take()
                && draft.profile.is_none()
            {
                back_to(app, from);
            }
            tr("Cancelled the export").into()
        }
        Action::ModpackExportTo { path } => export_to(app, Some(path))?,
        Action::ModpackImportFrom { path } => import_from(app, PathBuf::from(path), None)?,
        Action::ModpackImportToggle { file } => {
            let shown = app
                .modpack
                .import
                .as_mut()
                .ok_or_else(|| tr("No modpack is waiting to be imported"))?;
            let item = shown
                .files
                .iter_mut()
                .find(|f| f.file.eq_ignore_ascii_case(file))
                .ok_or_else(|| tr!("{} isn't in this modpack", file))?;
            item.on = !item.on;
            let said = if item.on {
                tr!("{} will be written", item.file)
            } else {
                tr!("{} will be left as it is", item.file)
            };
            app.modpack.revision += 1;
            said
        }
        Action::ModpackMissingToggle { .. }
        | Action::ModpackGetMissing
        | Action::ModpackCopyLinks => missing_action(app, action)?,
        Action::ModpackImportCancel => {
            if app.modpack.import.take().is_none() {
                return Err(tr("No modpack is waiting to be imported").into());
            }
            app.modpack.revision += 1;
            tr("Cancelled the import").into()
        }
        Action::ModpackImportConfirm => import_confirm(app)?,
        _ => unreachable!("only modpack actions come here"),
    })
}

fn missing_action(app: &mut App, action: &Action) -> Result<String, String> {
    let shown = app
        .modpack
        .import
        .as_mut()
        .ok_or_else(|| tr("No modpack is waiting to be imported"))?;
    Ok(match action {
        Action::ModpackMissingToggle { index } => {
            let item = shown
                .missing
                .get_mut(*index)
                .filter(|item| item.usable())
                .ok_or_else(|| tr("This link can't be used"))?;
            item.on = !item.on;
            app.modpack.revision += 1;
            item.name.clone()
        }
        Action::ModpackGetMissing => {
            if !shown.missing.iter().any(|m| m.on && m.usable()) {
                return Err(tr("Select mods to get first").into());
            }
            let n = app
                .downloads
                .queue_items(shown.missing.iter().filter_map(Missing::download));
            for item in &mut shown.missing {
                item.on = false;
            }
            shown.queued = Some(n);
            app.modpack.revision += 1;
            queued_message(n)
        }
        Action::ModpackCopyLinks => {
            let links: Vec<_> = shown.missing.iter().filter_map(Missing::link).collect();
            if links.is_empty() {
                return Err(tr("There are no links to copy").into());
            }
            app.clipboard = Some(links.join("\n"));
            tr("Copied mod links").into()
        }
        _ => unreachable!("only actions for missing mods come here"),
    })
}

pub fn queued_message(n: usize) -> String {
    tr_n!(
        n,
        "Queued {} mod in Downloads",
        "Queued {} mods in Downloads"
    )
}

/// A made-up pack for the `modpack-import` scene.
pub fn sample(app: &App) -> Preview {
    let mut ids = crate::lists::active_ids(app);
    ids.extend(
        [
            "madeup.longbows",
            "madeup.castles",
            "madeup.hand",
            "madeup.siege",
        ]
        .map(String::from),
    );
    let file = |name: &str, status, on| Incoming {
        file: name.into(),
        mod_name: name
            .trim_start_matches("Mod_")
            .split('_')
            .next()
            .unwrap_or_default()
            .into(),
        status,
        on,
        bytes: Vec::new(),
        expected: Before::Absent,
    };
    Preview {
        profile: None,
        name: "Medieval run".into(),
        made_with: "RimHub 0.1.1".into(),
        ids,
        missing: vec![
            Missing::new(
                "madeup.longbows".into(),
                "Longbows and Arrows".into(),
                Source::Workshop {
                    id: "2000000001".into(),
                },
            ),
            Missing::new(
                "madeup.castles".into(),
                "Castle Walls".into(),
                Source::Git {
                    url: "https://example.com/madeup/castles".into(),
                },
            ),
            Missing::new(
                "madeup.hand".into(),
                "Hand Made Extras".into(),
                Source::Local,
            ),
            Missing::new(
                "madeup.siege".into(),
                "Siege Equipment".into(),
                Source::Git {
                    url: "http://example.com/madeup/siege".into(),
                },
            ),
        ],
        queued: None,
        files: vec![
            file("Mod_SteelWorks_Settings.xml", Status::Changed, true),
            file("Mod_LongbowsAndArrows_Settings.xml", Status::New, true),
            file("Mod_TidyColony_Settings.xml", Status::Same, false),
        ],
        warning: Some(tr!("Made on RimWorld {}; you run {}", "1.5", "1.6")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mod_settings::{ModSettings, made_up_folder};
    use std::io::Cursor;

    /// Made-up mods with a temp `Config`, RimHub's folder, and a game that isn't running.
    struct World {
        app: App,
        config: tempfile::TempDir,
        own: tempfile::TempDir,
        /// Config files for the first three mods that are on, as (name, mod's name).
        files: Vec<(String, String)>,
    }

    fn xml(value: &str) -> String {
        format!("<SettingsBlock>\r\n\t<a>{value}</a>\r\n</SettingsBlock>")
    }

    fn world(value: &str, skip: usize) -> World {
        let mut app = App::demo();
        let config = tempfile::tempdir().unwrap();
        let own = tempfile::tempdir().unwrap();
        app.mod_settings = ModSettings::at(Where::Folder(config.path().to_path_buf()));
        app.mod_settings.own = Some(own.path().to_path_buf());
        app.options.running = |_, _| false;
        let mut files = Vec::new();
        for &uid in app.mods.list(Side::Active).iter().skip(skip).take(3) {
            let m = app.mods.get(uid).unwrap();
            let name = format!("Mod_{}_Settings.xml", made_up_folder(&m.name));
            files.push((name, m.name.clone()));
        }
        for (name, _) in &files {
            std::fs::write(config.path().join(name), xml(value)).unwrap();
        }
        // The game's own files, which a pack never holds.
        for name in ["Prefs.xml", "KeyPrefs.xml", "ModsConfig.xml"] {
            std::fs::write(config.path().join(name), "<x/>").unwrap();
        }
        app.apply(&Action::ModSettingsScan).unwrap();
        World {
            app,
            config,
            own,
            files,
        }
    }

    fn at(w: &World, name: &str) -> String {
        std::fs::read_to_string(w.config.path().join(name)).unwrap_or_else(|_| "absent".into())
    }

    fn export_all(w: &mut World, to: &Path) {
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        w.app
            .apply(&Action::ModpackExportTo {
                path: to.display().to_string(),
            })
            .unwrap();
    }

    fn capture_profile(w: &mut World, name: &str) -> String {
        let file = w.files[0].0.clone();
        w.app.lists.own = Some(w.own.path().join("lists"));
        w.app
            .apply(&Action::ListSave { name: name.into() })
            .unwrap();
        w.app
            .apply(&Action::ProfileCapture { name: name.into() })
            .unwrap();
        let draft = w.app.modpack.export.as_ref().unwrap();
        assert!(draft.files.iter().all(|f| !f.on));
        assert!(w.app.apply(&Action::ProfileStore).is_err());
        w.app
            .apply(&Action::ModpackExportToggle { file: file.clone() })
            .unwrap();
        w.app.apply(&Action::ProfileStore).unwrap();
        file
    }

    #[test]
    fn profile_settings_are_opt_in_reversible_and_never_add_another_list() {
        let mut w = world("original", 1);
        let name = "Medieval";
        let order = crate::lists::active_ids(&w.app);
        let file = capture_profile(&mut w, name);
        std::fs::write(w.config.path().join(&file), xml("later")).unwrap();
        w.app
            .apply(&Action::ListLoad { name: name.into() })
            .unwrap();
        assert_eq!(at(&w, &file), xml("later"));
        w.app
            .apply(&Action::ProfileReview { name: name.into() })
            .unwrap();
        let shown = w.app.modpack.import.as_ref().unwrap();
        assert!(shown.ids.is_empty());
        assert_eq!(shown.files.len(), 1);
        assert_eq!(shown.files[0].status, Status::Changed);
        assert!(!shown.files[0].on);
        assert!(w.app.apply(&Action::ModpackImportConfirm).is_err());
        w.app
            .apply(&Action::ModpackImportToggle { file: file.clone() })
            .unwrap();
        w.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert_eq!(w.app.lists.kept.len(), 1);
        assert_eq!(crate::lists::active_ids(&w.app), order);
        assert_eq!(at(&w, &file), xml("original"));
        let id = w.app.history.kept.journal.last().unwrap().id;
        w.app.apply(&Action::HistoryTakeBack { id }).unwrap();
        assert_eq!(at(&w, &file), xml("later"));
    }

    #[test]
    fn profile_refuses_changed_orders_and_external_edits() {
        let mut w = world("original", 1);
        let name = "Test";
        let file = capture_profile(&mut w, name);
        let review = Action::ProfileReview { name: name.into() };
        std::fs::write(w.config.path().join(&file), xml("later")).unwrap();
        w.app.apply(&review).unwrap();
        w.app
            .apply(&Action::ModpackImportToggle { file: file.clone() })
            .unwrap();
        std::fs::write(w.config.path().join(&file), xml("outside")).unwrap();
        assert!(w.app.apply(&Action::ModpackImportConfirm).is_err());
        assert_eq!(at(&w, &file), xml("outside"));
        w.app.apply(&Action::ModpackImportCancel).unwrap();
        w.app.lists.kept[0].ids.swap(0, 1);
        assert!(w.app.apply(&review).is_err());
        assert!(w.app.modpack.import.is_none());
        assert_eq!(at(&w, &file), xml("outside"));
    }

    #[test]
    fn an_export_holds_the_list_the_sources_and_only_mod_settings_files() {
        let mut w = world("1", 1);
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("pack");
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        // All the settings of mods that are on are ticked by default, and only those listed.
        let draft = w.app.modpack.export.as_ref().unwrap();
        assert_eq!(draft.files.len(), 3);
        assert!(draft.files.iter().all(|f| f.on && f.active));
        assert!(
            draft
                .files
                .iter()
                .all(|f| f.file.starts_with("Mod_") && !f.file.contains("Prefs"))
        );
        let (first, second) = (w.files[0].0.clone(), w.files[1].0.clone());
        w.app
            .apply(&Action::ModpackExportToggle {
                file: first.clone(),
            })
            .unwrap();
        w.app
            .apply(&Action::ModpackExportTo {
                path: path.display().to_string(),
            })
            .unwrap();
        assert!(w.app.modpack.export.is_none(), "closed when it's done");
        // The extension was added.
        let bytes = std::fs::read(out.path().join("pack.rhml")).unwrap();
        let pack = crate::modpack::read(&bytes).unwrap();
        assert_eq!(pack.ids.len(), w.app.mods.list(Side::Active).len());
        assert_eq!(pack.manifest.mods.len(), pack.ids.len());
        let names: Vec<&str> = pack
            .manifest
            .settings
            .iter()
            .map(|s| s.file.as_str())
            .collect();
        assert_eq!(names.len(), 2, "one was left out: {names:?}");
        assert!(!names.contains(&first.as_str()) && names.contains(&second.as_str()));
        // Every entry in the zip is one of the three allowed kinds.
        let zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        for name in zip.file_names().map(|n| n.unwrap().into_owned()) {
            assert!(
                name == "manifest.json" || name == "list.xml" || name.starts_with("settings/Mod_"),
                "{name}"
            );
        }
        // The mods the made-up game has aren't installed from anywhere: local, or Workshop by id.
        assert!(
            pack.manifest
                .mods
                .iter()
                .all(|m| !matches!(m.source, Source::Git { .. }))
        );
    }

    #[test]
    fn an_empty_load_order_is_not_exported() {
        let mut app = App::demo();
        let active: Vec<u32> = app.mods.list(Side::Active).to_vec();
        app.mods.replace_active(Vec::new());
        assert!(active.len() > 1);
        assert!(app.apply(&Action::ModpackExportAsk).is_err());
    }

    #[test]
    fn importing_shows_what_changes_and_one_entry_takes_all_the_files_back() {
        let mut maker = world("1", 1);
        let out = tempfile::tempdir().unwrap();
        let pack = out.path().join("pack.rhml");
        export_all(&mut maker, &pack);

        // The same game here, with one file different, one the same and one missing.
        let mut w = world("1", 1);
        let [a, b, c] = [
            w.files[0].0.clone(),
            w.files[1].0.clone(),
            w.files[2].0.clone(),
        ];
        std::fs::write(w.config.path().join(&a), xml("different")).unwrap();
        std::fs::remove_file(w.config.path().join(&c)).unwrap();
        w.app.apply(&Action::ModSettingsScan).unwrap();
        w.app
            .apply(&Action::ModpackImportFrom {
                path: pack.display().to_string(),
            })
            .unwrap();
        let shown = w.app.modpack.import.as_ref().unwrap();
        let status = |name: &str| shown.files.iter().find(|f| f.file == name).unwrap().status;
        assert_eq!(status(&a), Status::Changed);
        assert_eq!(status(&b), Status::Same);
        assert_eq!(status(&c), Status::New);
        assert!(shown.files.iter().find(|f| f.file == a).unwrap().on);
        assert!(
            !shown.files.iter().find(|f| f.file == b).unwrap().on,
            "same: unticked"
        );
        assert!(shown.missing.is_empty(), "everything is installed here");
        assert_eq!(shown.ids.len(), w.app.mods.list(Side::Active).len());
        assert!(
            w.app.lists.kept.is_empty(),
            "nothing is added before Import"
        );

        w.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert!(w.app.modpack.import.is_none());
        assert_eq!(at(&w, &a), xml("1"));
        assert_eq!(at(&w, &c), xml("1"));
        assert_eq!(at(&w, &b), xml("1"));
        // The list is in Lists, not in the load order.
        assert_eq!(w.app.lists.kept.len(), 1);
        assert_eq!(
            w.app.lists.kept[0].name,
            "Made-up pack".replace("Made-up pack", "My modpack")
        );
        // One journal entry; taking it back restores every file.
        let journal = &w.app.history.kept.journal;
        assert_eq!(journal.len(), 1, "one entry for two files");
        let id = journal[0].id;
        w.app.apply(&Action::HistoryTakeBack { id }).unwrap();
        assert_eq!(at(&w, &a), xml("different"));
        assert_eq!(at(&w, &c), "absent");
        assert_eq!(at(&w, &b), xml("1"));
        // Prefs.xml and its like were never touched.
        assert_eq!(at(&w, "Prefs.xml"), "<x/>");
        assert!(w.own.path().exists());
    }

    #[test]
    fn a_partial_selection_writes_only_what_is_ticked() {
        let mut maker = world("1", 1);
        let out = tempfile::tempdir().unwrap();
        let pack = out.path().join("pack.rhml");
        export_all(&mut maker, &pack);
        let mut w = world("0", 1);
        let [a, b, c] = [
            w.files[0].0.clone(),
            w.files[1].0.clone(),
            w.files[2].0.clone(),
        ];
        w.app
            .apply(&Action::ModpackImportFrom {
                path: pack.display().to_string(),
            })
            .unwrap();
        w.app
            .apply(&Action::ModpackImportToggle { file: b.clone() })
            .unwrap();
        w.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert_eq!(
            (at(&w, &a), at(&w, &b), at(&w, &c)),
            (xml("1"), xml("0"), xml("1"))
        );
        // Cancelling writes nothing and adds nothing.
        let mut w = world("0", 1);
        w.app
            .apply(&Action::ModpackImportFrom {
                path: pack.display().to_string(),
            })
            .unwrap();
        w.app.apply(&Action::ModpackImportCancel).unwrap();
        assert!(w.app.modpack.import.is_none() && w.app.lists.kept.is_empty());
        assert_eq!(at(&w, &a), xml("0"));
    }

    #[test]
    fn the_game_running_refuses_the_settings_and_leaves_the_dialog_open() {
        let mut maker = world("1", 1);
        let out = tempfile::tempdir().unwrap();
        let pack = out.path().join("pack.rhml");
        export_all(&mut maker, &pack);
        let mut w = world("0", 1);
        let a = w.files[0].0.clone();
        w.app
            .apply(&Action::ModpackImportFrom {
                path: pack.display().to_string(),
            })
            .unwrap();
        w.app.live.running = true;
        let why = w.app.apply(&Action::ModpackImportConfirm).unwrap_err();
        assert!(why.contains("Close RimWorld"), "{why}");
        assert!(w.app.modpack.import.is_some() && w.app.lists.kept.is_empty());
        assert_eq!(at(&w, &a), xml("0"));
        w.app.live.running = false;
        // A file changed since the preview refuses all of them, before the first is written.
        std::fs::write(w.config.path().join(&w.files[2].0), "changed under us").unwrap();
        let why = w.app.apply(&Action::ModpackImportConfirm).unwrap_err();
        assert!(why.contains("changed outside RimHub"), "{why}");
        assert_eq!(at(&w, &a), xml("0"), "nothing was written");
        assert!(w.app.history.kept.journal.is_empty());
    }

    /// A pack with this manifest, list and files, written to a temp file.
    fn pack_file(
        manifest: Manifest,
        ids: Vec<String>,
        files: Vec<Vec<u8>>,
    ) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("made.rhml");
        std::fs::write(
            &path,
            crate::modpack::write(&Pack::new(manifest, files, ids)).unwrap(),
        )
        .unwrap();
        let at = path.display().to_string();
        (dir, at)
    }

    fn manifest(mods: Vec<ModEntry>, settings: Vec<SettingEntry>) -> Manifest {
        Manifest {
            format: crate::modpack::FORMAT.into(),
            format_version: 1,
            name: "Pack".into(),
            made_with: "RimHub 0".into(),
            game_version: "1.5.4297".into(),
            mods,
            settings,
        }
    }

    #[test]
    fn a_settings_file_for_a_workshop_folder_goes_to_the_folder_the_mod_has_here() {
        let mut w = world("0", 1);
        let local = w.files[0].clone();
        let local_folder = made_up_folder(&local.1);
        let id = {
            let uid = w.app.mods.list(Side::Active)[1];
            crate::lists::id_of(w.app.mods.get(uid).unwrap())
        };
        let bytes = xml("remapped").into_bytes();
        let entry = SettingEntry {
            file: "Mod_2009463077_Settings.xml".into(),
            package_id: id.clone(),
            folder: Some("2009463077".into()),
            sha256: write::sha256(&bytes),
            bytes: bytes.len() as u64,
        };
        let mods = vec![ModEntry {
            package_id: id.clone(),
            name: local.1.clone(),
            source: Source::Workshop {
                id: "2009463077".into(),
            },
            version: None,
            active_index: 0,
        }];
        let (_dir, path) = pack_file(manifest(mods, vec![entry]), vec![id], vec![bytes]);
        w.app.apply(&Action::ModpackImportFrom { path }).unwrap();
        let shown = w.app.modpack.import.as_ref().unwrap();
        assert_eq!(
            shown.files[0].file,
            format!("Mod_{local_folder}_Settings.xml")
        );
        assert_eq!(shown.files[0].file, local.0);
        // The made-up game has no version, so there's nothing to warn about.
        assert!(shown.warning.is_none());
        w.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert_eq!(at(&w, &local.0), xml("remapped"));
        assert_eq!(at(&w, "Mod_2009463077_Settings.xml"), "absent");
    }

    #[test]
    fn a_pack_from_another_game_version_warns_with_the_short_forms() {
        assert_eq!(short_version("1.6.4871 rev598"), "1.6");
        assert_eq!(short_version("1.5"), "1.5");
        assert_eq!(short_version(""), "");
        let local = Local {
            installed: HashSet::new(),
            folders: HashMap::new(),
            config: None,
            made_up: HashMap::new(),
            game_version: "1.6.4871 rev598".into(),
        };
        let pack = Pack::new(manifest(Vec::new(), Vec::new()), Vec::new(), Vec::new());
        let shown = preview(pack, &local);
        assert!(
            shown
                .warning
                .is_some_and(|w| w.contains("1.5") && w.contains("1.6"))
        );
    }

    #[test]
    fn destinations_follow_the_installed_folder_and_leave_the_rest_alone() {
        let entry = |file: &str, folder: Option<&str>| SettingEntry {
            file: file.into(),
            package_id: "a.b".into(),
            folder: folder.map(String::from),
            sha256: String::new(),
            bytes: 0,
        };
        let workshop = Source::Workshop { id: "123".into() };
        let e = entry("Mod_123_456_Cls.xml", Some("123_456"));
        assert_eq!(
            destination(&e, None, Some("LocalName")),
            "Mod_LocalName_Cls.xml"
        );
        // Without the folder in the entry, the Workshop id is tried.
        let e = entry("Mod_123_Cls_Two.xml", None);
        assert_eq!(
            destination(&e, Some(&workshop), Some("Loc")),
            "Mod_Loc_Cls_Two.xml"
        );
        // Not installed, or no folder known: as it was.
        assert_eq!(
            destination(&e, Some(&workshop), None),
            "Mod_123_Cls_Two.xml"
        );
        assert_eq!(destination(&e, None, Some("Loc")), "Mod_123_Cls_Two.xml");
        // A local folder that would make a bad name leaves it as it was.
        assert_eq!(
            destination(&e, Some(&workshop), Some("a/b")),
            "Mod_123_Cls_Two.xml"
        );
    }

    #[test]
    fn mods_that_are_not_installed_are_listed_with_their_sources_and_their_settings_may_still_go_in()
     {
        let mut w = world("0", 1);
        let bytes = xml("kept for later").into_bytes();
        let entry = SettingEntry {
            file: "Mod_GoneForNow_Settings.xml".into(),
            package_id: "madeup.gone".into(),
            folder: Some("GoneForNow".into()),
            sha256: write::sha256(&bytes),
            bytes: bytes.len() as u64,
        };
        let mod_of = |id: &str, source| ModEntry {
            package_id: id.into(),
            name: id.into(),
            source,
            version: None,
            active_index: 0,
        };
        let mut mods = vec![
            mod_of("madeup.gone", Source::Workshop { id: "9".into() }),
            mod_of(
                "madeup.git",
                Source::Git {
                    url: "https://example.com/madeup/git".into(),
                },
            ),
            mod_of("madeup.local", Source::Local),
        ];
        for (at, m) in mods.iter_mut().enumerate() {
            m.active_index = at;
        }
        let ids = vec![
            "madeup.gone".into(),
            "madeup.git".into(),
            "madeup.local".into(),
        ];
        let (_dir, path) = pack_file(manifest(mods, vec![entry]), ids, vec![bytes]);
        w.app.apply(&Action::ModpackImportFrom { path }).unwrap();
        let shown = w.app.modpack.import.as_ref().unwrap();
        assert_eq!(shown.missing.len(), 3);
        assert_eq!(
            shown.missing[1].source,
            Source::Git {
                url: "https://example.com/madeup/git".into()
            }
        );
        assert_eq!(shown.files[0].status, Status::New);
        assert!(w.app.downloads.entries.is_empty());
        w.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert!(w.app.downloads.entries.is_empty());
        assert_eq!(at(&w, "Mod_GoneForNow_Settings.xml"), xml("kept for later"));
        assert_eq!(w.app.lists.kept[0].ids.len(), 3);
    }

    #[test]
    fn missing_mods_only_queue_after_consent_and_copy_links_independently() {
        use crate::downloads::{Kind, State};

        let mut app = App::demo();
        let mut shown = sample(&app);
        shown.missing.push(Missing::new(
            "madeup.towers".into(),
            "Watchtowers".into(),
            Source::Workshop {
                id: "2000000002".into(),
            },
        ));
        app.modpack.import = Some(shown);
        assert!(app.downloads.entries.is_empty());
        let checked = |app: &App| {
            app.modpack
                .import
                .as_ref()
                .unwrap()
                .missing
                .iter()
                .map(|m| m.on)
                .collect::<Vec<_>>()
        };
        assert_eq!(checked(&app), [true, true, false, false, true]);
        for index in [2, 3, 5] {
            assert!(app.apply(&Action::ModpackMissingToggle { index }).is_err());
        }
        app.apply(&Action::ModpackMissingToggle { index: 4 })
            .unwrap();
        app.apply(&Action::ModpackCopyLinks).unwrap();
        let expected_links = [
            workshop_page("2000000001"),
            "https://example.com/madeup/castles".into(),
            workshop_page("2000000002"),
        ]
        .join("\n");
        assert_eq!(app.clipboard.as_deref(), Some(expected_links.as_str()));
        assert!(app.downloads.entries.is_empty());
        app.apply(&Action::ModpackGetMissing).unwrap();
        let queued = app
            .downloads
            .entries
            .iter()
            .map(|e| {
                assert_eq!(e.state, State::Queued);
                assert!(!e.steam_subscription);
                (e.kind, e.source.as_str())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            queued,
            [
                (Kind::Item, "2000000001"),
                (Kind::Git, "https://example.com/madeup/castles"),
            ]
        );
        assert_eq!(app.modpack.import.as_ref().unwrap().queued, Some(2));
        assert!(app.apply(&Action::ModpackGetMissing).is_err());
        assert!(app.lists.kept.is_empty());
    }

    #[test]
    fn invalid_pack_sources_cannot_be_selected_copied_or_queued() {
        let mut app = App::demo();
        let git = [
            "http://example.com/repo".into(),
            "https:///example.com/repo".into(),
            "https://user:pass@example.com/repo".into(),
            "https://user@example.com/repo".into(),
            "https://@example.com/repo".into(),
            "https://example.com/space here".into(),
            "https://example.com/control\u{7f}".into(),
            "https://example.com/white\u{2003}space".into(),
            "https://example.com/".to_owned() + &"x".repeat(481),
            "https://example.com/repo\\extra".into(),
            "https://example.com/C:elsewhere".into(),
        ];
        let workshop = ["", "000000000000000000001", "20x1", "１２３"];
        let sources = git.into_iter().map(|url| Source::Git { url }).chain(
            workshop
                .into_iter()
                .map(|id| Source::Workshop { id: id.into() }),
        );
        let mut shown = sample(&app);
        shown.missing = sources
            .enumerate()
            .map(|(i, source)| Missing::new(format!("madeup.{i}"), format!("Made-up {i}"), source))
            .collect();
        let n = shown.missing.len();
        assert!(shown.missing.iter().all(|m| !m.on));
        app.modpack.import = Some(shown);
        for index in 0..n {
            assert!(app.apply(&Action::ModpackMissingToggle { index }).is_err());
        }
        assert!(app.apply(&Action::ModpackCopyLinks).is_err());
        assert!(app.apply(&Action::ModpackGetMissing).is_err());
        assert!(app.clipboard.is_none());
        assert!(app.downloads.entries.is_empty());
        assert!(usable_git_link(
            &("https://example.com/".to_owned() + &"x".repeat(480))
        ));
        // The last part becomes the clone's folder in Mods, so it must be a plain name.
        for bad in [
            "https://example.com/madeup/..",
            "https://example.com/madeup/.",
            "https://example.com/madeup/",
            "https://example.com/madeup/.hidden",
            "https://example.com/madeup/a%2F..",
            "https://example.com/madeup/c:x",
        ] {
            assert!(!usable_git_link(bad), "{bad}");
        }
        assert!(usable_git_link(
            "https://example.com/madeup/castle-walls_2.git"
        ));
    }

    #[test]
    fn a_list_only_pack_adds_a_list_and_a_settings_only_pack_adds_none() {
        let mut w = world("0", 1);
        let (_a, path) = pack_file(
            manifest(
                vec![ModEntry {
                    package_id: "madeup.x".into(),
                    name: "X".into(),
                    source: Source::Local,
                    version: None,
                    active_index: 0,
                }],
                Vec::new(),
            ),
            vec!["madeup.x".into()],
            Vec::new(),
        );
        w.app
            .apply(&Action::ModpackImportFrom { path: path.clone() })
            .unwrap();
        w.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert_eq!(w.app.lists.kept.len(), 1);
        assert!(w.app.history.kept.journal.is_empty());
        // Imported twice: the second keeps its own name.
        w.app.apply(&Action::ModpackImportFrom { path }).unwrap();
        w.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert_eq!(w.app.lists.kept.len(), 2);

        let bytes = xml("s").into_bytes();
        let entry = SettingEntry {
            file: "Mod_OnlyFiles_Settings.xml".into(),
            package_id: "madeup.x".into(),
            folder: None,
            sha256: write::sha256(&bytes),
            bytes: bytes.len() as u64,
        };
        let (_b, path) = pack_file(manifest(Vec::new(), vec![entry]), Vec::new(), vec![bytes]);
        w.app.apply(&Action::ModpackImportFrom { path }).unwrap();
        w.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert_eq!(w.app.lists.kept.len(), 2, "no list in it");
        assert_eq!(at(&w, "Mod_OnlyFiles_Settings.xml"), xml("s"));
    }

    #[test]
    fn a_pack_that_fails_its_checks_shows_nothing_and_writes_nothing() {
        let mut w = world("0", 1);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.rhml");
        std::fs::write(&path, b"PK not really").unwrap();
        let why = w
            .app
            .apply(&Action::ModpackImportFrom {
                path: path.display().to_string(),
            })
            .unwrap_err();
        assert!(why.contains("isn't a modpack"), "{why}");
        assert!(w.app.modpack.import.is_none());
        assert!(
            w.app
                .apply(&Action::ModpackImportFrom {
                    path: dir.path().join("none.rhml").display().to_string()
                })
                .is_err()
        );
        assert!(w.app.apply(&Action::ModpackImportConfirm).is_err());
        assert!(
            w.app
                .apply(&Action::ModpackImportToggle { file: "x".into() })
                .is_err()
        );
    }

    #[test]
    fn the_export_dialog_toggles_and_cancels() {
        let mut w = world("1", 1);
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        let first = w.files[0].0.clone();
        w.app
            .apply(&Action::ModpackExportToggle {
                file: first.clone(),
            })
            .unwrap();
        let on = |w: &World| {
            w.app
                .modpack
                .export
                .as_ref()
                .unwrap()
                .files
                .iter()
                .find(|f| f.file == first)
                .unwrap()
                .on
        };
        assert!(!on(&w));
        w.app
            .apply(&Action::ModpackExportToggle {
                file: first.clone(),
            })
            .unwrap();
        assert!(on(&w));
        assert!(
            w.app
                .apply(&Action::ModpackExportToggle {
                    file: "Mod_nope_X.xml".into()
                })
                .is_err()
        );
        w.app.apply(&Action::ModpackExportCancel).unwrap();
        assert!(w.app.modpack.export.is_none());
        assert!(w.app.apply(&Action::ModpackExportCancel).is_err());
        assert!(
            w.app
                .apply(&Action::ModpackExportTo {
                    path: "x.rhml".into()
                })
                .is_err()
        );
    }

    /// The load order's package ids, in order.
    fn order(w: &World) -> Vec<String> {
        crate::lists::active_ids(&w.app)
    }

    fn untick_mod(w: &mut World, package_id: &str) {
        let uid = w
            .app
            .modpack
            .export
            .as_ref()
            .unwrap()
            .picks
            .iter()
            .find(|p| p.package_id == package_id)
            .unwrap()
            .uid;
        w.app
            .apply(&Action::ModpackExportMod {
                name: format!("#{uid}"),
            })
            .unwrap();
    }

    fn read_pack(path: &Path) -> Pack {
        crate::modpack::read(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn unticked_mods_leave_the_pack_and_take_their_settings_files_along() {
        let mut w = world("1", 1);
        let all = order(&w);
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        let draft = w.app.modpack.export.as_ref().unwrap();
        assert_eq!(draft.mods_on(), all.len());
        assert_eq!(
            draft
                .picks
                .iter()
                .filter(|p| p.on)
                .map(|p| &p.package_id)
                .collect::<Vec<_>>(),
            all.iter().collect::<Vec<_>>(),
            "in load order"
        );
        // Leave out the mod of the first settings file, and another with none.
        let file = draft.files[0].file.clone();
        let owner = draft.files[0].package_id.clone();
        let other = all.iter().find(|id| **id != owner).unwrap().clone();
        untick_mod(&mut w, &owner);
        untick_mod(&mut w, &other);
        let draft = w.app.modpack.export.as_ref().unwrap();
        assert_eq!(draft.mods_on(), all.len() - 2);
        let f = draft.files.iter().find(|f| f.file == file).unwrap();
        assert!(!f.on && draft.file_locked(f));
        let why = w
            .app
            .apply(&Action::ModpackExportToggle { file: file.clone() })
            .unwrap_err();
        assert!(why.contains("left out"), "{why}");
        // Back on and off again: the file follows.
        untick_mod(&mut w, &owner);
        assert!(w.app.modpack.export.as_ref().unwrap().files[0].on);
        untick_mod(&mut w, &owner);

        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("pack.rhml");
        w.app
            .apply(&Action::ModpackExportTo {
                path: path.display().to_string(),
            })
            .unwrap();
        let pack = read_pack(&path);
        let expected: Vec<String> = all
            .iter()
            .filter(|id| **id != owner && **id != other)
            .cloned()
            .collect();
        assert_eq!(pack.ids, expected, "the rest keep their order");
        let listed: Vec<&str> = pack
            .manifest
            .mods
            .iter()
            .map(|m| m.package_id.as_str())
            .collect();
        assert_eq!(
            listed,
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
        let places: Vec<usize> = pack.manifest.mods.iter().map(|m| m.active_index).collect();
        assert_eq!(places, (0..expected.len()).collect::<Vec<_>>());
        assert!(pack.manifest.settings.iter().all(|s| s.file != file));
        assert_eq!(pack.manifest.settings.len(), 2);
    }

    #[test]
    fn all_and_none_tick_every_mod_and_follow_with_the_files() {
        let mut w = world("1", 1);
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        let total = order(&w).len();
        w.app
            .apply(&Action::ModpackExportMods { all: false })
            .unwrap();
        let draft = w.app.modpack.export.as_ref().unwrap();
        assert_eq!(draft.mods_on(), 0);
        assert!(draft.files.iter().filter(|f| f.active).all(|f| !f.on));
        w.app
            .apply(&Action::ModpackExportMods { all: true })
            .unwrap();
        let draft = w.app.modpack.export.as_ref().unwrap();
        assert_eq!(draft.mods_on(), total);
        assert!(draft.files.iter().filter(|f| f.active).all(|f| f.on));
        assert!(
            w.app
                .apply(&Action::ModpackExportMod {
                    name: "No Such Mod".into()
                })
                .is_err()
        );
    }

    #[test]
    fn excluded_inactive_mod_cannot_export_its_settings_alone() {
        let mut w = world("1", 1);
        // A settings file of a mod that isn't in the load order.
        let spare = {
            let uid = w.app.mods.list(Side::Inactive)[0];
            let name = w.app.mods.get(uid).unwrap().name.clone();
            format!("Mod_{}_Settings.xml", made_up_folder(&name))
        };
        std::fs::write(w.config.path().join(&spare), xml("5")).unwrap();
        w.app.apply(&Action::ModSettingsScan).unwrap();
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        w.app
            .apply(&Action::ModpackExportMods { all: false })
            .unwrap();
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("none.rhml");
        let to = Action::ModpackExportTo {
            path: path.display().to_string(),
        };
        let why = w.app.apply(&to).unwrap_err();
        assert!(why.contains("Nothing is ticked"), "{why}");
        assert!(!path.exists());
        assert!(w.app.modpack.export.is_some(), "the dialog stays open");
        assert!(
            w.app
                .apply(&Action::ModpackExportToggle { file: spare })
                .is_err()
        );
    }

    #[test]
    fn reopen_pack_without_mutating_active_order_or_losing_metadata() {
        let mut w = world("1", 0);
        w.app.lists.own = Some(w.own.path().to_owned());
        let original = order(&w);
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        let first = w.app.modpack.export.as_ref().unwrap().files[0]
            .package_id
            .clone();
        untick_mod(&mut w, &first);
        let extra = w
            .app
            .modpack
            .export
            .as_ref()
            .unwrap()
            .picks
            .iter()
            .find(|p| !p.active)
            .unwrap()
            .uid;
        w.app
            .apply(&Action::ModpackExportMod {
                name: format!("#{extra}"),
            })
            .unwrap();
        for (field, value) in [
            ("name", "Arid"),
            ("description", "A desert"),
            ("tags", "dry, hot"),
            ("image", "cover.png"),
            ("search", "local"),
        ] {
            w.app
                .apply(&Action::ModpackDraftEdit {
                    field: field.into(),
                    value: value.into(),
                })
                .unwrap();
        }
        w.app.apply(&Action::ModpackDraftSave).unwrap();
        w.app.apply(&Action::ModpackExportCancel).unwrap();
        w.app.modpack = Modpack::default();
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        w.app
            .apply(&Action::ModpackDraftOpen {
                name: "Arid".into(),
            })
            .unwrap();
        let e = &w.app.modpack.editor;
        assert_eq!(e.images, ["cover.png"]);
        assert_eq!(e.tags.text, "dry, hot");
        assert_eq!(e.description.text, "A desert");
        let d = w.app.modpack.export.as_ref().unwrap();
        assert!(d.picks.iter().any(|p| p.on && p.uid == extra));
        assert!(
            d.files
                .iter()
                .any(|f| f.package_id == first && !f.on && d.file_locked(f))
        );
        assert_eq!(order(&w), original);
        let path = w.own.path().join("modpack-drafts.json");
        std::fs::write(&path, "external").unwrap();
        assert!(w.app.apply(&Action::ModpackDraftSave).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "external");
    }

    #[test]
    fn draft_metadata_stays_private_and_inactive_mod_settings_require_selection() {
        let mut w = world("1", 0);
        w.app.lists.own = Some(w.own.path().to_owned());
        let uid = w.app.mods.list(Side::Inactive)[0];
        let name = w.app.mods.get(uid).unwrap().name.clone();
        let file = format!("Mod_{}_Settings.xml", made_up_folder(&name));
        std::fs::write(w.config.path().join(&file), xml("7")).unwrap();
        w.app.apply(&Action::ModSettingsScan).unwrap();
        w.app.apply(&Action::ModpackExportAsk).unwrap();
        let toggle = Action::ModpackExportToggle { file: file.clone() };
        assert!(w.app.apply(&toggle).is_err());
        let pick = Action::ModpackExportMod {
            name: format!("#{uid}"),
        };
        w.app.apply(&pick).unwrap();
        w.app.apply(&toggle).unwrap();
        w.app.apply(&pick).unwrap();
        assert!(w.app.apply(&toggle).is_err());
        for (field, value) in [
            ("name", "Arid"),
            ("image", "private/cover.png"),
            ("tags", "draft only"),
        ] {
            w.app
                .apply(&Action::ModpackDraftEdit {
                    field: field.into(),
                    value: value.into(),
                })
                .unwrap();
        }
        w.app.apply(&Action::ModpackDraftSave).unwrap();
        let path = w.own.path().join("public.rhml");
        w.app
            .apply(&Action::ModpackExportTo {
                path: path.display().to_string(),
            })
            .unwrap();
        let pack = read_pack(&path);
        assert_eq!(pack.manifest.name, "Arid");
        assert!(pack.manifest.settings.iter().all(|s| s.file != file));
        let manifest = serde_json::to_string(&pack.manifest).unwrap();
        assert!(!manifest.contains("cover.png") && !manifest.contains("draft only"));
    }

    #[test]
    fn a_chosen_selection_survives_the_trip_to_another_install() {
        // Install one: untick two mods and one settings file.
        let mut maker = world("1", 1);
        let all = order(&maker);
        maker.app.apply(&Action::ModpackExportAsk).unwrap();
        let ids_of_files: Vec<String> = maker
            .app
            .modpack
            .export
            .as_ref()
            .unwrap()
            .files
            .iter()
            .filter(|f| f.active)
            .map(|f| f.package_id.clone())
            .collect();
        let (left_out_mod, left_out_file_mod) = (ids_of_files[0].clone(), ids_of_files[1].clone());
        let no_file = all
            .iter()
            .find(|id| !ids_of_files.contains(id))
            .unwrap()
            .clone();
        let also_out = all
            .iter()
            .rev()
            .find(|id| !ids_of_files.contains(id) && **id != no_file)
            .unwrap()
            .clone();
        untick_mod(&mut maker, &left_out_mod);
        untick_mod(&mut maker, &also_out);
        let kept_off = maker
            .app
            .modpack
            .export
            .as_ref()
            .unwrap()
            .files
            .iter()
            .find(|f| f.package_id == left_out_file_mod)
            .unwrap()
            .file
            .clone();
        maker
            .app
            .apply(&Action::ModpackExportToggle {
                file: kept_off.clone(),
            })
            .unwrap();
        let sent: Vec<&(String, String)> = maker.files.iter().collect();
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("trip.rhml");
        maker
            .app
            .apply(&Action::ModpackExportTo {
                path: path.display().to_string(),
            })
            .unwrap();
        let expected: Vec<String> = all
            .iter()
            .filter(|id| **id != left_out_mod && **id != also_out)
            .cloned()
            .collect();

        // Install two: its own game folder and settings, one of the mods not installed.
        let mut other = world("0", 1);
        let gone = crate::lists::by_id(&other.app)[&no_file];
        other.app.mods.forget(&[gone]);
        assert_ne!(other.config.path(), maker.config.path());
        other
            .app
            .apply(&Action::ModpackImportFrom {
                path: path.display().to_string(),
            })
            .unwrap();
        let shown = other.app.modpack.import.as_ref().unwrap();
        assert_eq!(shown.ids, expected, "the chosen list, in order");
        assert_eq!(shown.missing.len(), 1);
        assert_eq!(shown.missing[0].package_id, no_file);
        other.app.apply(&Action::ModpackImportConfirm).unwrap();
        assert_eq!(other.app.lists.kept.last().unwrap().ids, expected);
        // The settings that went land byte for byte; the ones left out stay as they were.
        let mut landed = 0;
        for (name, _) in sent {
            let want = if *name == kept_off || !landed_for(&maker, name, &expected) {
                xml("0")
            } else {
                landed += 1;
                xml("1")
            };
            assert_eq!(at(&other, name), want, "{name}");
        }
        assert_eq!(landed, 1, "one file was chosen");
        assert_eq!(
            at(&other, "ModsConfig.xml"),
            "<x/>",
            "never the game's list"
        );
    }

    /// Whether the file belongs to a mod that was ticked in the trip's selection.
    fn landed_for(w: &World, file: &str, expected: &[String]) -> bool {
        let (_, mod_name) = w.files.iter().find(|(f, _)| f == file).unwrap();
        w.app
            .mods
            .list(Side::Active)
            .iter()
            .filter_map(|&u| w.app.mods.get(u))
            .filter(|m| &m.name == mod_name)
            .any(|m| expected.contains(&crate::lists::id_of(m)))
    }
}
