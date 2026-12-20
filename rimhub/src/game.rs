//! The installed game behind the lists: the library `rimstack-core` read, where
//! `ModsConfig.xml` lives, and the load order last read from or written to it.
//!
//! Saving goes through `modsconfig::write`, the same function RimStack saves with: it keeps
//! `ModsConfig.xml.rimstack-backup` (and a `.rimstack-original` that is never overwritten), writes
//! under another name and moves it into place, and refuses when the file changed outside since it
//! was read. RimHub refuses on its own while RimWorld is running.

use crate::language::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::kept_mods::Kept;
use rimstack_core::base::error::Error;
use rimstack_core::mods::library::{self, Library};
use rimstack_core::rimworld::{modsconfig, paths};
use rimstack_core::sources::maintenance;

pub struct Game {
    pub library: Library,
    pub paths: paths::Paths,
    pub mod_stamp: u64,
    pub home: PathBuf,
    pub game_dir: Option<PathBuf>,
    pub config: PathBuf,
    /// The load order the file held when last read or written: a save is refused unless the
    /// file still holds it.
    pub saved_ids: Vec<String>,
    /// What the last start found was taken for mods that look unchanged: `live` reads them all
    /// behind the window and puts right what differs.
    pub unconfirmed: bool,
    /// Each mod folder's `live::mod_stamps` as they were taken before the library was read.
    pub stamps: HashMap<PathBuf, u64>,
}

/// A save to run off the window's thread.
pub struct Saving {
    pub config: PathBuf,
    pub ids: Vec<String>,
    pub expected: Vec<String>,
    pub game_dir: Option<PathBuf>,
    pub home: PathBuf,
}

/// The folders with the Workshop's filled in from the game's: Steam may create the content folder
/// only when the first mod is installed.
fn workshop_found(found: &paths::Paths) -> paths::Paths {
    let mut found = found.clone();
    if found.workshop.is_none() {
        found.workshop = found.game.as_deref().and_then(|game| {
            game.ancestors()
                .find(|dir| {
                    dir.file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("steamapps"))
                })
                .map(|dir| dir.join("workshop/content").join(paths::APP_ID.to_string()))
        });
    }
    found
}

impl Game {
    pub fn read() -> Result<Game, String> {
        Game::read_with(&paths::Overrides::from_env())
    }

    /// The game found with the folders given (the player's, from the first run) taking the place
    /// of what's detected.
    pub fn read_with(overrides: &paths::Overrides) -> Result<Game, String> {
        let home = paths::home(&paths::from_environment);
        let found = paths::detect(&home, overrides);
        Game::load(home, &found)
    }

    /// `read_with` for a window about to open: mods that look as they did at the last start are
    /// taken from what `kept` says of them.
    pub fn open_with(overrides: &paths::Overrides, kept: &Path) -> Result<Game, String> {
        let home = paths::home(&paths::from_environment);
        let found = paths::detect(&home, overrides);
        Game::open(home, &found, kept)
    }

    pub fn open(home: PathBuf, found: &paths::Paths, file: &Path) -> Result<Game, String> {
        let (kept, stamps) = rayon::join(
            || Kept::read(file, found),
            || crate::live::mod_stamps(&workshop_found(found)),
        );
        let mut game = Game::load_by(home, found, &stamps, |paths| {
            library::load_known(paths, |m| kept.reading(m, &stamps))
        })?;
        game.unconfirmed = !kept.is_empty();
        if kept.is_empty() {
            Kept::of(&game.library, &stamps, &game.paths).write(file);
        }
        Ok(game)
    }

    /// The library read from folders already found. Blocks on the disk.
    pub fn load(home: PathBuf, found: &paths::Paths) -> Result<Game, String> {
        let stamps = crate::live::mod_stamps(&workshop_found(found));
        Game::load_by(home, found, &stamps, library::load)
    }

    /// `read` gives the library; `stamps` are `live::mod_stamps`, taken before it's read.
    pub fn load_by(
        home: PathBuf,
        found: &paths::Paths,
        stamps: &HashMap<PathBuf, u64>,
        read: impl FnOnce(&paths::Paths) -> Result<Library, Error>,
    ) -> Result<Game, String> {
        let found = workshop_found(found);
        let config = found.mods_config().ok_or(tr(
            "RimWorld's settings folder was not found. Set RIMSTACK_CONFIG to it.",
        ))?;
        let mod_stamp = crate::live::mod_stamp(&found, stamps);
        let mut library = read(&found).map_err(|e| e.to_string())?;
        crate::inactive::steam_facts(&mut library, &found);
        let saved_ids = library.active.iter().map(|m| m.id.clone()).collect();
        Ok(Game {
            library,
            game_dir: found.game.clone(),
            paths: found,
            mod_stamp,
            home,
            config,
            saved_ids,
            unconfirmed: false,
            stamps: stamps.clone(),
        })
    }

