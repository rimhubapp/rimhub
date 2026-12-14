use super::compared::{Comparison, Held, Pair, Shared, Side};
use crate::App;
use rayon::prelude::*;
use rimstack_core::base::atomic_file;
use rimstack_core::base::error::Error;
use rimstack_core::mods::library::{Installed, Library, ModId};
use rimstack_core::mods::{conflicts, hidden};
use rimstack_core::rimworld::gametextures::{self, Packed};
use rimstack_core::rimworld::paths::Source;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const UNPACKED: &str = "game-texture-";

impl App {
    /// The game itself, to compare a mod's textures with.
    pub fn game_itself(&self) -> Option<ModId> {
        let loaded = self.library();
        let (library, _) = loaded.as_ref().as_ref().ok()?;
        let found = library.ids().find(|(_, m)| is_the_game(m))?;
        Some(found.0)
    }

    fn game_textures(&self) -> BTreeMap<String, Packed> {
        let game = self.paths().game.clone();
        game.map(|game| gametextures::packed(&game))
            .unwrap_or_default()
    }

    /// How many of the game's own textures a mod has its own version of, those set aside too.
    pub fn game_textures_replaced(&self, id: ModId) -> usize {
        let loaded = self.library();
        let Ok((library, _)) = &*loaded else {
            return 0;
        };
        if library.get(id).is_none_or(|m| m.source == Source::Official) {
            return 0;
        }
        let own = conflicts::files_with_hidden(&self.loaded_folders(library, id));
        if own.is_empty() {
            return 0;
        }
        let game = self.game_textures();
        own.keys().filter(|name| game.contains_key(*name)).count()
    }

    pub(super) fn compare_with_game(
        &self,
        library: &Library,
        game: ModId,
        id: ModId,
    ) -> Option<Comparison> {
        let m = library.get(id)?;
        let own = conflicts::files_with_hidden(&self.loaded_folders(library, id));
        let mut packed = self.game_textures();
        let cache = self.data_dir().join("cache");
        let both = own.into_iter().filter_map(|(name, own)| {
            let packed = packed.remove(&name)?;
            Some(Pair {
                name,
                earlier: held_packed(&cache, &packed),
                later: Held::of(own),
                later_name: m.display_name().to_string(),
                others: Vec::new(),
                packed: Some(packed),
            })
        });
        let later = Side {
            id,
            name: m.display_name().to_string(),
            folder: m.path.clone(),
        };
        Some(Comparison::of(the_game(library, game), Some(later), both))
    }

    /// Every texture of the game an active mod replaces, beside the version the game shows:
    /// the last loaded that is not set aside, or the last of all once every one is.
    pub fn compare_every_mod_with_game(&self) -> Option<Comparison> {
        let game = self.game_itself()?;
        let loaded = self.library();
        let (library, _) = loaded.as_ref().as_ref().ok()?;
        let active = self.active_keys(library);
        let arranged = library.arrange(self.session().current());
        let mods: Vec<&Installed> = arranged
            .active
            .iter()
            .filter_map(|m| library.get(m.installed?))
            .filter(|m| m.source != Source::Official)
            .collect();
        let packed = self.game_textures();
        let found: Vec<_> = mods
            .par_iter()
            .map(|m| {
                let folders = self.folders_read(library, &m.path, &active);
                let mut own = conflicts::files_with_hidden(&folders);
                own.retain(|name, _| packed.contains_key(name));
                own
            })
            .collect();
        let mut versions = BTreeMap::<String, Vec<(&Installed, (PathBuf, bool))>>::new();
        for (m, own) in mods.into_iter().zip(found) {
            for (name, held) in own {
                versions.entry(name).or_default().push((m, held));
            }
        }
        let cache = self.data_dir().join("cache");
        let both = versions.into_iter().filter_map(|(name, mut versions)| {
            let packed = packed.get(&name)?.clone();
            let used = versions.iter().rposition(|(_, (_, hidden))| !hidden);
            let (m, held) = versions.remove(used.unwrap_or(versions.len() - 1));
            let others = versions.into_iter().filter(|(_, (_, hidden))| !hidden);
            Some(Pair {
                name,
                earlier: held_packed(&cache, &packed),
                later: Held::of(held),
                later_name: m.display_name().to_string(),
                others: others.map(|(_, (file, _))| file).collect(),
                packed: Some(packed),
            })
        });
        Some(Comparison::of(the_game(library, game), None, both))
    }

