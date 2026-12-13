//! The Settings screen's own state: which section shows, the search, "Reset this page", the font
//! picker, and the fixes for when the game misbehaves.
//!
//! **Set aside mod settings** is the one thing here that writes into the game's folders. The move
//! is core's `maintenance::set_mod_settings_aside`, the one RimStack uses (every `Mod_*.xml`
//! copied into a new folder, then removed from `Config`). RimHub adds the journal entry and its
//! take-back, which moves the files home only while every one of them is as it was set aside and
//! nothing has taken its place. Both refuse while the game runs.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use rimstack_core::base::translate::named;
use rimstack_core::sources::maintenance;
use rune::TextEdit;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::{Action, App};
use crate::confirm::Ask;
use crate::language::tr;
use crate::prefs::{Asked, ModColumn, ModRows, Nav, Prefs, VersionMode};
use crate::theme::ThemeName;
use crate::tr;

/// The journal's name for settings set aside.
pub const JOURNAL: &str = "mod_settings";
/// Steam's own check of RimWorld's files.
pub const VERIFY: &str = "steam://validate/294100";
/// How many copies of the game's logs can be kept (RimStack's choices).
pub const LOGS_KEPT: [usize; 5] = [0, 5, 10, 25, 50];
const ORIGINAL: &str = "ModsConfig.xml.rimstack-original";

/// A section of Settings, as the sidebar lists them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    #[default]
    General,
    Appearance,
    LoadOrder,
    Workshop,
    Assistant,
    Troubleshooting,
    About,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::General,
        Page::Appearance,
        Page::LoadOrder,
        Page::Workshop,
        Page::Assistant,
        Page::Troubleshooting,
        Page::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::General => named("General"),
            Page::Appearance => named("Appearance"),
            Page::LoadOrder => named("Load order"),
            Page::Workshop => named("Workshop"),
            Page::Assistant => named("Assistant"),
            Page::Troubleshooting => named("Troubleshooting"),
            Page::About => named("About"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Appearance => "appearance",
            Page::LoadOrder => "load-order",
            Page::Workshop => "workshop",
            Page::Assistant => "assistant",
            Page::Troubleshooting => "troubleshooting",
            Page::About => "about",
        }
    }
}

/// A folder (or file) of RimHub's that Settings opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// Lists, history, kept logs and set-aside mod settings.
    Data,
    /// `settings.json`, `layout.json` and `theme.json`.
    Settings,
    /// `theme.json` itself, or its folder until there is one.
    Theme,
}

pub struct State {
    pub page: Page,
    pub find: TextEdit,
    /// The installed font families, once the picker has asked for them.
    pub fonts: Option<Vec<String>>,
    pub fonts_open: bool,
    pub font_find: TextEdit,
    /// The font the window was last told to use.
    font_applied: Option<String>,
    fonts_job: Option<Receiver<Vec<String>>>,
    /// The game has a list from before RimStack or RimHub; `None` until looked.
    pub original: Option<bool>,
    /// Copies of the game's logs kept now.
    pub logs_now: Option<usize>,
    probe: Option<Receiver<(bool, usize)>>,
    job: Option<Receiver<Done>>,
    /// What setting the mods' settings aside (or taking it back) last said.
    pub said: String,
    /// Whether the game runs, asked on the job's thread. Tests stand in their own.
    pub running: fn(&Path, &Path) -> bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            page: Page::default(),
            find: TextEdit::new(""),
            fonts: None,
            fonts_open: false,
            font_find: TextEdit::new(""),
            font_applied: None,
            fonts_job: None,
            original: None,
            logs_now: None,
            probe: None,
            job: None,
            said: String::new(),
            running: maintenance::game_running,
        }
    }
}

impl State {
    /// A move, a take-back or a read is under way.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// What a set-aside's take-back needs.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Undo {
    /// The game's settings folder, whose `Config` the files left.
    settings: PathBuf,
    /// The folder they went to.
    aside: PathBuf,
    /// Each file's name and a hash of what was in it.
    files: Vec<(String, u64)>,
}

struct Moved {
    undo: Option<Undo>,
    /// Core could not remove every file: what it said.
    problem: Option<String>,
}

enum Done {
    Aside(Result<Moved, String>),
    Back(u64, Result<usize, String>),
    Original(Result<Vec<String>, String>),
}

/// FNV-1a: enough to tell a changed file, and the same from one build to the next.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn mod_settings_name(name: &str) -> bool {
    name.starts_with("Mod_") && name.ends_with(".xml") && !name.contains(['/', '\\'])
}

