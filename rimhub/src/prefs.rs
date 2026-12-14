//! The player's appearance choices (theme, text size, UI scale, reduced motion), kept in
//! `settings.json` in the app's folder, and the `theme.json` the player may write there, watched
//! so an edit shows without a restart.

use rimstack_core::base::translate::named;
use rimstack_core::mods::list::SortKey;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, SystemTime};

use rune::Waker;
use serde::{Deserialize, Serialize};

use crate::language::tr;
use crate::theme::{self, Theme, ThemeName};
use crate::tr;

pub const UI_SCALES: [f32; 5] = [0.85, 1.0, 1.15, 1.3, 1.5];

/// The default look's version: raised when a new default should reach copies on the old one.
const LOOK: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: ThemeName,
    /// Which default look these preferences have seen (`LOOK`).
    pub look: u32,
    /// The language RimHub is shown in (`language::LANGUAGES`' tag). `None` until a first
    /// start picks the system's; one RimHub doesn't have shows as English.
    pub language: Option<String>,
    pub text_scale: f32,
    pub ui_scale: f32,
    pub reduce_motion: bool,
    /// Where the screens are listed: tabs along the top, or a slim rail down the left.
    pub nav: Nav,
    /// The rail folded to icons by choice; a narrow window folds it whatever this says.
    pub rail_compact: bool,
    #[serde(default)]
    pub startup_page: Option<crate::layout::Screen>,
    /// The starting workspace choice. It never controls row density.
    pub simple_workspace: bool,
    /// Preferences saved when Simple was first applied, restored when returning to Advanced.
    pub advanced_workspace: Option<AdvancedWorkspace>,
    /// The game version whose "doesn't list it" advisories the player chose to hide. Scoped to
    /// a version, so the next game version's advisories show again.
    pub ignored_version: Option<String>,
    pub check_updates: bool,
    /// Community databases switched off (RimStack's `databasesOff`): each is on unless listed.
    pub databases_off: Vec<crate::community::Database>,
    /// After a game started from RimHub ends, ask whether its mods worked. Off until the player
    /// turns it on (Settings, or the first run).
    pub ask_after_games: bool,
    /// Where answers are sent: the address of a reports server. New installs get RimHub's own
    /// (`brand::REPORTS_URL`); with it empty nothing is ever sent.
    pub reports_url: String,
    /// Mods whose replacement isn't suggested again, by the key the replacements list uses (the
    /// Workshop id; RimStack's `replacementsIgnored`).
    pub replacements_ignored: Vec<String>,
    /// The first run's steps were finished (RimStack's `setupDone`): they don't show again.
    pub setup_done: bool,
    /// The intro tour was finished or skipped: it doesn't start by itself again.
    pub tour_seen: bool,
    /// Game folders the player chose in the first run, in place of the ones found.
    pub folders: crate::first_run::Folders,
    /// A Steam Web API key is kept in the credential store (RimStack's `steamKeyKept`): the store
    /// is asked only when this says there's something to find. Never the key itself.
    pub steam_key_kept: bool,
    /// Workshop items watched for updates, by id, with the update time last seen (0 until the
    /// first check sets a baseline). RimStack's `watchedMods`.
    pub workshop_watched: std::collections::BTreeMap<String, u64>,
    /// RimStack's kept key was looked for (and, if found, copied as RimHub's): it isn't again,
    /// so a key forgotten in RimHub stays forgotten.
    pub rimstack_key_checked: bool,
    /// Steam's adult content is left out of the Workshop browser unless this is on.
    pub show_mature: bool,
    pub workshop_hide_installed: bool,
    pub workshop_searches: Vec<crate::workshop::Bookmark>,
    pub hide_hub_workshop: bool,
    pub hub_workshop_first: bool,
    /// The Inactive list's order as RimStack keeps it (`columns::kept`): "" by category,
    /// "name", "updated down".
    pub inactive_order: String,
    /// Sort follows the load-order hints in mods' patch files.
    pub patch_hints: bool,
    /// How tall the mod lists' rows are.
    pub mod_rows: ModRows,
    /// Optional columns hidden in the active mod list.
    pub hidden_columns: Vec<ModColumn>,
    /// The order of the load order's optional columns, as the player moved them
    /// (`ModColumn::ordered` fills in any left out); empty is the usual order.
    pub column_order: Vec<ModColumn>,
    /// Optional columns the player turned on that start hidden (`ModColumn::starts_hidden`).
    pub added_columns: Vec<ModColumn>,
    /// Column widths the player dragged, in points; a column left out keeps its usual one.
    pub column_widths: std::collections::BTreeMap<ModColumn, u16>,
    /// Workshop pages open in the Steam client rather than the browser.
    pub workshop_in_steam: bool,
    /// Confirmations the player said not to show again, by key (`confirm::SETTINGS`): their
    /// action runs at once. Settings' "Ask before …" switches bring them back.
    pub dont_ask: std::collections::BTreeSet<String>,
    /// Questions the player ticked "Don't show this again" on; each is asked unless listed.
    pub not_asked: Vec<Asked>,
    /// Installed mods are checked for updates by themselves (RimStack's `autoUpdates`): Steam is
    /// asked about Workshop ids and Git about each checkout. Off until the player turns it on,
    /// since RimHub uses the network only when asked.
    pub mod_checks: bool,
    /// The Hub asks GitHub, GitLab and Codeberg for the releases of Git checkouts. Off until the
    /// player turns it on, since it sends repository names to those hosts.
    pub git_releases: bool,
    /// With `git_releases`, also asks about mods whose About page links to a Git repository
    /// (Workshop mods, mostly). Off until the player turns it on.
    pub git_releases_workshop: bool,
    /// The Hub asks Steam for RimWorld's own announcements, once a day. Off until the player
    /// turns it on: it isn't about their mods.
    pub rimworld_news: bool,
    /// Minutes between two of those checks (RimStack's `updateEvery`), one of
    /// `mod_updates::remote::EVERY`.
    pub mod_check_minutes: u64,
    /// Play starts the game's own program from its folder (RimStack's `launch` = "direct")
    /// rather than asking Steam to. A Flatpak sandbox always asks Steam.
    /// `None` until the player chooses: then Play guesses from where the game is installed.
    pub launch_directly: Option<bool>,
    /// Given to the game when Play starts it, as in Steam's launch options (RimStack's
    /// `launchArguments`).
    pub launch_arguments: String,
    /// Mods not listing the installed game are never advisories (RimStack's `versionWarnings`
    /// off); `ignored_version` ignores them for one game version.
    pub version_warnings_off: bool,
    /// Copies of the game's logs RimHub keeps (RimStack's `logsKept`).
    pub logs_kept: usize,
    pub logs_wrap_lines: bool,
    pub logs_wrap_trace: bool,
    /// RimHub's own update check also offers pre-releases.
    pub update_beta: bool,
    /// Hours between those checks, one of `UPDATE_HOURS`.
    pub update_hours: u32,
    /// The font family the window is written in; `None` for RimHub's own.
    pub font: Option<String>,
    /// The theme High contrast replaced, to go back to.
    pub before_contrast: Option<ThemeName>,
    /// A list the filter matches nothing in shows nothing, not its mods faded.
    pub hide_filtered: bool,
    /// An FFmpeg the player pointed at; looked for after RimHub's own copy, before the PATH.
    pub ffmpeg_path: Option<String>,
    /// The one folder, other than RimHub's own, timelapse videos are written to.
    pub video_folder: Option<String>,
    /// The AI assistant: which backend, what the player allowed, which models. Never a key.
    pub assistant: crate::assistant::chat::Config,
}

