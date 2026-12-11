//! The first start's steps, as RimStack has them: what was found (the game, the Workshop and
//! settings folders, the mod list, the programs Downloads uses), community data, what Sort
//! follows, appearance, then Start. Nothing is written to the game; what's chosen is kept as it's
//! chosen, and Start marks the setup done so it never shows again.
//!
//! It shows when a player's window starts with `setup_done` unset (or with `--first-run`); never
//! in headless runs, `--fresh` or `--layout` runs, which don't read the player's settings, unless
//! an action or a scene asks for it (`first_run_show`).
//!
//! Looking for the game reads its whole mod library, so in a window it runs on a thread and
//! `poll` lands it. The game it read waits in `Found` for Start, which puts it in place of the
//! made-up mods a release shows when it found no game. Made-up runs look nowhere: they get
//! made-up folders.

use rimstack_core::base::translate::named;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use rimstack_core::rimworld::paths;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::game::Game;
use crate::language::tr;
use crate::model::Side;
use crate::tr;

/// Each step's name and what it means, as RimStack words them.
pub const STEPS: [(&str, &str); 5] = [
    (
        named("Found"),
        named("Found automatically; choose a folder if one is wrong or missing"),
    ),
    (
        named("Community data"),
        named("Downloaded on Start, and again only when you ask"),
    ),
    (
        named("Sorting"),
        named("What Sort follows besides each mod's own rules"),
    ),
    (
        named("Appearance"),
        named("Changeable in Settings at any time"),
    ),
    (
        named("Start"),
        named("Nothing is written to the game before Save"),
    ),
];

/// A folder the game is found by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Folder {
    /// The game's own folder, with `Data/` and `Mods/`.
    Game,
    /// Steam's Workshop items for RimWorld (`workshop/content/294100`).
    Workshop,
    /// The folder holding `Config/` and `Saves/`, where the game writes its log.
    Config,
}

impl Folder {
    pub const ALL: [Folder; 3] = [Folder::Game, Folder::Workshop, Folder::Config];

    pub fn key(self) -> &'static str {
        match self {
            Folder::Game => "game",
            Folder::Workshop => "workshop",
            Folder::Config => "config",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Folder::Game => "RimWorld",
            Folder::Workshop => named("Workshop mods"),
            Folder::Config => named("Config and saves"),
        }
    }
}

/// The folders the player chose, kept in `settings.json`; each takes the place of the one found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folders {
    pub game: Option<String>,
    pub workshop: Option<String>,
    pub config: Option<String>,
}

impl Folders {
    pub fn get(&self, folder: Folder) -> Option<&String> {
        match folder {
            Folder::Game => self.game.as_ref(),
            Folder::Workshop => self.workshop.as_ref(),
            Folder::Config => self.config.as_ref(),
        }
    }

    fn set(&mut self, folder: Folder, path: Option<String>) {
        let slot = match folder {
            Folder::Game => &mut self.game,
            Folder::Workshop => &mut self.workshop,
            Folder::Config => &mut self.config,
        };
        *slot = path;
    }

    /// The player's folders, then the `RIMSTACK_*` variables, then what's detected.
    pub fn overrides(&self) -> paths::Overrides {
        let env = paths::Overrides::from_env();
        let chosen = |p: Option<&String>| p.map(PathBuf::from);
        paths::Overrides {
            game: chosen(self.game.as_ref()).or(env.game),
            workshop: chosen(self.workshop.as_ref()).or(env.workshop),
            config: chosen(self.config.as_ref()).or(env.config),
        }
    }
}

/// What looking found.
pub struct Found {
    pub game: Option<PathBuf>,
    pub version: Option<String>,
    pub workshop: Option<PathBuf>,
    pub config: Option<PathBuf>,
    /// Active and inactive mods, or why they couldn't be read.
    pub mods: Result<(usize, usize), String>,
    /// Git's version, `None` where it can't be run.
    pub git: Option<String>,
    pub steamcmd: bool,
    /// The game read, for Start to put in place; `None` made up or not found.
    read: Option<Game>,
}

