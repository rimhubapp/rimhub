//! The window's state and the one place it changes. Clicks, keys, drags, tests and an agent's
//! `--actions` JSON all become an [`Action`] and go through [`App::apply`], so whatever a person
//! can do, a script can do by name and check by name, without hunting for pixels.

use std::collections::HashSet;
use std::path::PathBuf;

use std::sync::mpsc::{Receiver, channel};

use rimstack_core::mods::demo;
use rimstack_core::mods::library::Library;
use rune::{TextEdit, Waker};
use rune_kit::shell::{DockDropTarget, DockEdge, DockLayout};
use serde::{Deserialize, Serialize};

use crate::game::Game;
use crate::layout::{self, Panel, Preset, Screen};
use crate::model::{Mods, Row, Side};
use crate::sorting;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    /// Mods are named as they are shown; the first exact (case-blind) match wins.
    Select {
        name: String,
    },
    Activate {
        name: String,
    },
    Deactivate {
        name: String,
    },
    Toggle {
        name: String,
    },
    /// Puts `name` in the load order just before `before`.
    MoveBefore {
        name: String,
        before: String,
    },
    Nudge {
        name: String,
        by: isize,
    },
    Filter {
        text: String,
    },
    Undo,
    Redo,
    Preset {
        preset: Preset,
    },
    /// Shows a tab: Mods, Downloads or Lists, each with its own layout.
    Screen {
        screen: Screen,
    },
    Open {
        panel: Panel,
    },
    Close {
        panel: Panel,
    },
    /// Docks `panel` against `target`'s edge (`Left`, `Right`, `Top`, `Bottom`, or `Center` to
    /// swap or replace), or against the whole window's edge without a target.
    Dock {
        panel: Panel,
        target: Option<Panel>,
        edge: DockEdge,
    },
    Maximize {
        panel: Panel,
    },
    Restore,
    SwipeSkip,
    SwipeAdd,
    SwipeRestart,
    /// Shows the layout's editing chrome (grips, close and maximize, the closed panels, the
    /// presets). Nothing else changes; Done keeps what's arranged, Cancel puts it back.
    Customize,
    CustomizeDone,
    CustomizeCancel,
    /// Starts RimWorld (refused, politely, for made-up mods).
    Play,
    /// Screens as tabs along the top or a rail down the left.
    Navigation {
        nav: crate::prefs::Nav,
    },
    /// What the right-hand inspector shows: the selected mod, or every issue in the load order.
    /// A sort on show takes it over until it's kept or cancelled.
    Inspect {
        view: crate::workbench::Inspector,
    },
    /// The Details view's tab: `about`, `order` or `files`.
    DetailsTab {
        tab: crate::workbench::DetailsTab,
    },
    /// Selects the next (`by` 1) or previous (`by` -1) mod with an error in the load order, or
    /// with an advisory when there are no errors.
    IssueStep {
        by: isize,
    },
    /// Hides the "doesn't list RimWorld 1.x" advisories for the current game version, or shows
    /// them again.
    IgnoreAdvisories {
        on: bool,
    },
    IssuesAdvisoriesToggle,
    /// Collapses or opens every category heading of one list.
    CollapseAll {
        side: Side,
        collapsed: bool,
    },
    /// Goes to the mod the selected error group's stack trace points at.
    LogsShowInMods,
    /// Copies the selected error group's first line and stack trace.
    LogsCopyTrace,
    /// Writes the load order to `ModsConfig.xml`, keeping a backup beside it.
    Save,
    /// Puts the load order back as it was last saved.
    Revert,
    /// Works out the sorted order and shows every move with its reason; nothing changes yet.
    Sort,
    /// Keeps the sort on show (one step for undo).
    SortApply,
    SortCancel,
    /// Keeps the load order as a list named `name` (replacing RimHub's list of that name).
    ListSave {
        name: String,
    },
    /// Puts a list in the editor as one undo step; nothing reaches the game until Save.
    ListLoad {
        name: String,
    },
    ListDelete {
        name: String,
    },
    ListRename {
        name: String,
        to: String,
    },
    /// A list (or, without a name, the load order) as text RimStack and RimSort read.
    ListExport {
        #[serde(default)]
        name: Option<String>,
    },
    /// Keeps the package IDs found in pasted text as a list.
    ListImport {
        name: String,
        text: String,
    },
    /// Opens the command palette, with `query` typed in.
    PaletteOpen {
        #[serde(default)]
        query: Option<String>,
    },
    PaletteClose,
    /// Runs the palette's entry `at` (the first when not given) among those `query` finds.
    PaletteRun {
        query: String,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Opens the mod's folder in the system's file manager (a window only; headless runs queue it).
    OpenFolder {
        name: String,
    },
    /// Opens the mod's Steam Workshop page in the browser (a window only, as `OpenFolder`).
    OpenWorkshop {
        name: String,
    },
    /// Reads pasted Workshop links or ids, collections and Git links, and says what each is.
    DownloadsPaste {
        text: String,
    },
    /// Queues what the paste understood as new, and starts (or resumes) the queue.
    DownloadsStart,
    /// Queues a failed or cancelled download again, by its queue id.
    DownloadsRetry {
        id: u32,
    },
    /// Stops a queued or running download; removes a finished one from the list.
    DownloadsCancel {
        id: u32,
    },
    DownloadsClearFinished,
    /// Picks a theme by key: `rimhub-dark`, `rimhub-light`, `midnight`, `oled`, `daylight`,
    /// `contrast`, or `own` (the player's `theme.json`).
    ThemeSet {
        theme: crate::theme::ThemeName,
    },
    /// Text size, 1 as designed.
    TextSize {
        scale: f32,
    },
    /// The whole interface's size, as a browser's zoom.
    UiScale {
        scale: f32,
    },
    ReduceMotion {
        on: bool,
    },
    /// Opens Settings beside the dock (a locked layout too: it's not a rearrangement).
    SettingsOpen,
    SettingsClose,
    /// Reads a log into the Logs panel: the file at `path`, or without one the newest log the
    /// installed game wrote.
    LogsOpen {
        #[serde(default)]
        path: Option<String>,
    },
    /// A made-up log of about `lines` lines whose errors point at the mods shown.
    LogsGenerate {
        lines: usize,
    },
    /// Shows only the log's lines holding `text` (case-blind); empty shows them all.
    LogsFilter {
        text: String,
    },
    /// Selects an error group (0-based, as listed: the most frequent first) and jumps the log to
    /// its first line.
    LogsSelectGroup {
        at: usize,
    },
    /// Selects a line of the log by its number (1-based) and jumps to it.
    LogsSelectLine {
        line: usize,
    },
    UpdateAuto {
        on: bool,
    },
    UpdateCheck,
    UpdateInstall,
    UpdateDismiss,
}