pub const UPDATE_HOURS: [u32; 4] = [1, 6, 24, 168];

/// What mods not listing the installed game do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionMode {
    Warn,
    ThisVersion,
    Never,
}

impl VersionMode {
    pub const ALL: [Self; 3] = [Self::Warn, Self::ThisVersion, Self::Never];

    pub fn label(self) -> &'static str {
        match self {
            Self::Warn => named("Warn"),
            Self::ThisVersion => named("Ignore for this version"),
            Self::Never => named("Ignore"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModColumn {
    Author,
    Version,
    Load,
    Updated,
    Downloaded,
    Activated,
    Size,
    Dependencies,
    Tags,
}

impl ModColumn {
    pub const ALL: [Self; 9] = [
        Self::Author,
        Self::Version,
        Self::Load,
        Self::Updated,
        Self::Downloaded,
        Self::Activated,
        Self::Size,
        Self::Dependencies,
        Self::Tags,
    ];

    /// Not shown until the player asks: the table stays calm.
    pub fn starts_hidden(self) -> bool {
        matches!(
            self,
            Self::Updated | Self::Downloaded | Self::Activated | Self::Size | Self::Tags
        )
    }

    /// What a click on its heading orders the load order by; dependencies have no order.
    pub fn sort_key(self) -> Option<SortKey> {
        Some(match self {
            Self::Author => SortKey::Author,
            Self::Version => SortKey::Version,
            Self::Load => SortKey::Load,
            Self::Updated => SortKey::Updated,
            Self::Downloaded => SortKey::Downloaded,
            Self::Activated => SortKey::Activated,
            Self::Size => SortKey::Size,
            // Core's Group order is by the first tag (`Mod::sub`), untagged mods last.
            Self::Tags => SortKey::Group,
            Self::Dependencies => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Author => "author",
            Self::Version => "version",
            Self::Load => "load",
            Self::Updated => "updated",
            Self::Downloaded => "downloaded",
            Self::Activated => "activated",
            Self::Size => "size",
            Self::Dependencies => "dependencies",
            Self::Tags => "tags",
        }
    }

    /// `order` with every column in it once: columns it leaves out follow in their usual place,
    /// so a settings file from before columns moved, or a damaged one, still has them all.
    pub fn ordered(order: &[ModColumn]) -> Vec<ModColumn> {
        let mut out: Vec<ModColumn> = Vec::new();
        for &c in order.iter().chain(Self::ALL.iter()) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Author => named("Author"),
            Self::Version => named("Version"),
            Self::Load => named("Load time"),
            Self::Updated => named("Updated"),
            Self::Downloaded => named("Date added"),
            Self::Activated => named("Activated"),
            Self::Size => named("Size"),
            Self::Dependencies => named("Dependencies"),
            Self::Tags => named("Tags"),
        }
    }
}

/// A question RimHub asks before acting, which the player can turn off (and on in Settings).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Asked {
    /// Before moving selected mods' folders to the Recycle Bin.
    Recycle,
}

impl Prefs {
    pub fn shows_column(&self, column: ModColumn) -> bool {
        match column.starts_hidden() {
            true => self.added_columns.contains(&column),
            false => !self.hidden_columns.contains(&column),
        }
    }

    pub fn set_column(&mut self, column: ModColumn, on: bool) {
        self.hidden_columns.retain(|&c| c != column);
        self.added_columns.retain(|&c| c != column);
        match (column.starts_hidden(), on) {
            (true, true) => self.added_columns.push(column),
            (false, false) => self.hidden_columns.push(column),
            _ => {}
        }
    }

    /// The optional columns shown, in the order the player put them.
    pub fn shown_columns(&self) -> Vec<ModColumn> {
        ModColumn::ordered(&self.column_order)
            .into_iter()
            .filter(|&c| self.shows_column(c))
            .collect()
    }

    /// What mods not listing `game` do.
    pub fn version_mode(&self, game: &str) -> VersionMode {
        if self.version_warnings_off {
            VersionMode::Never
        } else if self.ignored_version.as_deref() == Some(game) {
            VersionMode::ThisVersion
        } else {
            VersionMode::Warn
        }
    }

    /// Whether the "doesn't list `game`" advisories are hidden.
    pub fn hides_advisories(&self, game: &str) -> bool {
        self.version_mode(game) != VersionMode::Warn
    }

    /// Whether RimHub asks before `what`.
    pub fn asks(&self, what: Asked) -> bool {
        !self.not_asked.contains(&what)
    }

    /// Asks before `what` again, or stops asking; true when that's a change.
    pub fn set_asks(&mut self, what: Asked, on: bool) -> bool {
        if self.asks(what) == on {
            return false;
        }
        if on {
            self.not_asked.retain(|a| *a != what);
        } else {
            self.not_asked.push(what);
        }
        true
    }
}

/// How tall the mod lists' rows are: compact fits the most mods, larger rows are easier to hit.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModRows {
    #[default]
    Compact,
    Comfortable,
    Large,
}

impl ModRows {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Comfortable, Self::Large];

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => named("Compact"),
            Self::Comfortable => named("Comfortable"),
            Self::Large => named("Large"),
        }
    }

    pub fn extra_height(self) -> f32 {
        match self {
            Self::Compact => 0.0,
            Self::Comfortable => 8.0,
            Self::Large => 16.0,
        }
    }
}