impl Found {
    pub fn folder(&self, folder: Folder) -> Option<&PathBuf> {
        match folder {
            Folder::Game => self.game.as_ref(),
            Folder::Workshop => self.workshop.as_ref(),
            Folder::Config => self.config.as_ref(),
        }
    }
}

/// Where to look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// The real disk (a release window that wants the installed game).
    Real,
    /// Made-up folders; with `missing`, none is found until the player chooses one.
    MadeUp { missing: bool },
}

pub struct FirstRun {
    /// The step on show, 0-based.
    pub step: usize,
    pub found: Option<Found>,
    look: Look,
    looking: Option<Receiver<Found>>,
}

impl FirstRun {
    pub fn is_looking(&self) -> bool {
        self.looking.is_some()
    }

    /// Whether the run was asked to read the installed game.
    pub fn is_real(&self) -> bool {
        self.look == Look::Real
    }
}

/// Shows the steps at `step`, looking in the real folders when `real`.
pub fn begin(s: &mut App, step: usize, real: bool) {
    let look = match real {
        true => Look::Real,
        false => Look::MadeUp { missing: false },
    };
    s.first_run = Some(FirstRun {
        step: step.min(STEPS.len() - 1),
        found: None,
        look,
        looking: None,
    });
    // A real look waits for the window's waker (`look_soon` from `setup`); made-up is instant.
    if !real {
        look_again(s);
    }
}

/// The steps with no game found, for the scene and tests.
pub fn begin_missing(s: &mut App, step: usize) {
    s.settings.prefs.folders = Folders::default();
    begin(s, step, false);
    if let Some(f) = &mut s.first_run {
        f.look = Look::MadeUp { missing: true };
    }
    look_again(s);
}

/// Starts the first look from the window's `setup`, which has the waker.
pub fn look_soon(s: &mut App) {
    if s.first_run.as_ref().is_some_and(|f| f.found.is_none()) {
        look_again(s);
    }
}

/// Looks for the game with the folders chosen: on a thread when there's a window, in place
/// otherwise.
fn look_again(s: &mut App) {
    let folders = s.settings.prefs.folders.clone();
    let counts = (
        s.mods.list(Side::Active).len(),
        s.mods.list(Side::Inactive).len(),
    );
    let waker = s.waker.clone();
    let Some(f) = &mut s.first_run else {
        return;
    };
    match f.look {
        Look::MadeUp { missing } => f.found = Some(made_up(&folders, missing, counts)),
        Look::Real => {
            let overrides = folders.overrides();
            match waker {
                Some(waker) => {
                    let (tx, rx) = channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(look(&overrides));
                        waker();
                    });
                    f.looking = Some(rx);
                }
                None => f.found = Some(look(&overrides)),
            }
        }
    }
}

/// Blocks on the disk and runs Git: call it off the window's thread.
fn look(overrides: &paths::Overrides) -> Found {
    let home = paths::home(&paths::from_environment);
    let found = paths::detect(&home, overrides);
    let read = Game::load(home, &found);
    let mods = read
        .as_ref()
        .map(|g| (g.library.active.len(), g.library.inactive.len()))
        .map_err(Clone::clone);
    let own = crate::downloads::own_folder();
    Found {
        version: found.full_game_version.clone(),
        game: found.game.clone(),
        workshop: found.workshop.clone(),
        config: found.config.clone(),
        mods,
        git: rimstack_core::sources::git::installed(),
        steamcmd: own
            .as_deref()
            .and_then(rimstack_core::sources::redownload::steamcmd)
            .is_some(),
        read: read.ok(),
    }
}

