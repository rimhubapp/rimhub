use super::App;
use rimstack_core::base::error::{Error, Result};
use rimstack_core::base::locks::Held;
use rimstack_core::base::sentence::Sentence;
use rimstack_core::mods::library::ModId;
use rimstack_core::sources::{git, redownload};
use rimstack_core::{said, say, say_n};
use std::collections::HashSet;
use std::path::PathBuf;

/// How long Steam is given to remove an unsubscribed item's folder before RimStack does.
#[cfg(not(test))]
const UNSUBSCRIBE_GRACE: std::time::Duration = std::time::Duration::from_secs(5);
#[cfg(test)]
const UNSUBSCRIBE_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

pub struct Done {
    pub note: Result<Sentence>,
    pub wrote: bool,
}

impl Done {
    pub(super) fn told(note: Result<Sentence>) -> Self {
        Self { note, wrote: false }
    }

    fn of_a_write(note: Result<Sentence>) -> Self {
        Self {
            wrote: note.is_ok(),
            note,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UnsubscribeTarget {
    path: PathBuf,
    workshop: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamAsk {
    Subscribe,
    Unsubscribe,
    Download,
}

impl SteamAsk {
    fn word(self) -> &'static str {
        match self {
            SteamAsk::Subscribe => "subscribe",
            SteamAsk::Unsubscribe => "unsubscribe",
            SteamAsk::Download => "download",
        }
    }
}

impl App {
    fn mod_folder(&self, id: ModId) -> Result<(PathBuf, String)> {
        let loaded = self.library();
        let (library, _) = loaded.as_ref().as_ref().map_err(Clone::clone)?;
        let m = library.get(id).ok_or_else(|| {
            Error::refused(said!(
                "That mod has moved since it was read; read the folders again"
            ))
        })?;
        Ok((m.path.clone(), m.display_name().to_string()))
    }

    /// Through the program started again: Steam shows the game as running
    /// while its library is in use.
    pub fn ask_steam(&self, what: SteamAsk, ids: &[String]) -> Done {
        self.ask_steam_report(what, ids).0
    }

    fn ask_steam_report(&self, what: SteamAsk, ids: &[String]) -> (Done, HashSet<u64>) {
        let request = format!("--steamworks={}:{}", what.word(), ids.join(","));
        // On Linux through /proc: the path of a program rebuilt or
        // updated while it runs no longer leads to it.
        let own = std::path::Path::new("/proc/self/exe");
        let program = match own.exists() {
            true => Ok(own.to_path_buf()),
            false => std::env::current_exe(),
        };
        let ran = program.and_then(|program| {
            rimstack_core::base::program::run(
                rimstack_core::base::program::command(program).arg(&request),
                rimstack_core::base::program::NETWORK,
            )
        });
        let accepted = ran.as_ref().map_or_else(
            |_| HashSet::new(),
            |out| {
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .filter_map(|line| line.strip_prefix("unsubscribed:")?.parse().ok())
                    .collect()
            },
        );
        let done = Done::told(match ran {
            Ok(out) if out.status.success() && what == SteamAsk::Download => {
                Ok(say!("Steam was asked to update {}", ids.len()))
            }
            Ok(out) if out.status.success() => Ok(say!("Steam was asked about {}", ids.len())),
            Ok(out) => Err(Error::program(said!(
                "Steam did not do all it was asked: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))),
            Err(problem) => Err(Error::program(said!("Steam was not asked: {}", problem))),
        });
        (done, accepted)
    }

    pub(crate) fn unsubscribe_targets(&self, ids: &[ModId]) -> Vec<UnsubscribeTarget> {
        let loaded = self.library();
        let Ok((library, _)) = loaded.as_ref() else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|id| library.get(*id))
            .filter(|m| m.source == rimstack_core::rimworld::paths::Source::Workshop)
            .map(|m| UnsubscribeTarget {
                path: m.path.clone(),
                workshop: m.folder.clone(),
            })
            .collect()
    }

    pub(crate) fn queue_unsubscribe(
        &self,
        targets: Vec<UnsubscribeTarget>,
    ) -> Vec<UnsubscribeTarget> {
        let loaded = self.library();
        let Ok((library, _)) = loaded.as_ref() else {
            return Vec::new();
        };
        let installed: HashSet<_> = library
            .ids()
            .filter(|(_, m)| m.source == rimstack_core::rimworld::paths::Source::Workshop)
            .map(|(_, m)| (m.path.as_path(), m.folder.as_str()))
            .collect();
        let mut pending = self.unsubscribing.held();
        let batch: Vec<_> = targets
            .into_iter()
            .filter(|m| installed.contains(&(m.path.as_path(), m.workshop.as_str())))
            .filter(|m| pending.insert(m.path.clone()))
            .collect();
        drop(pending);
        if !batch.is_empty() {
            self.publish(crate::changes::Changes::UNSUBSCRIBING);
        }
        batch
    }

    pub(crate) fn unsubscribing_paths(&self) -> HashSet<PathBuf> {
        self.unsubscribing.held().clone()
    }

    pub(crate) fn unsubscribing_count(&self) -> usize {
        self.unsubscribing.held().len()
    }

    pub(crate) fn unsubscribe(&self, batch: Vec<UnsubscribeTarget>) -> Done {
        self.unsubscribe_with(batch, |ids| {
            self.ask_steam_report(SteamAsk::Unsubscribe, ids)
        })
    }

    fn unsubscribe_with(
        &self,
        batch: Vec<UnsubscribeTarget>,
        ask: impl FnOnce(&[String]) -> (Done, HashSet<u64>),
    ) -> Done {
        let loaded = self.library();
        if let Ok((library, _)) = loaded.as_ref() {
            let paths: HashSet<_> = batch.iter().map(|item| &item.path).collect();
            let ids: Vec<_> = library
                .ids()
                .filter_map(|(id, m)| paths.contains(&m.path).then_some(id))
                .collect();
            self.take_back_own_files(&ids);
        }
        let ids: Vec<_> = batch.iter().map(|item| item.workshop.clone()).collect();
        let (mut done, accepted) = ask(&ids);
        let waiting: Vec<_> = batch
            .iter()
            .filter(|item| {
                done.note.is_ok()
                    || item
                        .workshop
                        .parse::<u64>()
                        .is_ok_and(|id| accepted.contains(&id))
            })
            .collect();
        if !waiting.is_empty() {
            let still_there = || {
                waiting
                    .iter()
                    .filter(|item| !matches!(item.path.try_exists(), Ok(false)))
                    .count()
            };
            let deadline = std::time::Instant::now() + UNSUBSCRIBE_GRACE;
            while still_there() > 0 && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            // Steam often leaves an unsubscribed item's folder until it next tidies up, and
            // the mod would be read back as installed meanwhile; its folder is removed here.
            for item in &waiting {
                if matches!(item.path.try_exists(), Ok(false)) {
                    continue;
                }
                if let Err(problem) = std::fs::remove_dir_all(&item.path) {
                    rimstack_core::problem!(
                        "unsubscribed folder {} not removed: {problem}",
                        item.path.display()
                    );
                }
            }
            let remaining = still_there();
            if done.note.is_ok() {
                done.note = if remaining == 0 {
                    Ok(say_n!(
                        ids.len(),
                        "Unsubscribed from {} mod",
                        "Unsubscribed from {} mods"
                    ))
                } else {
                    Err(Error::program(said!(
                        "Steam has not removed {} Workshop folders yet",
                        remaining
                    )))
                };
            }
        }
        self.rescan_with(|| {
            let mut pending = self.unsubscribing.held();
            for item in batch {
                pending.remove(&item.path);
            }
        });
        done
    }

    /// The DDS files RimStack made are deleted and the textures it set aside put back, so the
    /// folder holds only what the mod shipped.
    fn take_back_own_files(&self, ids: &[ModId]) {
        if ids.is_empty() {
            return;
        }
        let never = std::sync::atomic::AtomicBool::new(false);
        self.convert_textures(ids, true, &never, &|_| {});
        for &id in ids {
            if let Err(problem) = self.unhide_mod(id) {
                rimstack_core::problem!("{problem}");
            }
        }
    }

    pub fn update_checkout(&self, id: ModId) -> Done {
        let (folder, name) = match self.mod_folder(id) {
            Ok(found) => found,
            Err(problem) => return Done::told(Err(problem)),
        };
        let updated = git::update(&folder);
        match &updated {
            Ok(_) => self.checkout_updated(&folder),
            Err(problem) => self.checkout_refused(&folder, problem.sentence()),
        }
        self.publish(crate::changes::Changes::UPDATES);
        Done::of_a_write(match updated {
            Ok(commit) => Ok(say!("Updated {}: {}", name, commit)),
            Err(problem) => Err(Error::new(
                problem.kind(),
                said!("Not updated: {}", problem.within()),
            )),
        })
    }

    pub fn clone_repository(&self, link: &str) -> Done {
        let Some(mods) = self.paths().local_mods() else {
            return Done::told(Err(Error::refused(said!("The game's folder is not known"))));
        };
        Done::of_a_write(match git::clone(link, &mods) {
            Ok(into) => Ok(say!("Cloned {} into {}", link, into.display())),
            Err(problem) => Err(Error::new(
                problem.kind(),
                said!("Not cloned: {}", problem.within()),
            )),
        })
    }

    pub fn install_steamcmd(&self) -> Done {
        Done::told(match redownload::install(self.data_dir()) {
            Ok(_) => {
                self.look_for_steamcmd();
                self.publish(crate::changes::Changes::DOWNLOAD_LIST);
                Ok(say!("SteamCMD installed"))
            }
            Err(problem) => Err(Error::new(
                problem.kind(),
                said!("SteamCMD not installed: {}", problem.within()),
            )),
        })
    }

    pub fn download_listed(&self) -> Done {
        if self.listed_ids().is_empty() {
            return Done::told(Err(Error::refused(said!("The download list is empty"))));
        }
        if let Err(problem) = self.steamcmd_and_local() {
            return Done::told(Err(problem));
        }
        self.clear_list_failures();
        let ids = self.vet_list();
        if ids.is_empty() {
            return Done::told(Err(Self::nothing_to_ask()));
        }
        let outcomes = match self.fetch_into_local(&ids) {
            Ok(outcomes) => outcomes,
            Err(problem) => return Done::told(Err(problem)),
        };
        self.apply_downloads(&outcomes);
        let n = outcomes.len();
        super::copies::done_of(&outcomes, say!("{} downloaded", n), |failed, first| {
            said!("{} of {} not downloaded: {}", failed, n, first.within())
        })
    }

    fn nothing_to_ask() -> Error {
        Error::refused(said!(
            "Steam cannot be asked about anything on the list; each row says why"
        ))
    }

    pub fn subscribe_listed(&self) -> Done {
        self.clear_list_failures();
        let ids = self.vet_list();
        if ids.is_empty() {
            return Done::told(Err(Self::nothing_to_ask()));
        }
        let done = self.ask_steam(SteamAsk::Subscribe, &ids);
        if done.note.is_ok() {
            self.forget_listed(&ids);
        }
        done
    }

    /// Slow when a crash left a copy to delete: off the window's thread, before the library is
    /// read.
    pub fn settle_downloads(&self) {
        let Some(local) = self.paths().local_mods() else {
            return;
        };
        for problem in redownload::settle_within(&local) {
            rimstack_core::problem!("{problem}");
        }
    }

    pub fn redownload(&self, id: ModId) -> Done {
        let found = self.mod_folder(id).and_then(|(folder, _)| {
            let workshop = self
                .workshop_id(id)
                .ok_or_else(|| Error::refused(said!("Not a Workshop mod")))?;
            Ok((folder, workshop))
        });
        let scratch = self.data_dir().join("steamcmd");
        let done = found.and_then(|(folder, workshop)| {
            let steamcmd = (*self.steamcmd())
                .clone()
                .ok_or_else(|| Error::refused(said!("SteamCMD is not installed")))?;
            let fetched =
                redownload::fetch_all(&steamcmd, std::slice::from_ref(&workshop), &scratch);
            redownload::replace(&folder, fetched.first()?)
        });
        Done::of_a_write(match done {
            Ok(()) => Ok(say!("Downloaded again")),
            Err(problem) => Err(Error::new(
                problem.kind(),
                said!("Not downloaded again: {}", problem.within()),
            )),
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::workspace::tests::installed;
    use rimstack_core::base::error::Kind;
    use rimstack_core::mods::hidden::Hidden;
    use rimstack_core::mods::library::ModId;
    use std::fs;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_local_mod_is_not_downloaded_again_and_a_gone_one_is_not_updated() {
        let (_tmp, app) = installed();
        let loaded = app.library();
        let (library, _) = loaded.as_ref().as_ref().unwrap();
        let roads = library.ids().find(|(_, m)| m.folder == "roads").unwrap().0;
        drop(loaded);
        let done = app.redownload(roads);
        assert_eq!(done.note.unwrap_err().kind(), Kind::Refused);
        assert!(!done.wrote);
        let gone = app.update_checkout(ModId::new(0, 99));
        assert_eq!(gone.note.unwrap_err().kind(), Kind::Refused);
        let not_git = app.update_checkout(roads);
        assert!(not_git.note.is_err() && !not_git.wrote);
    }

    #[test]
    fn before_unsubscribing_only_what_rimstack_added_is_taken_back() {
        let (tmp, app) = installed();
        let textures = tmp.path().join("game/Mods/roads/Textures");
        fs::create_dir_all(&textures).unwrap();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .save(textures.join("road.png"))
            .unwrap();
        fs::write(textures.join("own.dds"), "the author's own").unwrap();
        fs::write(textures.join("rock.png"), "set aside").unwrap();
        let mut hidden = Hidden::read(&app.hidden_file());
        hidden.hide(&textures.join("rock.png")).unwrap();
        hidden.write(&app.hidden_file()).unwrap();
        let id = app.texture_rows().rows[0].id;
        let stop = AtomicBool::new(false);
        app.convert_textures(&[id], false, &stop, &|_| {});
        assert!(textures.join("road.dds").exists());

        app.take_back_own_files(&[id]);

        let mut left: Vec<String> = fs::read_dir(&textures)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["own.dds", "road.png", "rock.png"]);
    }

    #[test]
    fn a_partial_failure_restores_the_remaining_mod_and_it_can_be_retried() {
        use super::Done;
        use crate::workspace::load_order::{LoadOrder, Side};
        use rimstack_core::base::error::Error;
        use rimstack_core::said;

        let (tmp, app) = installed();
        let workshop = tmp.path().join("workshop");
        for (folder, name) in [("900002", "Gone"), ("900003", "Kept")] {
            let about = workshop.join(folder).join("About");
            fs::create_dir_all(&about).unwrap();
            fs::write(
                about.join("About.xml"),
                format!("<ModMetaData><packageId>test.{name}</packageId><name>{name}</name></ModMetaData>"),
            ).unwrap();
        }
        let loaded = app.library();
        let (library, _) = loaded.as_ref().as_ref().unwrap();
        let mut ids: Vec<_> = library
            .ids()
            .filter(|(_, m)| m.path.starts_with(&workshop))
            .map(|(id, m)| (m.folder.clone(), id))
            .collect();
        ids.sort_unstable();
        let targets = app.unsubscribe_targets(&[ids[0].1, ids[1].1]);
        app.rescan();
        let batch = app.queue_unsubscribe(targets);
        let delayed = workshop.join("900002");
        let done = app.unsubscribe_with(batch, |ids| {
            assert_eq!(ids, ["900002", "900003"]);
            assert_eq!(app.unsubscribing_count(), 2);
            let delayed = delayed.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(50));
                fs::remove_dir_all(delayed).unwrap();
            });
            (
                Done::told(Err(Error::program(said!("Steam refused one mod")))),
                [900002].into(),
            )
        });
        assert!(done.note.is_err());
        assert_eq!(app.unsubscribing_count(), 0);
        let rows = LoadOrder::read(&app, true, None).rows(&app, Side::Inactive);
        assert!(!rows.iter().any(|row| row.name.to_string() == "Gone"));
        let kept = rows
            .iter()
            .find(|row| row.name.to_string() == "Kept")
            .and_then(|row| row.mod_id)
            .unwrap();
        let batch = app.queue_unsubscribe(app.unsubscribe_targets(&[kept]));
        let folder = workshop.join("900003");
        let done = app.unsubscribe_with(batch, |ids| {
            assert_eq!(ids, ["900003"]);
            assert!(folder.is_dir());
            let folder = folder.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(50));
                fs::remove_dir_all(folder).unwrap();
            });
            (
                Done::told(Ok(said!("Steam accepted the request"))),
                [900003].into(),
            )
        });
        assert!(done.note.is_ok());
        assert!(!folder.exists());
        assert_eq!(app.unsubscribing_count(), 0);
    }

    #[test]
    fn a_folder_steam_leaves_behind_is_removed_and_the_mod_stays_gone() {
        use super::Done;
        use crate::workspace::load_order::{LoadOrder, Side};
        use rimstack_core::said;

        let (tmp, app) = installed();
        let workshop = tmp.path().join("workshop");
        let about = workshop.join("900004").join("About");
        fs::create_dir_all(&about).unwrap();
        fs::write(
            about.join("About.xml"),
            "<ModMetaData><packageId>test.Lingering</packageId><name>Lingering</name></ModMetaData>",
        )
        .unwrap();
        let loaded = app.library();
        let (library, _) = loaded.as_ref().as_ref().unwrap();
        let id = library
            .ids()
            .find(|(_, m)| m.folder == "900004")
            .map(|(id, _)| id)
            .unwrap();
        drop(loaded);
        let batch = app.queue_unsubscribe(app.unsubscribe_targets(&[id]));
        let done = app.unsubscribe_with(batch, |_| {
            (
                Done::told(Ok(said!("Steam accepted the request"))),
                [900004].into(),
            )
        });

        assert!(done.note.is_ok());
        assert!(!workshop.join("900004").exists());
        assert_eq!(app.unsubscribing_count(), 0);
        let rows = LoadOrder::read(&app, true, None).rows(&app, Side::Inactive);
        assert!(!rows.iter().any(|row| row.name.to_string() == "Lingering"));
    }

    #[test]
    fn a_mod_left_aside_by_a_crash_is_back_when_the_library_is_read() {
        let (tmp, app) = installed();
        let mods = tmp.path().join("game/Mods");
        fs::rename(mods.join("roads"), mods.join("roads.rimstack-old")).unwrap();
        fs::create_dir_all(mods.join("roads.rimstack-new/About")).unwrap();
        app.settle_downloads();
        let loaded = app.library();
        let (library, _) = loaded.as_ref().as_ref().unwrap();
        let folders: Vec<&str> = library.ids().map(|(_, m)| m.folder.as_str()).collect();
        assert!(folders.contains(&"roads"), "{folders:?}");
        assert!(!mods.join("roads.rimstack-old").exists());
        assert!(!mods.join("roads.rimstack-new").exists());
    }

    /// A tiny Workshop mod (719 bytes when chosen); SteamCMD is installed into the scratch folder.
    #[test]
    #[ignore = "needs the network, Linux, a scratch HOME and RIMSTACK_SCRATCH: an empty folder"]
    fn the_list_is_downloaded_by_steamcmd_into_the_games_mods() {
        use crate::workspace::App;
        use rimstack_core::rimworld::paths;
        const TINY: &str = "3223946831";
        let scratch = std::path::PathBuf::from(std::env::var_os("RIMSTACK_SCRATCH").unwrap());
        assert_eq!(
            std::env::var_os("HOME").map(Into::into),
            Some(scratch.clone())
        );
        let core = scratch.join("game/Data/Core/About");
        fs::create_dir_all(&core).unwrap();
        fs::write(
            core.join("About.xml"),
            "<ModMetaData><packageId>Ludeon.RimWorld</packageId></ModMetaData>",
        )
        .unwrap();
        fs::create_dir_all(scratch.join("game/Mods")).unwrap();
        fs::write(scratch.join("game/Version.txt"), "1.6.4871 rev598").unwrap();
        fs::create_dir_all(scratch.join("config/Config")).unwrap();
        let given = paths::Overrides {
            game: Some(scratch.join("game")),
            config: Some(scratch.join("config")),
            workshop: Some(scratch.join("workshop")),
        };
        let app = App::new(
            scratch.join("home"),
            &scratch.join("settings"),
            &scratch.join("data"),
            given,
        );
        let installed = app.install_steamcmd();
        println!("install: {:?}", installed.note);
        installed.note.unwrap();
        assert!(app.steamcmd().is_some());
        let added = app.add_to_list(TINY, false);
        println!("added: {:?}", added.added);
        assert_eq!(app.listed_ids(), [TINY]);
        let done = app.download_listed();
        println!("download: {:?}", done.note);
        done.note.unwrap();
        let mod_folder = scratch.join("game/Mods").join(TINY);
        assert!(mod_folder.join("About/About.xml").is_file());
        let noted = fs::read_to_string(mod_folder.join("About/PublishedFileId.txt")).unwrap();
        assert_eq!(noted.trim(), TINY);
        assert!(app.listed_ids().is_empty());
        let recorded = app.copies().get(TINY).unwrap().have;
        assert!(
            recorded.manifest != 0 && recorded.updated != 0,
            "{recorded:?}"
        );
    }
}