/// How the screens are navigated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Nav {
    /// Tabs in the top bar, beside the list selector. Eight screens don't fit there at the
    /// 900px minimum width, so they're the choice, not the default.
    Tabs,
    /// A slim rail of glyphs with labels down the window's left edge, as Linear and VS Code have.
    #[default]
    Rail,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedWorkspace {
    pub hidden_columns: Vec<ModColumn>,
    pub added_columns: Vec<ModColumn>,
}

impl Nav {
    pub const ALL: [Nav; 2] = [Nav::Tabs, Nav::Rail];

    pub fn label(self) -> &'static str {
        match self {
            Nav::Tabs => named("Top tabs"),
            Nav::Rail => named("Left rail"),
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: ThemeName::default(),
            look: LOOK,
            language: None,
            text_scale: 1.0,
            ui_scale: 1.0,
            reduce_motion: false,
            nav: Nav::Rail,
            rail_compact: false,
            startup_page: None,
            simple_workspace: false,
            advanced_workspace: None,
            ignored_version: None,
            check_updates: false,
            databases_off: crate::community::Database::OFF_AT_START.to_vec(),
            ask_after_games: false,
            reports_url: crate::brand::REPORTS_URL.to_owned(),
            replacements_ignored: Vec::new(),
            setup_done: false,
            tour_seen: false,
            folders: Default::default(),
            steam_key_kept: false,
            workshop_watched: Default::default(),
            rimstack_key_checked: false,
            show_mature: false,
            workshop_hide_installed: false,
            workshop_searches: Vec::new(),
            hide_hub_workshop: false,
            hub_workshop_first: false,
            inactive_order: String::new(),
            patch_hints: true,
            mod_rows: ModRows::Compact,
            hidden_columns: Vec::new(),
            column_order: Vec::new(),
            added_columns: Vec::new(),
            column_widths: Default::default(),
            workshop_in_steam: false,
            not_asked: Vec::new(),
            dont_ask: Default::default(),
            mod_checks: false,
            git_releases: false,
            git_releases_workshop: false,
            rimworld_news: false,
            mod_check_minutes: 10,
            launch_directly: None,
            launch_arguments: String::new(),
            version_warnings_off: false,
            logs_kept: crate::launches::KEPT_LOGS,
            logs_wrap_lines: false,
            logs_wrap_trace: false,
            update_beta: false,
            update_hours: 24,
            font: None,
            before_contrast: None,
            hide_filtered: false,
            ffmpeg_path: None,
            video_folder: None,
            assistant: Default::default(),
        }
    }
}