    /// Where a side is in the game's own pack, writes its picture where it is shown from.
    pub fn unpack(&self, shared: &Shared) -> Result<(), Error> {
        let Some(packed) = &shared.packed else {
            return Ok(());
        };
        let file = Path::new(&shared.earlier_shown);
        if file.is_file() {
            return Ok(());
        }
        let mut png = std::io::Cursor::new(Vec::new());
        gametextures::picture(packed)?
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| Error::format(format!("{}: {e}", packed.entry.name)))?;
        atomic_file::write(file, png.into_inner())
    }

    /// The picture of one side, as a file other programs can open: they know a picture by its
    /// extension, which one set aside has lost.
    pub fn picture_to_open(&self, shared: &Shared, earlier: bool) -> Result<PathBuf, Error> {
        let Some(file) = shared.on_disk(earlier).map(Path::new) else {
            self.unpack(shared)?;
            return Ok(PathBuf::from(&shared.earlier_shown));
        };
        let Some(original) = hidden::original_of(file) else {
            return Ok(file.to_path_buf());
        };
        let bytes = std::fs::read(file).map_err(|e| Error::file(file, e))?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (file, &bytes).hash(&mut hasher);
        let extension = original.extension().unwrap_or_default().to_string_lossy();
        let name = format!("{UNPACKED}{:016x}.{extension}", hasher.finish());
        let copy = self.data_dir().join("cache").join(name);
        atomic_file::write(&copy, bytes)?;
        Ok(copy)
    }

    /// The pictures an earlier comparison unpacked.
    pub fn forget_unpacked(&self) {
        self.forget_cached(UNPACKED);
    }
}

fn the_game(library: &Library, id: ModId) -> Side {
    Side {
        id,
        name: "RimWorld".into(),
        folder: library.get(id).map(|m| m.path.clone()).unwrap_or_default(),
    }
}

fn held_packed(cache: &Path, packed: &Packed) -> Held {
    Held {
        file: PathBuf::new(),
        hidden: false,
        shown: unpacked_file(cache, packed).to_string_lossy().into_owned(),
        bytes: packed.entry.length,
    }
}

pub(super) fn is_the_game(m: &Installed) -> bool {
    m.source == Source::Official && m.key().is_some_and(|key| key == "ludeon.rimworld")
}

/// Another name once the pack is written again, as an update of the game does.
fn unpacked_file(cache: &Path, packed: &Packed) -> PathBuf {
    let written = std::fs::metadata(&packed.pack).and_then(|m| m.modified());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&packed.pack, &packed.entry.name, written.ok()).hash(&mut hasher);
    cache.join(format!("{UNPACKED}{:016x}.png", hasher.finish()))
}

/// A zip holding the files as they are.
#[cfg(test)]
pub(crate) fn pack(at: &Path, files: &[(&str, &[u8])]) {
    let (mut bytes, mut listed) = (Vec::new(), Vec::new());
    for (name, held) in files {
        let start = bytes.len() as u32;
        let length = (held.len() as u32).to_le_bytes();
        let named = (name.len() as u16).to_le_bytes();
        bytes.extend(0x0403_4b50u32.to_le_bytes());
        bytes.extend([0u8; 14]);
        bytes.extend([&length[..], &length, &named, &[0; 2]].concat());
        bytes.extend(name.as_bytes());
        bytes.extend(*held);
        listed.extend(0x0201_4b50u32.to_le_bytes());
        listed.extend([0u8; 16]);
        listed.extend([&length[..], &length, &named, &[0; 12]].concat());
        listed.extend(start.to_le_bytes());
        listed.extend(name.as_bytes());
    }
    let start = bytes.len() as u32;
    bytes.extend(&listed);
    bytes.extend(0x0605_4b50u32.to_le_bytes());
    bytes.extend([0u8; 8]);
    bytes.extend((listed.len() as u32).to_le_bytes());
    bytes.extend(start.to_le_bytes());
    bytes.extend([0u8; 2]);
    std::fs::write(at, bytes).unwrap();
}

