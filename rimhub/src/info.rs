//! What Details tells about one mod beyond its row: the preview, the description, the game
//! versions it lists, what it needs and what it loads around, and where it lives. Installed mods
//! get it from `rimstack-core`'s library; made-up mods get made-up facts from here, so the
//! panel can be seen and tested without a game. Opening a folder or a page is an action too: it
//! is queued in `App::opening`, and the window hands it to the system (headless runs never do).

use std::path::PathBuf;

use rimstack_core::rimworld::id;

use crate::app::App;
use crate::model::Side;

/// Something to open outside the app, waiting for the window to hand it to the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opening {
    Folder(PathBuf),
    Page(String),
}

/// A mod another one needs, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need {
    pub name: String,
    /// `None` when it isn't installed.
    pub uid: Option<u32>,
    pub side: Option<Side>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub preview: Option<PathBuf>,
    pub folder: Option<PathBuf>,
    /// The Workshop item id: of a Workshop mod, or of a copy whose folder says where it was
    /// published.
    pub workshop: Option<String>,
    /// The page the mod's author gave in its About.xml (`<url>`), as written.
    pub url: Option<String>,
    pub source: &'static str,
    pub versions: Vec<String>,
    /// As its About.xml says it: BBCode and the game's own tags, read by `markup::blocks`.
    pub description: String,
    pub requires: Vec<Need>,
    pub load_after: Vec<String>,
    pub load_before: Vec<String>,
    pub incompatible: Vec<String>,
    pub size: Option<u64>,
    pub updated: Option<u64>,
}

pub fn workshop_page(item: &str) -> String {
    format!("https://steamcommunity.com/sharedfiles/filedetails/?id={item}")
}

impl App {
    pub fn workshop_url(&self, item: &str) -> String {
        if self.settings.prefs.workshop_in_steam {
            format!("steam://url/CommunityFilePage/{item}")
        } else {
            workshop_page(item)
        }
    }

    /// The preview a row shows, read from the library: no disk access.
    pub fn preview_of(&self, uid: u32) -> Option<PathBuf> {
        let at = self.mods.get(uid)?.installed?;
        self.game.as_ref()?.library.get(at)?.preview.clone()
    }

    pub fn info(&self, uid: u32) -> Option<Info> {
        let m = self.mods.get(uid)?;
        let found = m
            .installed
            .zip(self.game.as_ref())
            .and_then(|(at, game)| Some((game.library.get(at)?, &game.library)));
        let Some((installed, library)) = found else {
            return Some(self.made_up(uid));
        };
        let about = installed.about.as_ref().ok();
        let version = library.game_version.as_str();
        let name_of = |ids: &mut dyn Iterator<Item = &String>| -> Vec<String> {
            ids.map(|i| library.name_of(&id::fold(i)).unwrap_or_else(|| i.clone()))
                .collect()
        };
        let requires = library
            .requirements(installed)
            .into_iter()
            .map(|(name, there)| self.need(name, there))
            .collect();
        let (load_after, load_before, incompatible) = match about {
            Some(a) => (
                name_of(
                    &mut a
                        .load_after
                        .for_version(version)
                        .iter()
                        .chain(&a.force_load_after),
                ),
                name_of(
                    &mut a
                        .load_before
                        .for_version(version)
                        .iter()
                        .chain(&a.force_load_before),
                ),
                name_of(&mut a.incompatible_with.for_version(version).iter()),
            ),
            None => Default::default(),
        };
        Some(Info {
            preview: installed.preview.clone(),
            folder: Some(installed.path.clone()),
            workshop: m
                .workshop
                .then(|| installed.folder.clone())
                .or_else(|| self.published_id(&installed.path)),
            url: about
                .and_then(|a| a.url.clone())
                .filter(|u| !u.trim().is_empty()),
            source: installed.source_label(),
            versions: about
                .map(|a| a.supported_versions.clone())
                .unwrap_or_default(),
            description: about
                .and_then(|a| a.description.clone())
                .unwrap_or_default(),
            requires,
            load_after,
            load_before,
            incompatible,
            size: m.size,
            updated: m.updated,
        })
    }