#[derive(Default)]
pub struct Settings {
    pub prefs: Prefs,
    /// The player's `theme.json`, when there is one that reads.
    pub own: Option<Theme>,
    /// Where `prefs` is kept; `None` for this run only (headless runs, `--fresh`, tests).
    pub path: Option<PathBuf>,
    /// Where `theme.json` is looked for; `None` never looks.
    pub own_path: Option<PathBuf>,
    /// The settings file was written before the first run existed (it has no `setup_done`): a
    /// player who already used RimHub, who shouldn't be walked through the setup again.
    pub from_before_setup: bool,
    watching: Option<Receiver<Option<Theme>>>,
    /// Why the last write of `settings.json` failed, until one works: Settings says it.
    pub not_kept: Option<String>,
    written: Written,
    waker: Option<Waker>,
}

/// The writer thread's answer for the newest write: `Some(None)` when it worked.
type Written = std::sync::Arc<std::sync::Mutex<Option<Option<String>>>>;

/// The choices in a `settings.json`, and whether it predates the first run (an object with no
/// `setup_done` key). A file that doesn't read gives the defaults and counts as new.
pub fn parse(json: &str) -> (Prefs, bool) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return (Prefs::default(), false);
    };
    let before = value.is_object() && value.get("setup_done").is_none();
    let old_look = value.is_object() && value.get("look").is_none();
    match serde_json::from_value::<Prefs>(value) {
        Ok(mut prefs) => {
            // Midnight was the default before the redesign: a copy still on it moves to the new
            // default once. Choosing Midnight again is kept, since the file then records `LOOK`.
            if old_look && prefs.theme == ThemeName::Midnight {
                prefs.theme = ThemeName::default();
            }
            prefs.look = LOOK;
            (prefs, before)
        }
        Err(_) => (Prefs::default(), false),
    }
}

