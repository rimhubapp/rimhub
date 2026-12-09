//! The installed game behind the lists: the library `rimstack-core` read, where
//! `ModsConfig.xml` lives, and the load order last read from or written to it.
//!
//! Saving goes through `modsconfig::write`, the same function RimStack saves with: it keeps
//! `ModsConfig.xml.rimstack-backup` (and a `.rimstack-original` that is never overwritten), writes
//! under another name and moves it into place, and refuses when the file changed outside since it
//! was read. RimHub refuses on its own while RimWorld is running.

use crate::language::tr;
use std::path::{Path, PathBuf};

use rimstack_core::mods::library::Library;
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
}

/// A save to run off the window's thread.
pub struct Saving {
    pub config: PathBuf,
    pub ids: Vec<String>,
    pub expected: Vec<String>,
    pub game_dir: Option<PathBuf>,
    pub home: PathBuf,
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

    /// The library read from folders already found. Blocks on the disk.
    pub fn load(home: PathBuf, found: &paths::Paths) -> Result<Game, String> {
        let mut found = found.clone();
        if found.workshop.is_none() {
            // Steam may create the content folder only when the first mod is installed.
            found.workshop = found.game.as_deref().and_then(|game| {
                game.ancestors()
                    .find(|dir| {
                        dir.file_name()
                            .is_some_and(|name| name.eq_ignore_ascii_case("steamapps"))
                    })
                    .map(|dir| dir.join("workshop/content").join(paths::APP_ID))
            });
        }
        let config = found.mods_config().ok_or(tr(
            "RimWorld's settings folder was not found. Set RIMSTACK_CONFIG to it.",
        ))?;
        let mod_stamp = crate::live::mod_stamp(&found);
        let mut library = rimstack_core::mods::library::load(&found).map_err(|e| e.to_string())?;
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
        })
    }

    /// A game to test saving with: `config` is a `ModsConfig.xml` somewhere harmless.
    #[cfg(test)]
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

/// The backup `modsconfig::write` keeps beside the file.
pub fn backup_of(config: &Path) -> PathBuf {
    let mut name = config.file_name().unwrap_or_default().to_os_string();
    name.push(".rimstack-backup");
    config.with_file_name(name)
}
