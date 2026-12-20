//! What the mods' files held at the last start, so the next one opens on the lists without
//! reading every mod's code, defs, sounds and textures again.
//!
//! Each mod's About is still read every time, so the lists are always the folders' own. A mod
//! whose stamp changed, or that is new, is read whole. A stamp doesn't see every file, so
//! `live` reads everything once more behind the window and takes whatever differs.

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hasher};
use std::path::{Path, PathBuf};

use rimstack_core::mods::library::{Installed, Library, Reading};
use rimstack_core::rimworld::{game, paths::Paths};
use serde::{Deserialize, Serialize};

/// Raised when core comes to read a mod's files differently, so nothing kept from before is taken.
/// 2: UTF-16 files are read, and the newest of a mod's version folders is 1.10 after 1.9.
const READINGS: u32 = 2;
const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// The readings of another RimHub or another game are nothing to go by.
    of: String,
    mods: BTreeMap<PathBuf, (u64, Reading)>,
}

pub fn default_file() -> Option<PathBuf> {
    crate::mod_updates::remote::data_dir().map(|dir| dir.join("mod-readings-v1.json"))
}

fn read_by(paths: &Paths) -> String {
    let mut hash = DefaultHasher::new();
    if let Some(file) = paths.game.as_deref().and_then(game::Game::file) {
        crate::live::mark(&file, &mut hash);
    }
    format!(
        "{READINGS} {} {} {:x}",
        env!("CARGO_PKG_VERSION"),
        paths.game_version.as_deref().unwrap_or_default(),
        hash.finish()
    )
}

impl Kept {
    /// Empty when there is none, or it's of another RimHub or game.
    pub fn read(file: &Path, paths: &Paths) -> Kept {
        let small = std::fs::metadata(file).is_ok_and(|m| m.len() <= MAX_BYTES);
        small
            .then(|| std::fs::read(file).ok())
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Kept>(&bytes).ok())
            .filter(|kept| kept.of == read_by(paths))
            .unwrap_or_default()
    }

    pub fn of(library: &Library, stamps: &HashMap<PathBuf, u64>, paths: &Paths) -> Kept {
        Kept {
            of: read_by(paths),
            ..Kept::in_memory(library, stamps)
        }
    }

    /// `of` for a reading kept only while RimHub runs: a rescan reads only the mods whose stamp
    /// moved. Reads no files.
    pub fn in_memory(library: &Library, stamps: &HashMap<PathBuf, u64>) -> Kept {
        let mods = library.installed.iter().filter_map(|m| {
            let stamp = *stamps.get(&m.path)?;
            Some((m.path.clone(), (stamp, m.reading())))
        });
        Kept {
            of: String::new(),
            mods: mods.collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.mods.is_empty()
    }

    pub fn reading(&self, m: &Installed, stamps: &HashMap<PathBuf, u64>) -> Option<Reading> {
        let (stamp, reading) = self.mods.get(&m.path)?;
        (stamps.get(&m.path) == Some(stamp)).then(|| reading.clone())
    }

    /// Losing it costs only time, so a failed write is no one's concern.
    pub fn write(&self, file: &Path) {
        let _ = rimstack_core::base::atomic_file::write_json(file, self);
    }
}