impl Settings {
    /// The saved choices and the player's theme, read once at start (before the window opens).
    pub fn load() -> Settings {
        let path = theme::own_path().map(|p| p.with_file_name("settings.json"));
        let (mut prefs, from_before_setup) = path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map_or_else(|| (Prefs::default(), false), |json| parse(&json));
        if prefs.language.is_none() {
            prefs.language = Some(crate::language::system().to_owned());
        }
        let own_path = theme::own_path();
        let own = own_path.as_deref().and_then(theme::read_own);
        Settings {
            prefs,
            own,
            path,
            own_path,
            from_before_setup,
            watching: None,
            ..Settings::default()
        }
    }

    pub fn set_startup_page(&mut self, page: Option<crate::layout::Screen>) -> String {
        self.prefs.startup_page = page;
        self.changed();
        tr!(
            "Startup page: {}",
            page.map_or(tr("Last used"), |p| tr(p.title()))
        )
    }

    pub fn set_nav(&mut self, nav: Nav) -> String {
        self.prefs.nav = nav;
        self.changed();
        tr!("Navigation: {}", tr(nav.label()).to_lowercase())
    }

    /// Hides (or, with `None`, shows again) the version advisories for `version`.
    pub fn set_ignored_version(&mut self, version: Option<String>) {
        self.prefs.ignored_version = version;
        self.changed();
    }

    /// The theme in use: the chosen one, or the default when the player's file has gone.
    pub fn theme(&self) -> Theme {
        // The choice of `Own` is kept while its file is missing, so the theme comes back when the
        // file does; meanwhile the picker should show RimHub Dark as the one in use.
        match (self.prefs.theme, &self.own) {
            (ThemeName::Own, Some(own)) => own.clone(),
            (ThemeName::Own, None) => Theme::built_in(ThemeName::default()),
            (name, _) => Theme::built_in(name),
        }
    }

    /// The themes the picker offers.
    pub fn choices(&self) -> Vec<Theme> {
        ThemeName::BUILT_IN
            .into_iter()
            .map(Theme::built_in)
            .chain(self.own.clone())
            .collect()
    }

    pub fn set_theme(&mut self, name: ThemeName) -> Result<String, String> {
        if name == ThemeName::Own && self.own.is_none() {
            return Err(tr!(
                "There's no theme.json in the {} folder to use",
                crate::brand::FOLDER
            ));
        }
        self.prefs.theme = name;
        self.changed();
        Ok(tr!("Theme: {}", self.theme().label))
    }

    pub fn set_text_scale(&mut self, scale: f32) -> Result<String, String> {
        if !(0.7..=1.5).contains(&scale) {
            return Err(tr("Text size goes from 70% to 150%").into());
        }
        self.prefs.text_scale = scale;
        self.changed();
        Ok(tr!("Text size {}%", (scale * 100.0).round()))
    }

    pub fn set_ui_scale(&mut self, scale: f32) -> Result<String, String> {
        if !(0.75..=2.0).contains(&scale) {
            return Err(tr("Interface size goes from 75% to 200%").into());
        }
        self.prefs.ui_scale = scale;
        self.changed();
        Ok(tr!("Interface size {}%", (scale * 100.0).round()))
    }

    pub fn set_rail_compact(&mut self, on: bool) -> String {
        self.prefs.rail_compact = on;
        self.changed();
        if on {
            tr("Sidebar folded to icons").into()
        } else {
            tr("Sidebar shows its labels").into()
        }
    }

    pub fn set_reduce_motion(&mut self, on: bool) -> String {
        self.prefs.reduce_motion = on;
        self.changed();
        if on {
            tr("Motion reduced: panels and controls no longer animate").into()
        } else {
            tr("Motion as the system has it").into()
        }
    }

    pub(crate) fn changed(&self) {
        if let Some(path) = &self.path {
            save_in_background(
                path.clone(),
                &self.prefs,
                self.written.clone(),
                self.waker.clone(),
            );
        }
    }