    /// The Workshop item a mod folder says it was published as (`About/PublishedFileId.txt`),
    /// read once per folder.
    fn published_id(&self, folder: &std::path::Path) -> Option<String> {
        self.published_ids
            .borrow_mut()
            .entry(folder.to_owned())
            .or_insert_with(|| {
                let file = folder.join("About").join("PublishedFileId.txt");
                let text = std::fs::read_to_string(file).ok()?;
                let id = text.trim_start_matches('\u{feff}').trim();
                (!id.is_empty() && id != "0" && id.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| id.to_owned())
            })
            .clone()
    }

    fn need(&self, name: String, installed: bool) -> Need {
        let uid = installed.then(|| self.find(&name)).flatten();
        let side = uid.and_then(|u| self.mods.place(u)).map(|(s, _)| s);
        Need { name, uid, side }
    }

    /// Facts for a made-up mod, the same every run: some need another made-up mod, some a mod
    /// that isn't there, and every third has a long description.
    fn made_up(&self, uid: u32) -> Info {
        let Some(m) = self.mods.get(uid) else {
            return Info::default();
        };
        let other = |by: u32| {
            let at = (uid * by + 7) % (self.mods.list(Side::Inactive).len() as u32 + 1);
            self.mods
                .get(at)
                .filter(|_| at != uid)
                .map(|o| o.name.clone())
        };
        let mut requires: Vec<Need> = other(13)
            .into_iter()
            .map(|name| self.need(name, true))
            .collect();
        if uid.is_multiple_of(5) {
            requires.push(self.need("brrainz.harmony".into(), false));
        }
        let latest: u32 = m
            .latest_game
            .strip_prefix("1.")
            .and_then(|v| v.parse().ok())
            .unwrap_or(5);
        let versions = (latest.saturating_sub(2).max(3)..=latest)
            .map(|v| format!("1.{v}"))
            .collect();
        Info {
            source: rimstack_core::base::translate::named("Made-up"),
            versions,
            description: made_up_description(&m.name, uid),
            requires,
            load_after: other(29).into_iter().collect(),
            load_before: Vec::new(),
            incompatible: Vec::new(),
            // A few made-up mods stand in for Workshop ones, to show what that adds to Details.
            workshop: (uid % 7 == 2).then(|| format!("29{uid:08}")),
            size: Some(u64::from(uid % 97 + 1) * 412_337),
            updated: Some(1_700_000_000 + u64::from(uid) * 86_400 * 3),
            ..Info::default()
        }
    }

    pub fn open_folder(&mut self, uid: u32) -> Result<String, String> {
        let name = self
            .mods
            .get(uid)
            .map_or("", |m| m.name.as_str())
            .to_owned();
        let folder = self
            .info(uid)
            .and_then(|i| i.folder)
            .ok_or_else(|| crate::tr!("{} is made up: it has no folder to open", name))?;
        self.opening.push(Opening::Folder(folder));
        Ok(crate::tr!("Opened {}'s folder", name))
    }

    pub fn open_workshop(&mut self, uid: u32) -> Result<String, String> {
        let name = self
            .mods
            .get(uid)
            .map_or("", |m| m.name.as_str())
            .to_owned();
        let info = self.info(uid).unwrap_or_default();
        let item = match (info.workshop, info.source) {
            (_, "Made-up") => {
                return Err(crate::tr!("{} is made up: it has no Workshop page", name));
            }
            (Some(item), _) if !item.is_empty() => item,
            _ => return Err(crate::tr!("{} isn't from the Steam Workshop", name)),
        };
        self.opening.push(Opening::Page(self.workshop_url(&item)));
        Ok(crate::tr!("Opened {}'s Workshop page", name))
    }
}