/// Core's move, then a note of what left `Config`.
fn set_aside(settings: PathBuf, aside: PathBuf) -> Result<Moved, String> {
    let problem = match maintenance::set_mod_settings_aside(&settings, &aside) {
        Ok(0) => {
            return Ok(Moved {
                undo: None,
                problem: None,
            });
        }
        Ok(_) => None,
        // Nothing was copied: nothing moved.
        Err(why) if !aside.is_dir() => return Err(why.to_string()),
        Err(why) => Some(why.to_string()),
    };
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&aside)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        // One still in `Config` didn't move, so there's nothing to take back for it.
        if !mod_settings_name(&name) || settings.join("Config").join(&name).exists() {
            continue;
        }
        let bytes = std::fs::read(entry.path()).map_err(|e| e.to_string())?;
        files.push((name, hash(&bytes)));
    }
    files.sort();
    Ok(Moved {
        undo: (!files.is_empty()).then_some(Undo {
            settings,
            aside,
            files,
        }),
        problem,
    })
}

/// Moves set-aside files home: every one checked before any is written, and none over a file
/// that's there now.
fn bring_back(undo: &Undo) -> Result<usize, String> {
    let config = undo.settings.join("Config");
    let mut held = Vec::new();
    for (name, was) in &undo.files {
        if !mod_settings_name(name) {
            return Err(tr!("{} is not a mod settings file", name));
        }
        let bytes = std::fs::read(undo.aside.join(name))
            .ok()
            .filter(|bytes| hash(bytes) == *was)
            .ok_or_else(|| tr!("{} changed since it was set aside: nothing moved", name))?;
        if config.join(name).exists() {
            return Err(tr!(
                "{} has settings again since they were set aside: nothing moved",
                name
            ));
        }
        held.push((name, bytes));
    }
    let mut written = Vec::new();
    for (name, bytes) in &held {
        let to = config.join(name);
        let wrote = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&to)
            .and_then(|mut file| {
                written.push(to.clone());
                std::io::Write::write_all(&mut file, bytes)
            });
        if let Err(why) = wrote {
            for file in &written {
                let _ = std::fs::remove_file(file);
            }
            return Err(why.to_string());
        }
    }
    for (name, _) in &held {
        let _ = std::fs::remove_file(undo.aside.join(name));
    }
    // Only when nothing else was put in it.
    let _ = std::fs::remove_dir(&undo.aside);
    Ok(held.len())
}

fn game_closed(running: fn(&Path, &Path) -> bool, game: Option<&Path>, home: &Path) -> bool {
    !game.is_some_and(|dir| running(dir, home))
}

fn running_says() -> String {
    tr("RimWorld is running. Close the game first.").into()
}

/// Runs `job` on a thread in a window, in place without one; the sentence for the status bar.
fn start(app: &mut App, job: impl FnOnce() -> Done + Send + 'static) -> Result<String, String> {
    if app.options.busy() {
        return Err(tr("Still working on the last one").into());
    }
    let Some(waker) = app.waker.clone() else {
        let done = job();
        return land(app, done);
    };
    let (send, receive) = channel();
    let locale = crate::language::current_locale();
    std::thread::spawn(move || {
        crate::language::install(Some(locale));
        let _ = send.send(job());
        waker();
    });
    app.options.job = Some(receive);
    Ok(tr("Working…").into())
}

fn land(app: &mut App, done: Done) -> Result<String, String> {
    match done {
        Done::Aside(result) => {
            let said = result.and_then(|moved| {
                let Some(undo) = moved.undo else {
                    return moved
                        .problem
                        .map_or_else(|| Ok(tr("No mod has settings").to_owned()), Err);
                };
                let count = undo.files.len();
                let what = crate::tr_n!(
                    count,
                    "Set aside {} mod settings file",
                    "Set aside {} mod settings files"
                );
                let aside = undo.aside.display().to_string();
                let undo = serde_json::to_value(undo).map_err(|e| e.to_string())?;
                app.history.note(JOURNAL, "folder", what.clone(), undo);
                match moved.problem {
                    Some(problem) => Err(problem),
                    None => Ok(tr!("{}, now in {}", what, aside)),
                }
            });
            app.options.said = said.clone().unwrap_or_else(|why| why);
            said
        }
        Done::Back(id, result) => {
            let said = result.map(|count| {
                app.history.took_back(id);
                crate::tr_n!(
                    count,
                    "Put {} mod settings file back",
                    "Put {} mod settings files back"
                )
            });
            app.options.said = said.clone().unwrap_or_else(|why| why);
            said
        }
        Done::Original(result) => {
            let ids = result?;
            let before = crate::history::order_ids(app);
            if !crate::lists::use_ids(app, &ids) {
                return Ok(tr("That is the load order already").into());
            }
            app.history.remember(crate::history::Why::List, before);
            Ok(tr("Using the list from before RimHub (undo takes it back; Save writes it)").into())
        }
    }
}