    /// Re-reads `theme.json` whenever it changes, off the UI thread, waking the window.
    pub fn watch(&mut self, waker: Waker) {
        self.waker = Some(waker.clone());
        let Some(path) = self.own_path.clone() else {
            return;
        };
        let (tx, rx) = channel();
        let mut seen = stamp(&path);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(1500));
                let now = stamp(&path);
                if now == seen {
                    continue;
                }
                seen = now;
                if tx.send(theme::read_own(&path)).is_err() {
                    return;
                }
                waker();
            }
        });
        self.watching = Some(rx);
    }

    /// Lands an edited `theme.json`; true when the window should redraw.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(answer) = self.written.lock().ok().and_then(|mut w| w.take())
            && answer != self.not_kept
        {
            self.not_kept = answer;
            changed = true;
        }
        let Some(rx) = &self.watching else {
            return changed;
        };
        while let Ok(own) = rx.try_recv() {
            self.own = own;
            changed = true;
        }
        changed
    }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// One writer thread that waits for choices to settle, as `layout::save_in_background` does, so
/// stepping through themes writes the file once.
fn save_in_background(path: PathBuf, prefs: &Prefs, written: Written, waker: Option<Waker>) {
    use std::sync::mpsc::Sender;
    use std::sync::{Mutex, OnceLock};
    type Job = (PathBuf, String, Written, Option<Waker>);
    static WRITER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                while let Ok(newer) = rx.recv_timeout(Duration::from_millis(400)) {
                    latest = newer;
                }
                let (path, json, written, waker) = latest;
                let answer = write(&path, &json).err().map(|e| e.to_string());
                if let Ok(mut written) = written.lock() {
                    *written = Some(answer);
                }
                if let Some(waker) = waker {
                    waker();
                }
            }
        });
        Mutex::new(tx)
    });
    if let Ok(tx) = writer.lock() {
        let json = serde_json::to_string_pretty(prefs).unwrap_or_default();
        let _ = tx.send((path, json, written, waker));
    }
}