/// A texture of one colour as the game packs it.
#[cfg(test)]
pub(crate) fn packed_square(side: u32, colour: [u8; 4]) -> Vec<u8> {
    let mut dds = vec![0u8; 148];
    dds[..4].copy_from_slice(b"DDS ");
    dds[12..16].copy_from_slice(&side.to_le_bytes());
    dds[16..20].copy_from_slice(&side.to_le_bytes());
    dds[84..88].copy_from_slice(b"DX10");
    dds[128] = 28;
    dds.extend(colour.repeat((side * side) as usize));
    dds
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::tests::installed;

    #[test]
    fn a_mod_s_textures_are_compared_with_the_game_s_and_can_be_set_aside() {
        let (tmp, app) = installed();
        let game = tmp.path().join("game");
        let textures = game.join("Mods/roads/Textures/Things");
        std::fs::create_dir_all(&textures).unwrap();
        for (name, shade) in [("Wall", 200), ("Road", 10)] {
            image::RgbaImage::from_pixel(4, 4, image::Rgba([shade, 90, 40, 255]))
                .save(textures.join(format!("{name}.png")))
                .unwrap();
        }
        let wall = packed_square(4, [196, 90, 40, 255]);
        pack(
            &game.join("Assets.zip"),
            &[("Resources/Textures/Things/Wall.psd.dds", &wall)],
        );
        app.rescan();
        let roads = {
            let loaded = app.library();
            let (library, _) = loaded.as_ref().as_ref().unwrap();
            library.ids().find(|(_, m)| m.folder == "roads").unwrap().0
        };
        let core = app.game_itself().unwrap();
        assert_eq!(app.game_textures_replaced(roads), 1);
        assert_eq!(app.game_textures_replaced(core), 0);

        let compared = app.compare_textures(core, roads).unwrap();
        assert_eq!((compared.total, compared.kept_earlier), (1, 0));
        assert_eq!(compared.earlier.name, "RimWorld");
        let wall = &compared.textures[0];
        assert_eq!(wall.name, "things/wall");
        assert!(!Path::new(&wall.earlier_shown).exists());
        app.unpack(wall).unwrap();
        let shown = image::open(&wall.earlier_shown).unwrap().to_rgba8();
        assert_eq!(shown.get_pixel(0, 0).0, [196, 90, 40, 255]);
        let difference = app.texture_difference(wall).unwrap();
        assert_eq!(
            difference.differing, 0,
            "within what the game's compression changes"
        );

        app.keep_textures(&[wall], true).unwrap();
        assert!(!textures.join("Wall.png").exists());
        let again = app.compare_textures(core, roads).unwrap();
        assert_eq!((again.total, again.kept_earlier), (1, 1));
        let aside = &again.textures[0];
        let opened = app.picture_to_open(aside, false).unwrap();
        assert_ne!(opened, Path::new(&aside.later_shown));
        assert!(image::open(&opened).is_ok(), "its extension is back");
        let of_game = app.picture_to_open(aside, true).unwrap();
        assert_eq!(of_game, Path::new(&aside.earlier_shown));
        app.keep_textures(&[aside], false).unwrap();
        assert!(textures.join("Wall.png").is_file());
        app.forget_unpacked();
        assert!(!Path::new(&wall.earlier_shown).exists() && !opened.exists());
        let used = app.picture_to_open(wall, false).unwrap();
        assert_eq!(used, textures.join("Wall.png"));
    }
}