/// Made-up folders (a chosen one is taken as found), so nothing on the disk is touched.
fn made_up(folders: &Folders, missing: bool, (active, inactive): (usize, usize)) -> Found {
    let at = |folder: Folder, path: &str| {
        folders
            .get(folder)
            .map(PathBuf::from)
            .or_else(|| (!missing).then(|| PathBuf::from(path)))
    };
    let config = at(
        Folder::Config,
        "C:/Users/Player/AppData/LocalLow/Ludeon Studios/RimWorld by Ludeon Studios",
    );
    let game = at(Folder::Game, "D:/Games/RimWorld");
    Found {
        version: game.as_ref().map(|_| "1.6.4871 rev600".into()),
        game,
        workshop: at(
            Folder::Workshop,
            "D:/Steam/steamapps/workshop/content/294100",
        ),
        mods: match &config {
            Some(_) => Ok((active, inactive)),
            None => Err(crate::language::tr(
                "RimWorld's settings folder was not found. Choose Config and saves above.",
            )
            .into()),
        },
        config,
        git: Some("2.47.1".into()),
        steamcmd: false,
        read: None,
    }
}

/// Lands a finished look; true when something changed.
pub fn poll(s: &mut App) -> bool {
    let Some(f) = &mut s.first_run else {
        return false;
    };
    let Some(rx) = &f.looking else {
        return false;
    };
    match rx.try_recv() {
        Ok(found) => {
            f.looking = None;
            f.found = Some(found);
            true
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => false,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            f.looking = None;
            true
        }
    }
}

pub fn show(s: &mut App, step: Option<usize>) -> String {
    match &mut s.first_run {
        Some(f) => f.step = step.unwrap_or(f.step).min(STEPS.len() - 1),
        None => {
            let real = s.game.is_some() || s.wants_game;
            begin(s, step.unwrap_or(0), real);
            if real {
                look_again(s);
            }
        }
    }
    let at = s.first_run.as_ref().map_or(0, |f| f.step);
    tr!(
        "Setup, step {} of {}: {}",
        at + 1,
        STEPS.len(),
        tr(STEPS[at].0)
    )
}

pub fn step(s: &mut App, step: usize) -> Result<String, String> {
    let f = s.first_run.as_mut().ok_or(tr("The setup isn't showing"))?;
    if step >= STEPS.len() {
        return Err(tr!("The setup has steps 0 to {}", STEPS.len() - 1));
    }
    f.step = step;
    Ok(tr!(
        "Setup, step {} of {}: {}",
        step + 1,
        STEPS.len(),
        tr(STEPS[step].0)
    ))
}

/// Takes `path` for `folder` (`None`: back to the one found) and looks again.
pub fn folder(s: &mut App, folder: Folder, path: Option<String>) -> Result<String, String> {
    if s.first_run.is_none() {
        return Err(tr("The setup isn't showing").into());
    }
    let path = path.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    s.settings.prefs.folders.set(folder, path.clone());
    s.settings.changed();
    look_again(s);
    Ok(match path {
        Some(path) => tr!("{}: {}", tr(folder.title()), path),
        None => tr!("{}: found automatically", tr(folder.title())),
    })
}