pub struct App {
    pub mods: Mods,
    pub selected: Option<u32>,
    pub filter: TextEdit,
    /// The layout of the tab showing; the other tabs' wait in `stashed`.
    pub layout: DockLayout<Panel>,
    pub screen: Screen,
    pub stashed: std::collections::BTreeMap<Screen, DockLayout<Panel>>,
    /// Where the layout is kept; `None` keeps it for this run only (headless runs, `--fresh`).
    pub layout_path: Option<PathBuf>,
    pub skipped: HashSet<u32>,
    /// The last thing that happened, said in the status bar.
    pub notice: String,
    pub source: String,
    /// While the layout is being customized: the layout as it was, for Cancel to put back.
    pub customizing: Option<DockLayout<Panel>>,
    /// The inspector's view and the Details view's tab.
    pub inspector: crate::workbench::Inspector,
    pub details_tab: crate::workbench::DetailsTab,
    pub advisories_expanded: bool,
    /// The open dropdown menu, by key (view state, like the palette's text).
    pub menu: Option<&'static str>,
    /// Text waiting for the window to put on the clipboard.
    pub clipboard: Option<String>,
    /// The installed game; `None` for made-up mods, which can't be saved.
    pub game: Option<Game>,
    /// A sort on show, waiting to be kept or dropped.
    pub sort: Option<sorting::Preview>,
    /// Wakes the window when a save finishes; `None` headless, where saves run in place.
    pub waker: Option<Waker>,
    /// Theme, text size and the rest of Settings.
    pub settings: crate::prefs::Settings,
    saving: Option<Receiver<Result<Vec<String>, String>>>,
    pub lists: crate::lists::Lists,
    pub palette: crate::palette::State,
    /// Previews decoded at the size shown, bounded by count and bytes.
    pub images: crate::images::Images,
    /// Folders and pages to open, handed to the system by the window and never by a headless run.
    pub opening: Vec<crate::info::Opening>,
    /// The paste box and the download queue.
    pub downloads: crate::downloads::Downloads,
    /// The Logs panel: a log read and grouped off the window's thread.
    pub logs: crate::logs::Logs,
    pub updates: crate::update_actions::Updates,
}

impl App {
    pub fn demo() -> App {
        // One set of distinct mods, every 19th in the load order, so no name is on both sides.
        let (mut active, mut inactive) = (Vec::new(), Vec::new());
        for (i, m) in demo::generate(2300).into_iter().enumerate() {
            if i % 19 == 0 {
                active.push(m)
            } else {
                inactive.push(m)
            }
        }
        App::with(
            Mods::new(active, inactive),
            "2,300 made-up mods (--installed reads yours)",
        )
    }

    pub fn with(mods: Mods, source: impl Into<String>) -> App {
        let selected = mods.list(Side::Active).first().copied();
        App {
            mods,
            selected,
            filter: TextEdit::new(""),
            layout: Preset::Workbench.layout(),
            screen: Screen::Mods,
            stashed: Default::default(),
            layout_path: None,
            skipped: HashSet::new(),
            notice: String::new(),
            source: source.into(),
            customizing: None,
            inspector: Default::default(),
            details_tab: Default::default(),
            advisories_expanded: true,
            menu: None,
            clipboard: None,
            game: None,
            sort: None,
            waker: None,
            settings: Default::default(),
            saving: None,
            lists: Default::default(),
            palette: Default::default(),
            images: Default::default(),
            opening: Vec::new(),
            downloads: crate::downloads::Downloads::new(std::sync::Arc::new(
                crate::downloads::Fake::instant(),
            )),
            logs: Default::default(),
            updates: Default::default(),
        }
    }