/// The journal's take-back: moves set-aside mod settings home.
pub fn take_back(app: &mut App, entry: &crate::history::Entry) -> Result<String, String> {
    let undo: Undo = serde_json::from_value(entry.undo.clone())
        .map_err(|_| tr("That change can't be read any more").to_owned())?;
    let game = app
        .game
        .as_ref()
        .ok_or(tr("These are made-up mods: there are no files to move"))?;
    let ours = app
        .logs
        .store
        .as_ref()
        .is_some_and(|store| undo.aside.parent() == Some(store.dir.as_path()));
    if !ours || game.settings_dir() != undo.settings {
        return Err(tr("Those settings were set aside from another game folder").into());
    }
    if app.live.running {
        return Err(running_says());
    }
    let (dir, home, running) = (
        game.game_dir.clone(),
        game.home.clone(),
        app.options.running,
    );
    let id = entry.id;
    start(app, move || {
        let result = match game_closed(running, dir.as_deref(), &home) {
            true => bring_back(&undo),
            false => Err(running_says()),
        };
        Done::Back(id, result)
    })
}

/// Where set-aside settings would go: core's name for the folder, in RimHub's data folder.
fn aside_folder(data: &Path) -> PathBuf {
    maintenance::free_folder(&data.join(format!("mod-settings-{}", crate::launches::now())))
}

/// The game's settings folder and RimHub's data folder, or why settings can't be moved here.
fn folders(app: &App) -> Result<(PathBuf, PathBuf), String> {
    let game = app
        .game
        .as_ref()
        .ok_or(tr("These are made-up mods: there are no files to move"))?;
    let store = app
        .logs
        .store
        .as_ref()
        .ok_or(tr("Mod settings can be set aside only in the window"))?;
    Ok((game.settings_dir(), store.dir.clone()))
}

/// What differs from the default on `page`, as the actions that put it back.
pub fn changed(app: &App, page: Page) -> Vec<Action> {
    let p = &app.settings.prefs;
    let d = Prefs::default();
    let mut out = Vec::new();
    let mut when = |differs: bool, action: Action| {
        if differs {
            out.push(action);
        }
    };
    match page {
        Page::General => {
            when(
                p.workshop_in_steam,
                Action::WorkshopDestination { steam: false },
            );
            when(p.launch_directly.is_some(), Action::LaunchWayReset);
            when(
                !p.launch_arguments.is_empty(),
                Action::LaunchArguments {
                    text: String::new(),
                },
            );
            when(
                !p.asks(Asked::Recycle),
                Action::AskFirst {
                    what: Asked::Recycle,
                    on: true,
                },
            );
            for &(key, _) in crate::confirm::SETTINGS {
                when(
                    p.dont_ask.contains(key),
                    Action::AskBefore {
                        what: key.into(),
                        on: true,
                    },
                );
            }
        }
        Page::Appearance => {
            when(p.simple_workspace, Action::WorkspaceMode { simple: false });
            when(
                p.theme != d.theme,
                Action::ThemeSet {
                    theme: ThemeName::default(),
                },
            );
            when(p.font.is_some(), Action::FontSet { family: None });
            when(p.text_scale != 1.0, Action::TextSize { scale: 1.0 });
            when(p.ui_scale != 1.0, Action::UiScale { scale: 1.0 });
            when(
                p.nav != d.nav,
                Action::Navigation {
                    nav: Nav::default(),
                },
            );
            when(
                p.mod_rows != d.mod_rows,
                Action::ModRows {
                    density: ModRows::default(),
                },
            );
            for column in ModColumn::ALL {
                let usual = !column.starts_hidden();
                when(
                    p.simple_workspace || p.shows_column(column) != usual,
                    Action::ModColumn { column, on: usual },
                );
            }
            when(p.hide_filtered, Action::FilteredOut { dimmed: true });
            when(p.reduce_motion, Action::ReduceMotion { on: false });
        }
        Page::LoadOrder => {
            when(
                p.hides_advisories(&app.mods.current_game()),
                Action::VersionWarnings {
                    mode: VersionMode::Warn,
                },
            );
            when(!p.patch_hints, Action::PatchHints { on: true });
            when(p.ask_after_games, Action::ReportsAsk { on: false });
            for database in crate::community::Database::ALL {
                let usually_off = d.databases_off.contains(&database);
                when(
                    p.databases_off.contains(&database) != usually_off,
                    Action::DatabaseToggle {
                        database,
                        on: usually_off,
                    },
                );
            }
        }
        Page::Workshop => {
            when(p.mod_checks, Action::ModUpdatesAuto { on: false });
            when(
                p.mod_check_minutes != d.mod_check_minutes,
                Action::ModUpdatesEvery {
                    minutes: d.mod_check_minutes,
                },
            );
        }
        Page::Assistant => {
            let (a, usual) = (&p.assistant, &d.assistant);
            when(
                a.review != usual.review,
                Action::AssistantReviewMode { mode: usual.review },
            );
            when(
                a.reviews_per_day != usual.reviews_per_day,
                Action::AssistantReviewsPerDay {
                    count: usual.reviews_per_day,
                },
            );
            when(
                a.bubble != usual.bubble,
                Action::AssistantBubble { show: usual.bubble },
            );
        }
        Page::Troubleshooting => when(
            p.logs_kept != d.logs_kept,
            Action::LogsKept { count: d.logs_kept },
        ),
        Page::About => {
            when(p.check_updates, Action::UpdateAuto { on: false });
            when(p.update_beta, Action::UpdateChannel { beta: false });
            when(
                p.update_hours != d.update_hours,
                Action::UpdateEvery {
                    hours: d.update_hours,
                },
            );
        }
    }
    out
}