/// Ends the setup: kept as done, the game it found put in place, and the community data
/// fetched when any database is on.
pub fn start(s: &mut App) -> Result<String, String> {
    let f = s.first_run.as_ref().ok_or(tr("The setup isn't showing"))?;
    // Its answer would be about folders that have since changed.
    if f.is_looking() {
        return Err(tr("Still looking for the game: Start when it's found").into());
    }
    let swaps = f.found.as_ref().is_some_and(|found| found.read.is_some());
    if swaps {
        // Putting another game in place drops what's on show: never mid-save or mid-hunt, and
        // never over edits the player hasn't saved.
        if s.is_saving() {
            return Err(tr("Wait for the save to finish, then Start").into());
        }
        if s.hunt.is_some() {
            return Err(tr("A mod hunt is under way: end it first (its view, Stop)").into());
        }
        if s.mods.changes() > 0 && s.game.is_some() {
            return Err(tr("Save or revert the load order's changes first").into());
        }
    }
    let mut f = s.first_run.take().ok_or(tr("The setup isn't showing"))?;
    let real = f.is_real();
    s.show(crate::layout::Screen::Mods);
    let read = f.found.as_mut().and_then(|found| found.read.take());
    let mut said = tr("Setup done").to_string();
    if let Some(game) = read {
        // A different config or game folder, or a different set of installed mods (a Workshop
        // folder chosen), means a different library.
        let other = s.game.as_ref().is_none_or(|g| {
            g.config != game.config
                || g.game_dir != game.game_dir
                || g.library.installed.len() != game.library.installed.len()
        });
        if other {
            said = adopt(s, game);
        }
    } else if real && s.game.is_none() {
        said = tr("Setup done. RimWorld wasn't found, so these are made-up mods: choose its folders in Setup (Ctrl+K, then Setup)").into();
    }
    // Kept as done only for a real game: a debug window's made-up setup mustn't hide the setup
    // from the release build that shares the settings file.
    if s.game.is_some() {
        s.settings.prefs.setup_done = true;
        s.settings.changed();
    }
    // As RimStack does on Start: the community data, when it's wanted and missing.
    let wanted = s.settings.prefs.databases_off.len() < crate::community::Database::ALL.len();
    if s.game.is_some() && wanted && !s.community.is_fetching() {
        let _ = crate::community::run(s, &crate::app::Action::CommunityFetch);
    }
    // The tour of the window follows, once, in a player's window.
    crate::tour::start_after_setup(s);
    Ok(said)
}

/// A player whose settings predate the first run, and whose game was found, has set RimHub up
/// already: the setup is kept as done rather than shown once to someone who doesn't need it.
/// True when it marked the setup done.
pub fn settle_old_settings(s: &mut App) -> bool {
    let settings = &mut s.settings;
    if !settings.from_before_setup || settings.prefs.setup_done || s.game.is_none() {
        return false;
    }
    settings.from_before_setup = false;
    settings.prefs.setup_done = true;
    settings.changed();
    true
}

/// Puts the game the setup read in place of the mods on show.
fn adopt(s: &mut App, game: Game) -> String {
    let library = &game.library;
    let said = tr!(
        "Setup done: {} active, {} inactive mods read",
        library.active.len(),
        library.inactive.len()
    );
    let mut mods = crate::model::Mods::new(library.active.clone(), library.inactive.clone());
    mods.set_game(&library.game_version);
    s.selected = mods.list(Side::Active).first().copied();
    s.mods = mods;
    s.live = Default::default();
    s.game = Some(game);
    s.source = said.clone().into();
    s.demo_deps = false;
    s.sort = None;
    s.community = Default::default();
    // Everything that holds the old mods' uids starts over: they mean other mods now.
    s.hunt = None;
    s.textures = Default::default();
    s.find = Default::default();
    s.saves = Default::default();
    s.stats = Default::default();
    s.copies = Default::default();
    s.skipped.clear();
    s.setup_before = None;
    let headless = s.waker.is_none();
    crate::agent::attach_player_files(s, headless);
    if let Some(waker) = s.waker.clone() {
        // The writers the window's `setup` started belonged to what was just replaced.
        s.hunt_keeper.run_in_background(waker.clone());
        s.find.keep_recent_in_background();
        s.lists.read(Some(&waker));
        s.history.read(Some(&waker));
        s.hub.read(Some(&waker));
        let version = s.mods.current_game();
        s.community
            .read(&version, s.mods.installed_keys(), Some(&waker));
    }
    said
}