    /// The installed mods, read by `rimstack-core` exactly as the gpui app reads them.
    pub fn installed() -> Result<App, String> {
        let started = std::time::Instant::now();
        let game = Game::read()?;
        let library = &game.library;
        let source = format!(
            "{} active, {} inactive, read in {} ms",
            library.active.len(),
            library.inactive.len(),
            started.elapsed().as_millis()
        );
        let mods = Mods::new(library.active.clone(), library.inactive.clone());
        let mut app = App::with(mods, source);
        app.game = Some(game);
        Ok(app)
    }

    /// A mod by its shown name, its package ID, or `#<uid>` (for twins with one name).
    pub fn find(&self, name: &str) -> Option<u32> {
        if let Some(uid) = name
            .trim()
            .strip_prefix('#')
            .and_then(|n| n.parse::<u32>().ok())
        {
            return self.mods.get(uid).map(|_| uid);
        }
        let name = name.trim().to_lowercase();
        Side::ALL
            .into_iter()
            .flat_map(|side| self.mods.list(side).iter().copied())
            .find(|&uid| {
                self.mods.get(uid).is_some_and(|m| {
                    m.name.to_lowercase() == name || (!m.id.is_empty() && m.id == name)
                })
            })
    }

    fn named(&self, name: &str) -> Result<u32, String> {
        self.find(name)
            .ok_or_else(|| format!("no mod is named {name:?}"))
    }

    /// The next inactive mod Mod Swipe offers: the shown inactive rows, in order, less those
    /// skipped this round.
    pub fn swipe_next(&self) -> Option<u32> {
        self.swipe_queue().next()
    }

    pub fn swipe_left(&self) -> usize {
        self.swipe_queue().count()
    }