fn write(path: &Path, json: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, json)?;
    std::fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_on_the_old_default_theme_moves_once_and_a_later_choice_stays() {
        let (moved, _) = parse(r#"{"theme":"midnight","setup_done":true}"#);
        assert_eq!(moved.theme, ThemeName::RimhubDark);
        let kept = serde_json::to_string(&Prefs {
            theme: ThemeName::Midnight,
            ..moved
        })
        .unwrap();
        assert_eq!(parse(&kept).0.theme, ThemeName::Midnight);
        // Any other choice was deliberate and is left alone.
        let (own, _) = parse(r#"{"theme":"oled","setup_done":true}"#);
        assert_eq!(own.theme, ThemeName::Oled);
    }

    #[test]
    fn prefs_round_trip_and_old_files_fill_in_defaults() {
        let prefs = Prefs {
            theme: ThemeName::Contrast,
            look: LOOK,
            language: Some("de".into()),
            text_scale: 0.75,
            ui_scale: 1.3,
            reduce_motion: true,
            nav: Nav::Rail,
            rail_compact: true,
            startup_page: Some(crate::layout::Screen::Hub),
            simple_workspace: false,
            advanced_workspace: None,
            ignored_version: Some("1.6".into()),
            check_updates: false,
            databases_off: vec![crate::community::Database::WorksOn],
            ask_after_games: true,
            reports_url: "https://reports.example".into(),
            replacements_ignored: vec!["1076950211".into()],
            setup_done: true,
            tour_seen: true,
            folders: crate::first_run::Folders {
                config: Some("D:/RimWorld config".into()),
                ..Default::default()
            },
            steam_key_kept: true,
            workshop_watched: [("3100000002".into(), 123)].into(),
            rimstack_key_checked: true,
            inactive_order: String::new(),
            show_mature: true,
            workshop_hide_installed: true,
            workshop_searches: Vec::new(),
            hide_hub_workshop: true,
            hub_workshop_first: true,
            patch_hints: false,
            mod_rows: ModRows::Large,
            hidden_columns: vec![ModColumn::Version],
            column_order: vec![ModColumn::Version, ModColumn::Author],
            added_columns: vec![ModColumn::Size],
            column_widths: [(ModColumn::Size, 80)].into_iter().collect(),
            workshop_in_steam: true,
            not_asked: vec![Asked::Recycle],
            dont_ask: ["unsubscribe".to_string()].into(),
            mod_checks: true,
            git_releases: true,
            git_releases_workshop: true,
            rimworld_news: true,
            mod_check_minutes: 30,
            launch_directly: Some(true),
            launch_arguments: "-popupwindow".into(),
            version_warnings_off: true,
            logs_kept: 25,
            logs_wrap_lines: true,
            logs_wrap_trace: true,
            update_beta: true,
            update_hours: 6,
            font: Some("Georgia".into()),
            before_contrast: Some(ThemeName::Midnight),
            hide_filtered: true,
            ffmpeg_path: Some("C:/Made/Up/ffmpeg.exe".into()),
            video_folder: Some("C:/Made/Up/Videos".into()),
            assistant: Default::default(),
        };
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(json.contains("\"contrast\""));
        assert_eq!(serde_json::from_str::<Prefs>(&json).unwrap(), prefs);
        let old: Prefs = serde_json::from_str(r#"{"theme":"midnight"}"#).unwrap();
        assert_eq!(old.theme, ThemeName::Midnight);
        assert_eq!(old.text_scale, 1.0);
        assert_eq!(old.startup_page, None);
        assert_eq!(old.nav, Nav::Rail, "settings that never chose get the rail");
        assert!(!old.check_updates, "update checks wait to be turned on");
        assert_eq!((old.logs_kept, old.update_hours), (10, 24));
        assert!(!old.mod_checks, "mod update checks wait to be turned on");
        assert!(
            !old.git_releases && !old.git_releases_workshop && !old.rimworld_news,
            "asking Git hosts waits to be turned on"
        );
        assert_eq!(old.mod_check_minutes, 10);
        assert!(
            old.asks(Asked::Recycle),
            "every question is asked until turned off"
        );
        assert_eq!(
            old.language, None,
            "a file from before languages picks the system's"
        );
    }

    #[test]
    fn settings_from_before_the_first_run_are_told_apart() {
        let (prefs, before) = parse(r#"{"theme":"midnight","nav":"tabs"}"#);
        assert!(
            before,
            "no setup_done: written before the first run existed"
        );
        assert_eq!(prefs.theme, ThemeName::default(), "off the old default");
        assert!(!prefs.setup_done);
        let (_, before) = parse(r#"{"theme":"midnight","setup_done":false}"#);
        assert!(!before, "a setup begun and not finished shows again");
        let (_, before) = parse("not json");
        assert!(!before);
    }

    #[test]
    fn log_wrap_switches_survive_a_restart() {
        use crate::app::{Action, App};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let (tx, rx) = channel();
        let mut first = App::demo();
        first.settings.path = Some(path.clone());
        first.settings.watch(std::sync::Arc::new(move || {
            let _ = tx.send(());
        }));
        first.apply(&Action::LogsWrapLines { on: true }).unwrap();
        first.apply(&Action::LogsWrapTrace { on: true }).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let (prefs, _) = parse(&std::fs::read_to_string(path).unwrap());
        let mut restarted = App::demo();
        restarted.restore_settings(Settings {
            prefs,
            ..Settings::default()
        });
        assert!(restarted.logs.wrap_lines);
        assert!(restarted.logs.wrap_trace);

        let (old, _) = parse("{}");
        assert!(!old.logs_wrap_lines && !old.logs_wrap_trace);
    }

    #[test]
    fn the_players_theme_is_offered_only_when_its_file_reads() {
        let mut s = Settings::default();
        assert!(s.set_theme(ThemeName::Own).is_err());
        assert_eq!(s.choices().len(), ThemeName::BUILT_IN.len());
        s.own = Theme::own(r#"{"name":"Ember"}"#);
        assert!(s.set_theme(ThemeName::Own).is_ok());
        assert_eq!(s.theme().label, "Ember");
        s.own = None;
        assert_eq!(s.theme().name, ThemeName::default(), "falls back");
    }
}

#[cfg(test)]
mod not_kept_tests {
    use super::*;

    #[test]
    fn a_write_that_fails_is_said_until_one_works() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("file"), "").unwrap();
        let why = write(&tmp.path().join("file/settings.json"), "{}").unwrap_err();
        let mut s = Settings::default();
        *s.written.lock().unwrap() = Some(Some(why.to_string()));
        assert!(s.poll());
        assert!(s.not_kept.is_some());
        *s.written.lock().unwrap() = Some(None);
        assert!(s.poll());
        assert_eq!(s.not_kept, None);
    }
}