/// The setup in `--describe`: `null` when it isn't showing.
pub fn describe(s: &App) -> serde_json::Value {
    let Some(f) = &s.first_run else {
        return serde_json::Value::Null;
    };
    let shown = |p: Option<&PathBuf>| p.map(|p| p.display().to_string());
    let found = f.found.as_ref().map(|found| {
        serde_json::json!({
            "game": shown(found.game.as_ref()), "version": found.version,
            "workshop": shown(found.workshop.as_ref()), "config": shown(found.config.as_ref()),
            "mods": found.mods.as_ref().map(|(a, i)| serde_json::json!({"active": a, "inactive": i})).map_err(Clone::clone).ok(),
            "git": found.git, "steamcmd": found.steamcmd,
        })
    });
    serde_json::json!({
        "step": f.step, "steps": STEPS.map(|(name, _)| name), "looking": f.is_looking(),
        "found": found, "chosen": s.settings.prefs.folders,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;

    #[test]
    fn the_steps_go_forward_and_start_ends_them_for_good() {
        let mut a = App::demo();
        assert!(
            a.first_run.is_none(),
            "a made-up run doesn't start in the setup"
        );
        assert!(a.apply(&Action::FirstRunStep { step: 1 }).is_err());
        a.apply(&Action::FirstRunShow { step: None }).unwrap();
        let f = a.first_run.as_ref().unwrap();
        assert_eq!(f.step, 0);
        let found = f.found.as_ref().unwrap();
        assert!(found.game.is_some() && found.config.is_some());
        assert_eq!(
            found.mods,
            Ok((
                a.mods.list(Side::Active).len(),
                a.mods.list(Side::Inactive).len()
            ))
        );
        a.apply(&Action::FirstRunStep { step: 3 }).unwrap();
        assert_eq!(a.first_run.as_ref().unwrap().step, 3);
        assert!(a.apply(&Action::FirstRunStep { step: 5 }).is_err());
        assert!(!a.settings.prefs.setup_done);
        a.apply(&Action::FirstRunStart).unwrap();
        assert!(a.first_run.is_none());
        assert!(
            !a.settings.prefs.setup_done,
            "made-up mods never mark the real settings' setup as done"
        );
        assert!(a.apply(&Action::FirstRunStart).is_err());
    }

    #[test]
    fn a_folder_chosen_is_found_and_kept_and_can_go_back_to_automatic() {
        let mut a = App::demo();
        begin_missing(&mut a, 0);
        let found = a.first_run.as_ref().unwrap().found.as_ref().unwrap();
        assert!(found.game.is_none() && found.config.is_none());
        assert!(found.mods.is_err());
        a.apply(&Action::FirstRunFolder {
            folder: Folder::Config,
            path: Some("E:/Elsewhere/RimWorld".into()),
        })
        .unwrap();
        let found = a.first_run.as_ref().unwrap().found.as_ref().unwrap();
        assert_eq!(found.config, Some(PathBuf::from("E:/Elsewhere/RimWorld")));
        assert!(found.mods.is_ok() && found.game.is_none());
        assert_eq!(
            a.settings.prefs.folders.config.as_deref(),
            Some("E:/Elsewhere/RimWorld")
        );
        a.apply(&Action::FirstRunFolder {
            folder: Folder::Config,
            path: None,
        })
        .unwrap();
        assert_eq!(a.settings.prefs.folders.config, None);
    }

    #[test]
    fn settings_from_before_the_setup_skip_it_once_a_game_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = App::demo();
        a.settings.from_before_setup = true;
        assert!(!settle_old_settings(&mut a), "made-up mods: no game found");
        assert!(!a.settings.prefs.setup_done);
        let library = rimstack_core::mods::library::Library::default();
        a.game = Some(Game::at(dir.path().join("ModsConfig.xml"), library));
        assert!(settle_old_settings(&mut a));
        assert!(a.settings.prefs.setup_done);
        // A new player's settings (or one that has `setup_done`) are left alone.
        let mut b = App::demo();
        b.game = a.game.take();
        assert!(!settle_old_settings(&mut b));
        assert!(!b.settings.prefs.setup_done);
    }

    #[test]
    fn chosen_folders_come_before_the_environment() {
        let folders = Folders {
            game: Some("G:/RimWorld".into()),
            ..Default::default()
        };
        assert_eq!(folders.overrides().game, Some(PathBuf::from("G:/RimWorld")));
    }
}