    fn swipe_queue(&self) -> impl Iterator<Item = u32> + '_ {
        self.mods
            .rows(Side::Inactive)
            .iter()
            .filter_map(|row| match row {
                Row::Mod(uid) if !self.skipped.contains(uid) => Some(*uid),
                _ => None,
            })
    }

    pub fn apply(&mut self, action: &Action) -> Result<(), String> {
        let said = self.run(action)?;
        self.notice = said;
        Ok(())
    }

    fn run(&mut self, action: &Action) -> Result<String, String> {
        if self.updates.closing() {
            return Err("The update installer is starting".into());
        }
        // A sort on show was worked out from the list as it was: a change to the list drops it.
        let edits = matches!(
            action,
            Action::Activate { .. }
                | Action::Deactivate { .. }
                | Action::Toggle { .. }
                | Action::MoveBefore { .. }
                | Action::Nudge { .. }
                | Action::Undo
                | Action::Redo
                | Action::SwipeAdd
                | Action::Revert
        );
        if edits {
            self.sort = None;
        }
        Ok(match action {
            Action::Select { name } => {
                let uid = self.named(name)?;
                self.selected = Some(uid);
                self.palette.reveal = self.mods.reveal(uid);
                format!("Selected {name}")
            }
            Action::Activate { name } | Action::Deactivate { name } | Action::Toggle { name } => {
                let uid = self.named(name)?;
                let want = match action {
                    Action::Activate { .. } => Some(Side::Active),
                    Action::Deactivate { .. } => Some(Side::Inactive),
                    _ => None,
                };
                let now = self.mods.place(uid).map(|(s, _)| s);
                let to = want.unwrap_or_else(|| now.unwrap_or(Side::Inactive).other());
                if now == Some(to) {
                    return Ok(format!("{name} is already {}", to.key()));
                }
                self.mods.move_to(uid, to, None);
                self.selected = Some(uid);
                match to {
                    Side::Active => format!("Added {name} to the load order"),
                    Side::Inactive => format!("Removed {name} from the load order"),
                }
            }
            Action::MoveBefore { name, before } => {
                let (uid, target) = (self.named(name)?, self.named(before)?);
                if !self.mods.move_to(uid, Side::Active, Some(target)) {
                    return Err(format!("{name} is already there"));
                }
                self.selected = Some(uid);
                format!("Moved {name} before {before}")
            }
            Action::Nudge { name, by } => {
                let uid = self.named(name)?;
                if !self.mods.nudge(uid, *by) {
                    return Err(format!("{name} can't move further"));
                }
                format!("Moved {name} {}", if *by < 0 { "up" } else { "down" })
            }
            Action::Filter { text } => {
                self.filter = TextEdit::new(text.as_str());
                self.mods.set_filter(text);
                format!(
                    "{} active and {} inactive mods match",
                    self.mods.matched(Side::Active),
                    self.mods.matched(Side::Inactive)
                )
            }
            Action::Undo => {
                if !self.mods.undo() {
                    return Err("Nothing to undo".into());
                }
                "Undone".into()
            }
            Action::Redo => {
                if !self.mods.redo() {
                    return Err("Nothing to redo".into());
                }
                "Redone".into()
            }
            Action::Preset { preset } => {
                self.show(Screen::Mods);
                self.set_layout(preset.layout());
                format!("{} layout", preset.label())
            }
            Action::Screen { screen } => {
                self.show(*screen);
                format!("{} tab", screen.title())
            }
            Action::Open { panel } => {
                if self.layout.contains(panel) {
                    return Ok(format!("{} is already open", panel.title()));
                }
                self.layout.dock_at_root(*panel, DockEdge::Right, 0.3);
                self.layout_changed();
                format!("Opened {}", panel.title())
            }
            Action::Close { panel } => {
                if !self.layout.remove(panel) {
                    return Err(format!("{} is not open", panel.title()));
                }
                self.layout_changed();
                format!("Closed {}; it waits in the tray above", panel.title())
            }
            Action::Dock {
                panel,
                target,
                edge,
            } => {
                let drop = match target {
                    Some(t) => DockDropTarget::Leaf {
                        pane: *t,
                        edge: *edge,
                    },
                    None => DockDropTarget::Outer(*edge),
                };
                self.drop_panel(*panel, &drop)?
            }
            Action::Maximize { panel } => {
                if !self.layout.toggle_maximize(*panel) {
                    self.layout_changed();
                    return Ok(format!("Restored {}", panel.title()));
                }
                self.layout_changed();
                format!(
                    "{} fills the window; double-click its title to restore",
                    panel.title()
                )
            }
            Action::Restore => {
                self.layout.restore().ok_or("Nothing is maximized")?;
                self.layout_changed();
                "Restored the layout".into()
            }
            Action::SwipeSkip => {
                let uid = self.swipe_next().ok_or("Nothing left to swipe")?;
                self.skipped.insert(uid);
                self.selected = self.swipe_next().or(Some(uid));
                format!(
                    "Skipped {}",
                    self.mods.get(uid).map_or("", |m| m.name.as_str())
                )
            }
            Action::SwipeAdd => {
                let uid = self.swipe_next().ok_or("Nothing left to swipe")?;
                self.mods.move_to(uid, Side::Active, None);
                self.selected = self.swipe_next().or(Some(uid));
                format!(
                    "Added {} to the load order",
                    self.mods.get(uid).map_or("", |m| m.name.as_str())
                )
            }
            Action::Save => return self.save(),
            Action::Revert => {
                if !self.mods.revert() {
                    return Err("Nothing to revert: the load order is as saved".into());
                }
                "Back to the saved load order (undo takes it back)".into()
            }
            Action::Sort => {
                // The preview docks beside the load order, which is on the Mods tab.
                self.show(Screen::Mods);
                let fallback = Library::default();
                let library = self.game.as_ref().map_or(&fallback, |g| &g.library);
                let preview = sorting::preview(&self.mods, library);
                let n = preview.moves.len();
                if n == 0 {
                    self.sort = None;
                    return Ok("Already sorted: nothing would move".into());
                }
                self.sort = Some(preview);
                // The inspector shows the preview in place, so the load order keeps its width.
                // Without one on this layout, the preview docks beside the load order.
                if !self.layout.contains(&Panel::Details) && !self.layout.contains(&Panel::Sort) {
                    if self.layout.contains(&Panel::Active) {
                        self.layout.dock_at_leaf(
                            Panel::Sort,
                            &Panel::Active,
                            DockEdge::Right,
                            0.42,
                        );
                    } else {
                        self.layout.dock_at_root(Panel::Sort, DockEdge::Right, 0.35);
                    }
                }
                format!(
                    "Sort would move {n} mod{}: keep it or cancel",
                    crate::ui::plural(n)
                )
            }
            Action::SortApply => {
                let preview = self.sort.take().ok_or("No sort on show")?;
                let n = preview.moves.len();
                self.mods
                    .set_active_order(preview.order, &preview.categories);
                if self.layout.contains(&Panel::Sort) {
                    self.layout.remove(&Panel::Sort);
                }
                format!(
                    "Sorted: {n} mod{} moved (undo takes it back)",
                    crate::ui::plural(n)
                )
            }
            Action::SortCancel => {
                self.sort.take().ok_or("No sort on show")?;
                if self.layout.contains(&Panel::Sort) {
                    self.layout.remove(&Panel::Sort);
                }
                "Sort dropped: nothing moved".into()
            }
            Action::Customize
            | Action::CustomizeDone
            | Action::CustomizeCancel
            | Action::Play
            | Action::Navigation { .. }
            | Action::Inspect { .. }
            | Action::DetailsTab { .. }
            | Action::IssueStep { .. }
            | Action::IgnoreAdvisories { .. }
            | Action::IssuesAdvisoriesToggle
            | Action::CollapseAll { .. }
            | Action::LogsShowInMods
            | Action::LogsCopyTrace => return crate::workbench::run(self, action),
            Action::SwipeRestart => {
                self.skipped.clear();
                "Mod Swipe starts over".into()
            }
            Action::ListSave { .. }
            | Action::ListLoad { .. }
            | Action::ListDelete { .. }
            | Action::ListRename { .. }
            | Action::ListExport { .. }
            | Action::ListImport { .. } => return crate::lists::run(self, action),
            Action::PaletteOpen { .. } | Action::PaletteClose | Action::PaletteRun { .. } => {
                return crate::palette::run(self, action);
            }
            Action::OpenFolder { name } => return self.open_folder(self.named(name)?),
            Action::OpenWorkshop { name } => return self.open_workshop(self.named(name)?),
            Action::DownloadsPaste { .. }
            | Action::DownloadsStart
            | Action::DownloadsRetry { .. }
            | Action::DownloadsCancel { .. }
            | Action::DownloadsClearFinished => return crate::downloads::run(self, action),
            Action::ThemeSet { theme } => self.settings.set_theme(*theme)?,
            Action::TextSize { scale } => self.settings.set_text_scale(*scale)?,
            Action::UiScale { scale } => self.settings.set_ui_scale(*scale)?,
            Action::ReduceMotion { on } => self.settings.set_reduce_motion(*on),
            // Settings is a tab of its own (the gear), so it's a place to go, not a rearrangement.
            Action::SettingsOpen => {
                self.show(Screen::Settings);
                if !self.layout.contains(&Panel::Settings) {
                    self.layout = Screen::Settings.default_layout();
                    self.layout_changed();
                }
                "Settings: theme, text size and motion".into()
            }
            Action::LogsOpen { path } => {
                let source = match (path, &self.game) {
                    (Some(path), _) => crate::logs::Source::File(PathBuf::from(path)),
                    (None, Some(game)) => crate::logs::Source::Game(game.settings_dir()),
                    (None, None) => {
                        return Err("These are made-up mods with no game log: give a path, or try a sample log"
                            .into());
                    }
                };
                self.open_log(source)?
            }
            Action::LogsGenerate { lines } => {
                let mods = self
                    .mods
                    .list(Side::Active)
                    .iter()
                    .filter_map(|&u| self.mods.get(u))
                    .map(|m| m.name.clone())
                    .take(24)
                    .collect();
                self.open_log(crate::logs::Source::Sample {
                    lines: (*lines).clamp(1, 2_000_000),
                    mods,
                })?
            }
            Action::LogsFilter { text } => self.logs.filter_by(text, self.waker.as_ref()),
            Action::LogsSelectGroup { at } => self.logs.select_group(*at)?,
            Action::LogsSelectLine { line } => self.logs.select_line(*line)?,
            Action::SettingsClose => {
                if self.screen != Screen::Settings {
                    return Err("Settings is not open".into());
                }
                self.show(Screen::Mods);
                "Closed Settings".into()
            }
            Action::UpdateAuto { .. }
            | Action::UpdateCheck
            | Action::UpdateInstall
            | Action::UpdateDismiss => return crate::update_actions::run(self, action),
        })
    }

    fn save(&mut self) -> Result<String, String> {
        let game = self
            .game
            .as_ref()
            .ok_or("These are made-up mods: start with --installed to save yours")?;
        if self.saving.is_some() {
            return Err("Already saving".into());
        }
        if self.mods.changes() == 0 {
            return Ok("Nothing to save".into());
        }
        let job = game.saving(self.mods.active_ids());
        match &self.waker {
            // A window: the disk is touched off its thread, and `poll` lands the answer.
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(job.run());
                    waker();
                });
                self.saving = Some(rx);
                Ok("Saving…".into())
            }
            None => {
                let ids = job.run()?;
                Ok(self.saved(ids))
            }
        }
    }

    fn saved(&mut self, ids: Vec<String>) -> String {
        self.mods.mark_saved();
        if let Some(game) = &mut self.game {
            game.saved_ids = ids;
            let backup = crate::game::backup_of(&game.config);
            return format!(
                "Saved ModsConfig.xml (the previous one is kept as {})",
                backup.file_name().unwrap_or_default().to_string_lossy()
            );
        }
        "Saved".into()
    }

    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Lands a finished save, log read or log filter; true when something changed on screen.
    pub fn poll(&mut self) -> bool {
        let (lists, said) = self.lists.poll(self.waker.as_ref());
        if let Some(said) = said {
            self.notice = said;
        }
        let changed = crate::downloads::poll(self) | lists | self.poll_logs();
        let changed = changed | crate::update_actions::poll(self);
        let Some(rx) = &self.saving else {
            return changed;
        };
        let Ok(result) = rx.try_recv() else {
            return changed;
        };
        self.saving = None;
        self.notice = match result {
            Ok(ids) => self.saved(ids),
            Err(why) => format!("Not saved: {why}"),
        };
        true
    }

    fn poll_logs(&mut self) -> bool {
        match self.logs.poll(self.waker.as_ref()) {
            Some(said) => {
                self.notice = said;
                true
            }
            None => false,
        }
    }

    /// Reads a log for the Logs panel and opens the panel if it's closed.
    fn open_log(&mut self, source: crate::logs::Source) -> Result<String, String> {
        if self.logs.is_reading() {
            return Err("Already reading a log".into());
        }
        let owners = match &self.game {
            Some(game) => crate::logs::Owners::Installed(
                game.library
                    .active
                    .iter()
                    .filter_map(|m| Some((game.library.get(m.installed?)?.clone(), m.name.clone())))
                    .collect(),
            ),
            None => crate::logs::Owners::Named(
                Side::ALL
                    .into_iter()
                    .flat_map(|side| self.mods.list(side).iter())
                    .filter_map(|&u| self.mods.get(u))
                    .map(|m| m.name.clone())
                    .collect(),
            ),
        };
        let said = self.logs.open(source, owners, self.waker.as_ref())?;
        self.show(Screen::Logs);
        if !self.layout.contains(&Panel::Logs) {
            self.layout.dock_at_root(Panel::Logs, DockEdge::Bottom, 0.5);
            self.layout_changed();
        }
        Ok(said)
    }

    /// Applies a resolved dock drop: from a drag, the tray, or an action.
    pub fn drop_panel(
        &mut self,
        panel: Panel,
        target: &DockDropTarget<Panel>,
    ) -> Result<String, String> {
        let outcome = self.layout.apply_drop(panel, target, 0.5);
        if !outcome.changed() {
            return Err(format!("{} stays where it is", panel.title()));
        }
        self.layout_changed();
        Ok(match outcome {
            rune_kit::shell::DockOutcome::Replaced { previous } => {
                format!(
                    "{} took {}'s place; {} waits in the tray",
                    panel.title(),
                    previous.title(),
                    previous.title()
                )
            }
            rune_kit::shell::DockOutcome::Swapped => format!("Swapped {}", panel.title()),
            _ => format!("Docked {}", panel.title()),
        })
    }

    pub fn set_layout(&mut self, layout: DockLayout<Panel>) {
        self.layout = layout;
        self.layout_changed();
    }

    pub fn layout_changed(&mut self) {
        if let Some(path) = &self.layout_path {
            layout::save_in_background(path.clone(), &self.workspace());
        }
    }

    /// Every tab's layout, the showing one included.
    pub fn workspace(&self) -> layout::Workspace {
        let mut screens = self.stashed.clone();
        screens.insert(self.screen, self.layout.clone());
        layout::Workspace {
            screen: self.screen,
            screens,
        }
    }

    /// Starts from a kept workspace: its tab showing, the rest stashed.
    pub fn restore_workspace(&mut self, mut w: layout::Workspace) {
        self.screen = w.screen;
        self.layout = w
            .screens
            .remove(&w.screen)
            .unwrap_or_else(|| w.screen.default_layout());
        self.stashed = w.screens;
    }

    /// Shows `screen`'s tab, keeping the one showing for when it comes back.
    pub fn show(&mut self, screen: Screen) {
        if screen == self.screen {
            return;
        }
        let next = self
            .stashed
            .remove(&screen)
            .unwrap_or_else(|| screen.default_layout());
        // Leaving a screen keeps what was arranged on it.
        self.customizing = None;
        let was = std::mem::replace(&mut self.layout, next);
        self.stashed.insert(self.screen, was);
        self.screen = screen;
        self.layout_changed();
    }

    /// Moves the selection within its list's shown rows.
    pub fn step_selection(&mut self, by: isize) {
        let Some(uid) = self.selected else { return };
        let Some((side, _)) = self.mods.place(uid) else {
            return;
        };
        let shown: Vec<u32> = self
            .mods
            .rows(side)
            .iter()
            .filter_map(|r| if let Row::Mod(u) = r { Some(*u) } else { None })
            .collect();
        if let Some(at) = shown.iter().position(|&u| u == uid) {
            let to = (at as isize + by).clamp(0, shown.len() as isize - 1) as usize;
            self.selected = Some(shown[to]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30 active and 50 inactive mods, every name distinct.
    fn app() -> App {
        let (mut active, mut inactive) = (Vec::new(), Vec::new());
        for (i, m) in demo::generate(80).into_iter().enumerate() {
            if i % 8 < 3 {
                active.push(m)
            } else {
                inactive.push(m)
            }
        }
        App::with(Mods::new(active, inactive), "test")
    }

    fn first_name(a: &App, side: Side) -> String {
        a.mods.get(a.mods.list(side)[0]).unwrap().name.clone()
    }

    #[test]
    fn actions_from_json_drive_the_app_by_name() {
        let mut a = app();
        let name = first_name(&a, Side::Inactive);
        let script = format!(
            r#"[{{"do":"activate","name":"{name}"}},{{"do":"close","panel":"details"}},
               {{"do":"dock","panel":"details","target":"inactive","edge":"Bottom"}}]"#
        );
        let actions: Vec<Action> = serde_json::from_str(&script).unwrap();
        for action in &actions {
            a.apply(action).unwrap();
        }
        assert_eq!(
            a.mods.place(a.find(&name).unwrap()).unwrap().0,
            Side::Active
        );
        assert!(a.layout.contains(&Panel::Details));
        assert_eq!(
            layout::closed(&a.layout),
            vec![Panel::Swipe, Panel::Overview]
        );
        assert!(
            a.apply(&Action::Select {
                name: "Not a mod".into()
            })
            .is_err()
        );
    }

    #[test]
    fn dropping_a_closed_panel_on_a_centre_replaces_and_trays_the_other() {
        let mut a = app();
        let drop = DockDropTarget::Leaf {
            pane: Panel::Details,
            edge: DockEdge::Center,
        };
        a.drop_panel(Panel::Swipe, &drop).unwrap();
        assert!(a.layout.contains(&Panel::Swipe));
        assert_eq!(
            layout::closed(&a.layout),
            vec![Panel::Details, Panel::Overview]
        );
    }

    #[test]
    fn presets_and_customize_round_trip_layouts() {
        let mut a = app();
        a.apply(&Action::Preset {
            preset: Preset::Mirrored,
        })
        .unwrap();
        let mirrored = a.layout.clone();
        a.apply(&Action::Customize).unwrap();
        assert!(a.is_customizing());
        a.apply(&Action::Close {
            panel: Panel::Details,
        })
        .unwrap();
        assert!(!a.layout.contains(&Panel::Details));
        a.apply(&Action::CustomizeCancel).unwrap();
        assert_eq!(a.layout, mirrored, "Cancel puts the layout back");
        assert!(!a.is_customizing());

        a.apply(&Action::Preset {
            preset: Preset::Focus,
        })
        .unwrap();
        assert_eq!(a.layout, Preset::Focus.layout());
        a.apply(&Action::Customize).unwrap();
        a.apply(&Action::Open {
            panel: Panel::Overview,
        })
        .unwrap();
        a.apply(&Action::CustomizeDone).unwrap();
        assert!(a.layout.contains(&Panel::Overview), "Done keeps changes");
    }

    /// A load order of `n` made-up mods with package IDs, and a `ModsConfig.xml` in a folder of
    /// its own that holds it.
    fn saveable(n: usize) -> (App, std::path::PathBuf) {
        let mut active = demo::generate(n);
        for (i, m) in active.iter_mut().enumerate() {
            m.id = format!("test.mod{i}");
        }
        let inactive: Vec<_> = demo::generate(5)
            .into_iter()
            .enumerate()
            .map(|(i, mut m)| {
                m.id = format!("test.spare{i}");
                m.name = format!("Spare {i}");
                m
            })
            .collect();
        let dir = std::env::temp_dir().join(format!("rimhub-save-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("ModsConfig.xml");
        let lis: String = active
            .iter()
            .map(|m| {
                format!(
                    "
    <li>{}</li>",
                    m.id
                )
            })
            .collect();
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>
<ModsConfigData>
  <version>1.6</version>
  <activeMods>{lis}
  </activeMods>
</ModsConfigData>
"
        );
        std::fs::write(&config, xml).unwrap();
        let mut library = Library::default();
        library.active = active.clone();
        let mut app = App::with(Mods::new(active, inactive), "test");
        app.game = Some(Game::at(config.clone(), library));
        (app, config)
    }

    #[test]
    fn save_writes_modsconfig_keeps_a_backup_and_refuses_outside_changes() {
        let (mut a, config) = saveable(6);
        assert_eq!(a.apply(&Action::Save), Ok(()));
        assert_eq!(a.notice, "Nothing to save");
        a.apply(&Action::Activate {
            name: "Spare 0".into(),
        })
        .unwrap();
        a.apply(&Action::Save).unwrap();
        let written = rimstack_core::rimworld::modsconfig::read(&config)
            .unwrap()
            .active;
        assert!(written.contains(&"test.spare0".to_string()));
        assert!(
            crate::game::backup_of(&config).exists(),
            "the old file is kept beside it"
        );
        assert_eq!(a.mods.changes(), 0);

        // Someone else rewrites the file: the next save refuses rather than overwrite it.
        let text = std::fs::read_to_string(&config)
            .unwrap()
            .replace("test.mod1", "other.mod");
        std::fs::write(&config, text).unwrap();
        a.apply(&Action::Deactivate {
            name: "Spare 0".into(),
        })
        .unwrap();
        let refused = a.apply(&Action::Save).unwrap_err();
        assert!(refused.contains("changed outside"), "{refused}");
        let _ = std::fs::remove_dir_all(config.parent().unwrap());
    }

    #[test]
    fn made_up_mods_refuse_to_save() {
        let mut a = app();
        let name = first_name(&a, Side::Inactive);
        a.apply(&Action::Activate { name }).unwrap();
        assert!(a.apply(&Action::Save).unwrap_err().contains("made-up"));
    }

    #[test]
    fn sort_previews_every_move_then_keeps_it_as_one_undo_step() {
        let mut a = app();
        let order = a.mods.list(Side::Active).to_vec();
        let last = a.mods.get(*order.last().unwrap()).unwrap().name.clone();
        let first = a.mods.get(order[0]).unwrap().name.clone();
        // An interface mod dragged to the top: the categories say it belongs back down.
        a.apply(&Action::MoveBefore {
            name: last.clone(),
            before: first,
        })
        .unwrap();
        let moved = a.mods.list(Side::Active).to_vec();
        a.apply(&Action::Sort).unwrap();
        let preview = a.sort.clone().expect("a sort on show");
        assert!(
            preview.moves.iter().any(|m| m.name == last),
            "{:?}",
            preview.moves
        );
        assert!(preview.moves.iter().all(|m| !m.why.is_empty()));
        assert_eq!(
            a.mods.list(Side::Active),
            moved.as_slice(),
            "nothing moves before Keep"
        );
        assert_eq!(a.view(), crate::workbench::View::Sort);

        a.apply(&Action::SortApply).unwrap();
        let cats: Vec<_> = a
            .mods
            .list(Side::Active)
            .iter()
            .map(|&u| a.mods.get(u).unwrap().category)
            .collect();
        assert!(
            cats.windows(2).all(|w| w[0] <= w[1]),
            "back among its category: {cats:?}"
        );
        assert_ne!(
            a.mods.list(Side::Active)[0],
            moved[0],
            "the dragged mod left the top"
        );
        assert_eq!(a.view(), crate::workbench::View::Details);
        a.apply(&Action::Sort).unwrap();
        assert!(a.sort.is_none(), "sorting the result again moves nothing");
        a.apply(&Action::Undo).unwrap();
        assert_eq!(a.mods.list(Side::Active), moved.as_slice());
    }

    #[test]
    fn revert_goes_back_to_the_saved_order() {
        let mut a = app();
        let before = a.mods.list(Side::Active).to_vec();
        let name = first_name(&a, Side::Inactive);
        a.apply(&Action::Activate { name }).unwrap();
        a.apply(&Action::Revert).unwrap();
        assert_eq!(a.mods.list(Side::Active), before.as_slice());
        assert_eq!(a.mods.changes(), 0);
    }

    #[test]
    fn each_tab_keeps_its_own_layout_and_presets_go_back_to_mods() {
        let mut a = app();
        a.apply(&Action::Close {
            panel: Panel::Details,
        })
        .unwrap();
        a.apply(&Action::Screen {
            screen: Screen::Downloads,
        })
        .unwrap();
        assert!(a.layout.contains(&Panel::Downloads));
        // Side by side: a Mods panel opened on the Downloads tab stays there.
        a.apply(&Action::Open {
            panel: Panel::Active,
        })
        .unwrap();
        a.apply(&Action::Screen {
            screen: Screen::Mods,
        })
        .unwrap();
        assert!(
            !a.layout.contains(&Panel::Details),
            "Mods came back as it was left"
        );
        a.apply(&Action::Screen {
            screen: Screen::Downloads,
        })
        .unwrap();
        assert!(a.layout.contains(&Panel::Active));
        a.apply(&Action::Preset {
            preset: Preset::Focus,
        })
        .unwrap();
        assert_eq!(a.screen, Screen::Mods);
        assert_eq!(a.layout, Preset::Focus.layout());
        let w = a.workspace();
        assert_eq!(w.screens.len(), 2, "Mods and Downloads were visited");
        let mut b = app();
        b.restore_workspace(w.clone());
        assert_eq!(b.workspace(), w);
    }

    #[test]
    fn swipe_walks_the_shown_inactive_mods() {
        let mut a = app();
        let first = a.swipe_next().unwrap();
        a.apply(&Action::SwipeSkip).unwrap();
        let second = a.swipe_next().unwrap();
        assert_ne!(first, second);
        a.apply(&Action::SwipeAdd).unwrap();
        assert_eq!(a.mods.place(second).unwrap().0, Side::Active);
        a.apply(&Action::SwipeRestart).unwrap();
        assert_eq!(a.swipe_next(), Some(first));
    }

    #[test]
    fn settings_open_as_a_tab_and_themes_apply_by_key() {
        use crate::theme::ThemeName;
        let mut a = app();
        a.apply(&Action::SettingsOpen).unwrap();
        assert_eq!(a.screen, Screen::Settings);
        assert!(a.layout.contains(&Panel::Settings));
        assert!(layout::closed_on(&a.layout, Screen::Settings).is_empty());
        let json = r#"[{"do":"theme_set","theme":"contrast"},{"do":"text_size","scale":1.1}]"#;
        let actions: Vec<Action> = serde_json::from_str(json).unwrap();
        for action in &actions {
            a.apply(action).unwrap();
        }
        assert_eq!(a.settings.theme().name, ThemeName::Contrast);
        assert_eq!(a.settings.prefs.text_scale, 1.1);
        assert!(a.apply(&Action::TextSize { scale: 3.0 }).is_err());
        assert!(
            a.apply(&Action::ThemeSet {
                theme: ThemeName::Own
            })
            .is_err(),
            "no theme.json in a test"
        );
        a.apply(&Action::SettingsClose).unwrap();
        assert_eq!(a.screen, Screen::Mods);
        assert!(!a.layout.contains(&Panel::Settings));
        assert!(a.apply(&Action::SettingsClose).is_err());
    }

    #[test]
    fn log_actions_open_filter_and_jump_and_refuse_in_words() {
        let mut a = app();
        let err = a.apply(&Action::LogsOpen { path: None }).unwrap_err();
        assert!(err.contains("made-up mods"), "{err}");
        assert!(a.apply(&Action::LogsFilter { text: "x".into() }).is_ok());
        assert!(a.apply(&Action::LogsSelectGroup { at: 0 }).is_err());

        a.apply(&Action::LogsGenerate { lines: 5_000 }).unwrap();
        assert!(
            a.layout.contains(&Panel::Logs),
            "opening a log opens its panel"
        );
        assert!(a.notice.starts_with("Read 5"), "{}", a.notice);
        let groups = a.logs.loaded.as_ref().unwrap().groups.clone();
        assert!(
            groups.iter().any(|g| !g.mods.is_empty()),
            "traces point at the mods shown"
        );

        a.apply(&Action::LogsFilter {
            text: "WARN".into(),
        })
        .unwrap();
        let shown = a.logs.rows();
        assert!(shown > 0 && shown < 5_000, "{shown}");
        a.apply(&Action::LogsSelectGroup { at: 0 }).unwrap();
        assert_eq!(a.logs.line, Some(groups[0].line));
        assert!(a.apply(&Action::LogsSelectLine { line: 0 }).is_err());
        a.apply(&Action::LogsSelectLine { line: 3 }).unwrap();
        assert_eq!(a.logs.line, Some(2));
    }
}