/// Looks for what the troubleshooting rows say: on a thread in a window.
pub fn probe(app: &mut App) {
    let original = app
        .game
        .as_ref()
        .map(|game| game.config.with_file_name(ORIGINAL));
    let logs = app.logs.store.as_ref().map(|store| store.logs());
    let look = move || {
        (
            original.is_some_and(|file| file.is_file()),
            logs.map_or(0, |dir| rimstack_core::rimworld::logs::kept(&dir).len()),
        )
    };
    match app.waker.clone() {
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(look());
                waker();
            });
            app.options.probe = Some(receive);
        }
        None => {
            let (original, logs) = look();
            app.options.original = Some(original);
            app.options.logs_now = Some(logs);
        }
    }
}

/// The installed families: on a thread in a window, and made-up ones without, so tests and
/// pictures never depend on this computer's fonts.
fn list_fonts(app: &mut App) {
    if app.options.fonts.is_some() || app.options.fonts_job.is_some() {
        return;
    }
    let Some(waker) = app.waker.clone() else {
        app.options.fonts = Some(
            ["Arial", "Georgia", "Segoe UI", "Verdana"]
                .map(String::from)
                .to_vec(),
        );
        return;
    };
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let names = rune::text::installed_families()
            .iter()
            .map(|family| family.name().to_owned())
            .collect();
        let _ = send.send(names);
        waker();
    });
    app.options.fonts_job = Some(receive);
}

/// Tells the window the chosen font, once per change.
pub fn window_effects(app: &mut App, tx: &mut rune::Tx) -> bool {
    let wanted = app.settings.prefs.font.clone();
    if app.options.font_applied == wanted {
        return false;
    }
    // Rune's own families, which RimHub starts in.
    tx.set_font_families(wanted.as_deref().unwrap_or("Inter"), "ui-monospace");
    app.options.font_applied = wanted;
    true
}