    /// A game to test saving with, or to stand in for one in a scene: `config` is a
    /// `ModsConfig.xml` somewhere harmless.
    pub fn at(config: PathBuf, library: Library) -> Game {
        let saved_ids = library.active.iter().map(|m| m.id.clone()).collect();
        Game {
            library,
            paths: Default::default(),
            mod_stamp: 0,
            home: PathBuf::new(),
            game_dir: None,
            config,
            saved_ids,
            unconfirmed: false,
            stamps: HashMap::new(),
        }
    }

    /// The game's settings folder, where it writes `Player.log`: `ModsConfig.xml`'s folder's
    /// parent.
    pub fn settings_dir(&self) -> PathBuf {
        let config = self.config.parent().unwrap_or(Path::new(""));
        config.parent().unwrap_or(config).to_path_buf()
    }

    pub fn saving(&self, ids: Vec<String>) -> Saving {
        Saving {
            config: self.config.clone(),
            ids,
            expected: self.saved_ids.clone(),
            game_dir: self.game_dir.clone(),
            home: self.home.clone(),
        }
    }
}

impl Saving {
    /// Blocks on the disk: call it off the window's thread.
    pub fn run(self) -> Result<Vec<String>, String> {
        if let Some(dir) = &self.game_dir
            && maintenance::game_running(dir, &self.home)
        {
            return Err(
                tr("RimWorld is running. Close the game before saving the load order.").into(),
            );
        }
        modsconfig::write(&self.config, &self.ids, &self.expected).map_err(|e| e.to_string())?;
        Ok(self.ids)
    }
}

/// On its first start on a new version the game leaves only its own mods in `ModsConfig.xml`:
/// `saved` (the file's list) holds nothing but official content while the launch before it,
/// `last`, held more (RimStack's `emptied_by_game`).
pub fn emptied_by_game(library: &Library, saved: &[String], last: &[String]) -> bool {
    let official = |m: &rimstack_core::mods::list::Mod| {
        m.installed
            .and_then(|id| library.get(id))
            .is_some_and(|installed| installed.source == paths::Source::Official)
    };
    last.len() > saved.len() && library.arrange(saved).active.iter().all(official)
}

/// The backup `modsconfig::write` keeps beside the file.
pub fn backup_of(config: &Path) -> PathBuf {
    let mut name = config.file_name().unwrap_or_default().to_os_string();
    name.push(".rimstack-backup");
    config.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_mod(root: &Path, folder: &str, id: &str) {
        let about = root.join(folder).join("About");
        std::fs::create_dir_all(&about).unwrap();
        std::fs::write(
            about.join("About.xml"),
            format!("<ModMetaData><name>{folder}</name><packageId>{id}</packageId></ModMetaData>"),
        )
        .unwrap();
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn a_list_the_game_cut_down_to_its_own_content_is_a_reset() {
        let temp = tempfile::tempdir().unwrap();
        let settings = temp.path().join("settings");
        let game = temp.path().join("steamapps/common/RimWorld");
        std::fs::create_dir_all(settings.join("Config")).unwrap();
        write_mod(&game.join("Data"), "Core", "test.core");
        write_mod(&game.join("Mods"), "first", "test.first");
        let found = paths::Paths {
            game: Some(game),
            config: Some(settings),
            ..paths::Paths::default()
        };
        std::fs::write(
            found.mods_config().unwrap(),
            "<ModsConfigData><activeMods><li>test.core</li></activeMods></ModsConfigData>",
        )
        .unwrap();
        let game = Game::load(temp.path().to_owned(), &found).unwrap();
        let before = ids(&["test.core", "test.first"]);
        let emptied = ids(&["test.core"]);
        assert!(emptied_by_game(&game.library, &emptied, &before));
        // A list with a mod of the player's in it was chosen, not reset.
        assert!(!emptied_by_game(&game.library, &before, &before));
        // A launch that had no more in it than the file now has leaves nothing to give back.
        assert!(!emptied_by_game(&game.library, &emptied, &emptied));
        // Nothing but a mod that isn't installed isn't the game's own content either.
        assert!(!emptied_by_game(
            &game.library,
            &ids(&["test.gone"]),
            &before
        ));
        // An empty file is the game's own too.
        assert!(emptied_by_game(&game.library, &[], &before));
    }
}