fn made_up_description(name: &str, uid: u32) -> String {
    let short = format!(
        "<b>{name}</b> adds a handful of things to your colony. Made up for RimHub's demo: \
         none of it exists."
    );
    if !uid.is_multiple_of(3) {
        return short;
    }
    format!(
        "{short}\n\n[h1]Features[/h1]\n[list]\n[*]Twelve new items, each with its own \
         <color=#ffcc00>research project</color>\n[*]Balanced against the base game and \
         every DLC\n[*]Settings to turn any part of it off\n[/list]\n\n[h2]Compatibility[/h2]\n\
         Safe to add to an existing save. Removing it from a save leaves the items it made \
         behind as rubble. Load it after its libraries; RimHub's sort does that for you.\n\n\
         [quote]If something looks wrong, check the log for red lines that name this mod \
         before reporting it.[/quote]\n\n[h2]Credits[/h2]\nTextures by the community, code by \
         the author. Translations welcome: send them in and they'll be added in the next \
         update. The made-up thread is at \
         https://steamcommunity.com/sharedfiles/filedetails/?id=2000001. This text runs long on purpose, to show how Details scrolls a long \
         description without pushing its buttons out of reach."
    )
}

/// `seconds` since 1970 as a date, `2024-03-09`, without a date library.
pub fn date(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;
    use crate::model::Mods;
    use rimstack_core::mods::demo;

    fn app() -> App {
        App::with(Mods::new(demo::generate(20), demo::generate(60)), "test")
    }

    #[test]
    fn made_up_mods_have_facts_but_no_folder_or_page_to_open() {
        let mut a = app();
        let info = a.info(15).unwrap();
        assert!(info.description.contains("[h1]Features"));
        assert!(info.requires.iter().any(|n| n.uid.is_none()));
        assert!(info.requires.iter().any(|n| n.uid.is_some()));
        assert!(!info.versions.is_empty());
        let name = a.mods.get(15).unwrap().name.clone();
        let folder = a.apply(&Action::OpenFolder { name: name.clone() });
        assert!(folder.unwrap_err().contains("made up"));
        assert!(a.apply(&Action::OpenWorkshop { name }).is_err());
        assert!(a.opening.is_empty(), "nothing is opened for a made-up mod");
    }

    #[test]
    fn opening_an_installed_mod_queues_its_folder_and_page() {
        use rimstack_core::mods::library::Library;
        use rimstack_core::rimworld::paths::{ModRoot, Source};
        let root = std::env::temp_dir().join(format!("rimhub-open-{}", std::process::id()));
        let dir = root.join("2009463077");
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::write(
            dir.join("About").join("About.xml"),
            "<ModMetaData><packageId>test.open</packageId><name>Openable</name>             <description>Hi</description></ModMetaData>",
        )
        .unwrap();
        let roots = [ModRoot {
            path: root.clone(),
            source: Source::Workshop,
        }];
        let found = rimstack_core::mods::library::scan(&roots);
        assert_eq!(found.len(), 1, "the folder reads as a mod");
        let mut library = Library::default();
        library.installed = found;
        let mut m = demo::generate(1).remove(0);
        m.name = "Openable".into();
        m.workshop = true;
        m.installed = library.ids().next().map(|(id, _)| id);
        let mut a = App::with(Mods::new(vec![m], Vec::new()), "test");
        a.game = Some(crate::game::Game::at(dir.join("ModsConfig.xml"), library));
        assert_eq!(a.info(0).unwrap().description, "Hi");
        for action in [
            Action::OpenFolder {
                name: "Openable".into(),
            },
            Action::OpenWorkshop {
                name: "Openable".into(),
            },
        ] {
            a.apply(&action).unwrap();
        }
        assert_eq!(
            a.opening,
            [
                Opening::Folder(dir.clone()),
                Opening::Page(workshop_page("2009463077"))
            ]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn dates_are_read_from_seconds() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_709_942_400), "2024-03-09");
        assert_eq!(date(951_782_400), "2000-02-29");
    }
}

#[cfg(test)]
mod published_tests {
    use crate::app::App;

    #[test]
    fn a_folder_says_which_workshop_item_it_was_published_as() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::demo();
        let with = |name: &str, text: Option<&str>| {
            let folder = dir.path().join(name);
            std::fs::create_dir_all(folder.join("About")).unwrap();
            if let Some(text) = text {
                std::fs::write(folder.join("About").join("PublishedFileId.txt"), text).unwrap();
            }
            app.published_id(&folder)
        };
        assert_eq!(
            with("a", Some("\u{feff}9000000001\r\n")).as_deref(),
            Some("9000000001")
        );
        assert_eq!(with("b", Some("not a number")), None);
        assert_eq!(with("c", Some("0")), None);
        assert_eq!(with("d", None), None);
    }
}