pub fn poll(app: &mut App) -> bool {
    app.mods.set_hide_left_out(app.settings.prefs.hide_filtered);
    let mut changed = false;
    if let Some((original, logs)) = app.options.probe.as_ref().and_then(|r| r.try_recv().ok()) {
        app.options.probe = None;
        app.options.original = Some(original);
        app.options.logs_now = Some(logs);
        changed = true;
    }
    if let Some(names) = app
        .options
        .fonts_job
        .as_ref()
        .and_then(|r| r.try_recv().ok())
    {
        app.options.fonts_job = None;
        app.options.fonts = Some(names);
        changed = true;
    }
    if let Some(job) = &app.options.job {
        match job.try_recv() {
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                app.options.job = None;
                changed = true;
            }
            Ok(done) => {
                app.options.job = None;
                app.notice = land(app, done).unwrap_or_else(|why| why);
                changed = true;
            }
        }
    }
    changed
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::SettingsPage { page } => {
            app.options.page = *page;
            app.options.find.replace_text(String::new());
            app.options.fonts_open = false;
            Ok(tr!("Settings: {}", tr(page.label())))
        }
        Action::SettingsFind { text } => {
            app.options.find.replace_text(text.clone());
            Ok(match text.trim() {
                "" => tr("Showing the whole section").into(),
                text => tr!("Settings matching “{}”", text),
            })
        }
        Action::SettingsReset { page } => {
            let back = changed(app, *page);
            if back.is_empty() {
                return Err(tr("Everything on this page is at its default").into());
            }
            for action in &back {
                app.run(action)?;
            }
            Ok(crate::tr_n!(
                back.len(),
                "{} setting back to its default",
                "{} settings back to their defaults"
            ))
        }
        Action::LaunchWayReset => {
            app.settings.prefs.launch_directly = None;
            app.settings.changed();
            Ok(tr("Play picks how to start the game again").into())
        }
        Action::VersionWarnings { mode } => {
            let game = app.mods.current_game();
            app.settings.prefs.version_warnings_off = *mode == VersionMode::Never;
            app.settings
                .set_ignored_version((*mode == VersionMode::ThisVersion).then(|| game.clone()));
            Ok(match mode {
                VersionMode::Warn => tr!(
                    "Mods that don't list RimWorld {} show as advisories again",
                    game
                ),
                VersionMode::ThisVersion => tr!(
                    "Mods that don't list RimWorld {} no longer show as advisories",
                    game
                ),
                VersionMode::Never => tr("Game version mismatches are ignored").into(),
            })
        }
        Action::HighContrast { on } => {
            let now = app.settings.prefs.theme;
            let theme = match *on {
                true if now == ThemeName::Contrast => now,
                true => {
                    app.settings.prefs.before_contrast = Some(now);
                    ThemeName::Contrast
                }
                false if now != ThemeName::Contrast => now,
                false => app
                    .settings
                    .prefs
                    .before_contrast
                    .take()
                    .filter(|&t| t != ThemeName::Own || app.settings.own.is_some())
                    .unwrap_or_default(),
            };
            app.settings.set_theme(theme)
        }
        Action::FontPicker { open } => {
            app.options.fonts_open = *open;
            app.options.font_find.replace_text(String::new());
            if *open {
                list_fonts(app);
            }
            Ok(match open {
                true => tr("Pick a font").into(),
                false => tr("Closed the font list").into(),
            })
        }
        Action::FontSet { family } => {
            let family = family
                .as_deref()
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .map(String::from);
            if let (Some(family), Some(fonts)) = (&family, &app.options.fonts)
                && !fonts.contains(family)
            {
                return Err(tr!("There's no font called {} here", family));
            }
            app.settings.prefs.font = family.clone();
            app.settings.changed();
            app.options.fonts_open = false;
            Ok(tr!(
                "Font: {}",
                family.as_deref().unwrap_or(tr("RimHub's own"))
            ))
        }
        Action::FilteredOut { dimmed } => {
            app.settings.prefs.hide_filtered = !dimmed;
            app.settings.changed();
            app.mods.set_hide_left_out(!dimmed);
            Ok(match dimmed {
                true => tr("A list the filter leaves out shows faded").into(),
                false => tr("A list the filter leaves out shows nothing").into(),
            })
        }
        Action::LogsKept { count } => {
            if !LOGS_KEPT.contains(count) {
                return Err(tr!(
                    "Logs kept is one of {}",
                    LOGS_KEPT.map(|n| n.to_string()).join(", ")
                ));
            }
            app.settings.prefs.logs_kept = *count;
            app.settings.changed();
            Ok(tr!("Logs kept: {}", count))
        }
        Action::SettingsFolderOpen { place } => {
            let nowhere = || tr("This run keeps no files of its own").to_owned();
            let path = match place {
                Place::Data => app
                    .logs
                    .store
                    .as_ref()
                    .map(|store| store.dir.clone())
                    .or_else(|| app.history.path.as_deref()?.parent().map(Path::to_path_buf))
                    .ok_or_else(nowhere)?,
                Place::Settings => app
                    .settings
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
                    .ok_or_else(nowhere)?,
                Place::Theme => {
                    let file = app.settings.own_path.clone().ok_or_else(nowhere)?;
                    match app.settings.own {
                        Some(_) => file,
                        None => file.parent().map(Path::to_path_buf).ok_or_else(nowhere)?,
                    }
                }
            };
            let said = tr!("Opened {}", path.display());
            app.opening.push(crate::info::Opening::Folder(path));
            Ok(said)
        }
        Action::GameVerify => {
            app.opening.push(crate::info::Opening::Page(VERIFY.into()));
            Ok(tr("Asked Steam to verify RimWorld's files").into())
        }
        Action::ModSettingsAsideAsk => {
            let (settings, data) = folders(app)?;
            app.confirm = Some(Ask {
                setting: None,
                title: tr("Set the mods' settings aside").into(),
                lines: vec![
                    tr!(
                        "Every Mod_*.xml is moved out of {} into a new folder in {}.",
                        settings.join("Config").display(),
                        data.display()
                    ),
                    tr("Mods start from their defaults. History can move the files back.").into(),
                ],
                go_label: named("Set aside"),
                danger: false,
                go: Action::ModSettingsAside,
                cancel: Action::ModSettingsAsideCancel,
                dont_ask: false,
            });
            Ok(tr("Waiting for your answer").into())
        }
        Action::ModSettingsAsideCancel => Ok(tr("Mod settings left where they are").into()),
        Action::ModSettingsAside => {
            let (settings, data) = folders(app)?;
            if app.live.running {
                return Err(running_says());
            }
            let game = app.game.as_ref().ok_or(tr("No game is loaded"))?;
            let (dir, home) = (game.game_dir.clone(), game.home.clone());
            let running = app.options.running;
            start(app, move || {
                Done::Aside(match game_closed(running, dir.as_deref(), &home) {
                    true => set_aside(settings, aside_folder(&data)),
                    false => Err(running_says()),
                })
            })
        }
        Action::OriginalListUse => {
            let file = app
                .game
                .as_ref()
                .ok_or(tr("These are made-up mods: there is no list from before"))?
                .config
                .with_file_name(ORIGINAL);
            start(app, move || {
                Done::Original(match file.is_file() {
                    true => rimstack_core::rimworld::modsconfig::read(&file)
                        .map(|config| config.active)
                        .map_err(|e| e.to_string()),
                    false => Err(tr(
                        "There's no list from before RimHub yet: the first Save keeps it",
                    )
                    .into()),
                })
            })
        }
        _ => unreachable!("only Settings' actions reach here"),
    }
}

/// `--describe`'s view of the screen and the choices it holds.
pub fn describe(app: &App) -> Value {
    let s = &app.options;
    let p = &app.settings.prefs;
    json!({
        "page": s.page,
        "pages": Page::ALL,
        "find": s.find.text,
        "off_default": changed(app, s.page).len(),
        "version_warnings": p.version_mode(&app.mods.current_game()),
        "font": p.font,
        "high_contrast": app.settings.theme().name == ThemeName::Contrast,
        "filtered_out": if p.hide_filtered { "hidden" } else { "dimmed" },
        "logs_kept": p.logs_kept,
        "update_channel": if p.update_beta { "beta" } else { "stable" },
        "update_every_hours": p.update_hours,
        "not_kept": app.settings.not_kept,
        "mod_settings": s.said,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Game;
    use crate::launches::Store;
    use rimstack_core::mods::library::Library;

    /// Made-up mods with a throwaway game settings folder and data folder.
    fn installed() -> (tempfile::TempDir, App) {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("settings/Config");
        std::fs::create_dir_all(&config).unwrap();
        for (name, says) in [
            ("Mod_1_Roads.xml", "roads"),
            ("Mod_2_Herds.xml", "herds"),
            ("Prefs.xml", "prefs"),
        ] {
            std::fs::write(config.join(name), says).unwrap();
        }
        let mut a = App::demo();
        a.game = Some(Game::at(config.join("ModsConfig.xml"), Library::default()));
        a.logs.store = Some(Store {
            dir: tmp.path().join(crate::brand::FOLDER),
        });
        a.options.running = |_, _| false;
        (tmp, a)
    }

    fn read(tmp: &tempfile::TempDir, name: &str) -> Option<String> {
        std::fs::read_to_string(tmp.path().join("settings/Config").join(name)).ok()
    }

    fn entry(a: &App) -> crate::history::Entry {
        a.history.kept.journal.last().unwrap().clone()
    }

    #[test]
    fn mod_settings_are_set_aside_only_after_asking_and_come_back_from_history() {
        let (tmp, mut a) = installed();
        a.apply(&Action::ModSettingsAsideAsk).unwrap();
        assert!(a.confirm.is_some());
        a.apply(&Action::ConfirmNo).unwrap();
        assert_eq!(read(&tmp, "Mod_1_Roads.xml").as_deref(), Some("roads"));

        a.apply(&Action::ModSettingsAsideAsk).unwrap();
        a.apply(&Action::ConfirmYes).unwrap();
        assert_eq!(read(&tmp, "Mod_1_Roads.xml"), None);
        assert_eq!(read(&tmp, "Prefs.xml").as_deref(), Some("prefs"));
        let made = entry(&a);
        assert_eq!(made.kind, JOURNAL);
        assert!(a.history.takes_back(&made));

        a.apply(&Action::HistoryTakeBack { id: made.id }).unwrap();
        assert_eq!(read(&tmp, "Mod_1_Roads.xml").as_deref(), Some("roads"));
        assert_eq!(read(&tmp, "Mod_2_Herds.xml").as_deref(), Some("herds"));
        assert!(entry(&a).taken_back);
        let aside: Undo = serde_json::from_value(made.undo).unwrap();
        assert!(!aside.aside.exists());
    }

    #[test]
    fn nothing_moves_back_once_a_file_changed_or_took_its_place() {
        let (tmp, mut a) = installed();
        a.apply(&Action::ModSettingsAside).unwrap();
        let id = entry(&a).id;
        let undo: Undo = serde_json::from_value(entry(&a).undo).unwrap();

        // The game wrote new settings for one mod: neither file moves.
        std::fs::write(tmp.path().join("settings/Config/Mod_2_Herds.xml"), "new").unwrap();
        assert!(a.apply(&Action::HistoryTakeBack { id }).is_err());
        assert_eq!(read(&tmp, "Mod_1_Roads.xml"), None);
        assert_eq!(read(&tmp, "Mod_2_Herds.xml").as_deref(), Some("new"));
        std::fs::remove_file(tmp.path().join("settings/Config/Mod_2_Herds.xml")).unwrap();

        // A set-aside copy was edited.
        std::fs::write(undo.aside.join("Mod_2_Herds.xml"), "edited").unwrap();
        assert!(a.apply(&Action::HistoryTakeBack { id }).is_err());
        assert_eq!(read(&tmp, "Mod_1_Roads.xml"), None);
        assert!(!entry(&a).taken_back);
    }

    #[test]
    fn a_running_game_keeps_its_mod_settings() {
        let (tmp, mut a) = installed();
        a.game.as_mut().unwrap().game_dir = Some(tmp.path().join("game"));
        a.options.running = |_, _| true;
        let why = a.apply(&Action::ModSettingsAside).unwrap_err();
        assert!(why.contains("running"), "{why}");
        a.options.running = |_, _| false;
        a.live.running = true;
        assert!(a.apply(&Action::ModSettingsAside).is_err());
        assert_eq!(read(&tmp, "Mod_1_Roads.xml").as_deref(), Some("roads"));
        assert!(a.history.kept.journal.is_empty());

        a.live.running = false;
        a.apply(&Action::ModSettingsAside).unwrap();
        a.options.running = |_, _| true;
        let id = entry(&a).id;
        assert!(a.apply(&Action::HistoryTakeBack { id }).is_err());
        assert_eq!(read(&tmp, "Mod_1_Roads.xml"), None);
    }

    #[test]
    fn made_up_mods_have_no_files_to_move() {
        let mut a = App::demo();
        assert!(a.apply(&Action::ModSettingsAsideAsk).is_err());
        assert!(a.apply(&Action::ModSettingsAside).is_err());
        assert!(a.apply(&Action::OriginalListUse).is_err());
        assert!(
            a.apply(&Action::SettingsFolderOpen { place: Place::Data })
                .is_err()
        );
        a.apply(&Action::GameVerify).unwrap();
        assert_eq!(a.opening, [crate::info::Opening::Page(VERIFY.into())]);
    }

    #[test]
    fn the_list_from_before_is_used_as_an_unsaved_edit() {
        let (tmp, mut a) = installed();
        assert!(a.apply(&Action::OriginalListUse).is_err(), "none yet");
        let before = crate::history::order_ids(&a);
        let first = &before[0];
        std::fs::write(
            tmp.path().join("settings/Config").join(ORIGINAL),
            format!("<ModsConfigData><activeMods><li>{first}</li></activeMods></ModsConfigData>"),
        )
        .unwrap();
        a.apply(&Action::SettingsOpen).unwrap();
        assert_eq!(a.options.original, Some(true));
        a.apply(&Action::OriginalListUse).unwrap();
        assert_eq!(crate::history::order_ids(&a), std::slice::from_ref(first));
        assert!(read(&tmp, "ModsConfig.xml").is_none(), "nothing written");
        a.apply(&Action::Undo).unwrap();
        assert_eq!(crate::history::order_ids(&a), before);
    }

    #[test]
    fn a_page_resets_what_differs_from_its_defaults() {
        let mut a = App::demo();
        assert!(
            a.apply(&Action::SettingsReset {
                page: Page::Appearance
            })
            .is_err()
        );
        a.apply(&Action::TextSize { scale: 1.2 }).unwrap();
        a.apply(&Action::HighContrast { on: true }).unwrap();
        a.apply(&Action::LogsKept { count: 25 }).unwrap();
        assert_eq!(changed(&a, Page::Appearance).len(), 2);
        a.apply(&Action::SettingsReset {
            page: Page::Appearance,
        })
        .unwrap();
        assert!(changed(&a, Page::Appearance).is_empty());
        assert_eq!(a.settings.prefs.logs_kept, 25, "another page's");
        assert!(a.apply(&Action::LogsKept { count: 7 }).is_err());
    }

    #[test]
    fn high_contrast_goes_back_to_the_theme_before_it() {
        let mut a = App::demo();
        a.apply(&Action::ThemeSet {
            theme: ThemeName::Midnight,
        })
        .unwrap();
        a.apply(&Action::HighContrast { on: true }).unwrap();
        a.apply(&Action::HighContrast { on: true }).unwrap();
        assert_eq!(a.settings.prefs.theme, ThemeName::Contrast);
        a.apply(&Action::HighContrast { on: false }).unwrap();
        assert_eq!(a.settings.prefs.theme, ThemeName::Midnight);
    }

    #[test]
    fn version_mismatches_warn_or_are_ignored_for_one_version_or_all() {
        let mut a = App::demo();
        let shown = a.issues().1.len();
        assert!(shown > 0);
        for mode in [VersionMode::ThisVersion, VersionMode::Never] {
            a.apply(&Action::VersionWarnings { mode }).unwrap();
            assert!(a.issues().1.is_empty(), "{mode:?}");
            assert_eq!(a.settings.prefs.version_mode(&a.mods.current_game()), mode);
        }
        assert!(!a.settings.prefs.hides_advisories("1.0") || a.settings.prefs.version_warnings_off);
        a.apply(&Action::IgnoreAdvisories { on: false }).unwrap();
        assert_eq!(a.issues().1.len(), shown);
    }

    #[test]
    fn a_font_is_picked_from_the_installed_ones() {
        let mut a = App::demo();
        a.apply(&Action::FontPicker { open: true }).unwrap();
        assert!(
            a.apply(&Action::FontSet {
                family: Some("Nope".into())
            })
            .is_err()
        );
        a.apply(&Action::FontSet {
            family: Some("Georgia".into()),
        })
        .unwrap();
        assert!(!a.options.fonts_open);
        assert_eq!(describe(&a)["font"], "Georgia");
        a.apply(&Action::FontSet { family: None }).unwrap();
        assert_eq!(a.settings.prefs.font, None);
    }

    #[test]
    fn a_list_the_filter_leaves_out_is_dimmed_or_empty() {
        use crate::model::Side;
        let mut a = App::demo();
        crate::filter::set(&mut a, "is:inactive");
        assert!(a.mods.dimmed(Side::Active));
        assert!(!a.mods.rows(Side::Active).is_empty());
        assert_eq!(a.mods.matched(Side::Active), 0);
        assert!(!a.mods.dimmed(Side::Inactive));
        a.apply(&Action::FilteredOut { dimmed: false }).unwrap();
        assert!(!a.mods.dimmed(Side::Active));
        assert!(a.mods.rows(Side::Active).is_empty());
    }

    #[test]
    fn a_folder_is_queued_for_the_system_to_open() {
        let (tmp, mut a) = installed();
        a.settings.own_path = Some(tmp.path().join("cfg/theme.json"));
        a.apply(&Action::SettingsFolderOpen {
            place: Place::Theme,
        })
        .unwrap();
        assert_eq!(
            a.opening,
            [crate::info::Opening::Folder(tmp.path().join("cfg"))],
            "its folder until there is a theme.json"
        );
    }
}
