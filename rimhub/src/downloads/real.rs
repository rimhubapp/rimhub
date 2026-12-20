//! The real downloader: `rimstack-core`'s own machinery, nothing new on the network.
//!
//! - Workshop items go through SteamCMD when it's installed (RimHub's folder `steamcmd/`, or on
//!   `PATH`): `redownload::fetch_all` into a scratch folder, then `put_in_local` into the game's
//!   Mods folder, as RimStack does. Progress is the scratch folder's size against Steam's.
//! - Without SteamCMD, Steam itself is asked to subscribe (`steamworks::act`, in a short-lived
//!   copy of this program, as RimStack does, so Steam doesn't think the game is running), and
//!   the row waits for Steam to put the mod in its Workshop folder.
//! - Git links go through `git::clone` into the game's Mods folder.
//! - Updates of installed mods (`Job::update`) use the same paths: a checkout is pulled with
//!   `git::update` (fast-forward only, so local changes make it refuse), a SteamCMD copy is
//!   downloaded again and swapped in by `put_in_local`, and Steam is asked to download its own
//!   copy (`download:<id>`). What SteamCMD downloaded is recorded in `steamcmd-copies.json`, so
//!   the update check knows each copy's version.
//! - Unsubscribing asks Steam through the same short-lived copy (`unsubscribe:<id,id,…>`), which
//!   prints `unsubscribed:<id>` for each item Steam confirmed, as RimStack's does; the rest of
//!   what Steam said comes back on its error stream.
//!
//! A finished mod is read with the library's own scan, so it shows as the lists show any mod.

use crate::language::tr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rimstack_core::mods::library;
use rimstack_core::rimworld::paths::{self, ModRoot, Paths, Source};
use rimstack_core::rimworld::{steamworks, workshop};
use rimstack_core::sources::{git, maintenance, redownload};

use super::{Downloader, Found, Job, Kind, Landed, Pulled, Unsubscribed, Update};

/// How long a subscribed item may take to arrive before the row gives up waiting.
const STEAM_WAIT: Duration = Duration::from_secs(20 * 60);

pub struct Real {
    paths: Paths,
    own: PathBuf,
    home: PathBuf,
    /// `steamcmd-copies.json`, RimStack's record of what SteamCMD put in the Mods folder.
    copies: Option<PathBuf>,
}

impl Real {
    #[cfg(test)]
    pub(crate) fn for_test(paths: Paths, home: PathBuf) -> Self {
        Self {
            paths,
            own: home.join("data"),
            home,
            copies: None,
        }
    }

    /// The game found as the rest of RimHub finds it: the folders the player chose in the first
    /// run (`overrides`) first, then the `RIMSTACK_*` variables, then what's detected.
    pub fn detect(overrides: &paths::Overrides) -> Option<Real> {
        let home = paths::home(&paths::from_environment);
        let paths = paths::detect(&home, overrides);
        Some(Real {
            paths,
            home,
            own: super::store::own_folder()?,
            copies: crate::mod_updates::remote::data_dir()
                .map(|dir| dir.join("steamcmd-copies.json")),
        })
    }

    /// Where finished mods go: the game's Mods folder.
    pub fn mods_folder(&self) -> Option<PathBuf> {
        self.paths.local_mods()
    }

    fn local_mods(&self) -> Result<PathBuf, String> {
        self.mods_folder().ok_or_else(|| {
            tr("The game's folder isn't known, so there's nowhere to put mods").into()
        })
    }

    fn by_steamcmd(
        &self,
        steamcmd: &Path,
        job: &Job,
        said: &(dyn Fn(Update) + Sync),
        cancel: &AtomicBool,
    ) -> Result<PathBuf, String> {
        let local = self.local_mods()?;
        let scratch = self.own.join("steamcmd-downloads");
        let ids = [job.source.clone()];
        // SteamCMD says nothing until it's done, so a watcher measures what it has written.
        let done = AtomicBool::new(false);
        let fetched = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(500));
                    said(Update::Progress(share(attempts_size(&scratch), job.size)));
                }
            });
            let fetched = redownload::fetch_all(steamcmd, &ids, &scratch);
            done.store(true, Ordering::Relaxed);
            fetched
        });
        let fresh = fetched.first().map_err(|e| e.to_string())?;
        // Stopping here leaves nothing behind: the scratch copy goes with `fetched`.
        if cancel.load(Ordering::Relaxed) {
            return Err(tr("Cancelled").into());
        }
        said(Update::Installing);
        let put =
            redownload::put_in_local(fresh, &job.source, &local).map_err(|e| e.to_string())?;
        // Kept so the update check can tell when Steam has a newer version than this copy.
        if let (Some(file), Some(have)) = (&self.copies, fetched.versions().get(&job.source)) {
            let mut copies = rimstack_core::kept::copies::Copies::read(file);
            copies.downloaded(&job.source, *have);
            if let Err(why) = copies.write(file) {
                eprintln!("rimhub: {why}");
            }
        }
        Ok(put)
    }

    /// Brings an installed mod up to date (`Job::update`).
    fn update(
        &self,
        job: &Job,
        said: &(dyn Fn(Update) + Sync),
        cancel: &AtomicBool,
    ) -> Result<(PathBuf, String, Option<Pulled>), String> {
        let local = self.local_mods()?;
        // Nothing in the game's folders changes while it's running.
        if let Some(game) = &self.paths.game
            && maintenance::game_running(game, &self.home)
        {
            return Err(tr("RimWorld is running. Close the game before updating mods.").into());
        }
        match job.kind {
            Kind::Git => {
                let folder = PathBuf::from(&job.source);
                // The check offers only checkouts in the game's Mods folder; nothing else is
                // pulled, whatever a script asks.
                if !folder.starts_with(&local) || folder == local {
                    return Err(tr(
                        "Only a Git checkout in the game's Mods folder can be updated here",
                    )
                    .into());
                }
                let from = git::head(&folder).map_err(|e| e.to_string())?;
                let head = git::update(&folder).map_err(|e| e.to_string())?;
                let to = git::head(&folder).map_err(|e| e.to_string())?;
                let pulled = Pulled {
                    folder: folder.clone(),
                    from,
                    to,
                };
                Ok((
                    folder,
                    crate::tr!("Pulled from Git: {}", head),
                    Some(pulled),
                ))
            }
            _ if job.steam_subscription => {
                let workshop = self
                    .paths
                    .workshop
                    .clone()
                    .ok_or(tr("Steam's Workshop folder wasn't found"))?;
                std::env::current_exe().map_err(|e| e.to_string())?;
                let mut ask = self.steamworks(&format!("download:{}", job.source));
                let ran = rimstack_core::base::program::run(
                    &mut ask,
                    rimstack_core::base::program::NETWORK,
                )
                .map_err(|e| crate::tr!("Steam was not asked: {}", e))?;
                if !ran.status.success() {
                    let why = String::from_utf8_lossy(&ran.stderr).trim().to_string();
                    return Err(crate::tr!("Steam didn't start the update: {}", why));
                }
                Ok((
                    workshop.join(&job.source),
                    tr("Steam was asked to download the update").into(),
                    None,
                ))
            }
            _ => {
                let steamcmd = redownload::steamcmd(&self.own).ok_or(
                    tr("Downloading a local copy again needs SteamCMD: put it in RimHub's steamcmd folder or on PATH"),
                )?;
                let folder = self.by_steamcmd(&steamcmd, job, said, cancel)?;
                Ok((folder, tr("Downloaded again by SteamCMD").into(), None))
            }
        }
    }

    /// The short-lived copy of this program that asks Steam `request` (`subscribe:<id>`).
    fn steamworks(&self, request: &str) -> std::process::Command {
        // `current_exe` is checked by the caller; a missing one leaves the command to fail.
        let program = std::env::current_exe().unwrap_or_default();
        let mut ask = rimstack_core::base::program::command(program);
        ask.arg(format!("--steamworks={request}"))
            .envs(steamworks::environment());
        // The short-lived copy doesn't read the player's settings: it's told the game folder
        // they chose, so it finds the same Steam library.
        if let Some(game) = &self.paths.game {
            ask.env("RIMSTACK_GAME", game);
        }
        ask
    }

    fn by_steam(
        &self,
        job: &Job,
        said: &(dyn Fn(Update) + Sync),
        cancel: &AtomicBool,
    ) -> Result<PathBuf, String> {
        let workshop = self.paths.workshop.clone().ok_or(
            tr("Install SteamCMD, or Steam with RimWorld, to download Workshop mods: neither was found"),
        )?;
        std::env::current_exe().map_err(|e| e.to_string())?;
        let mut ask = self.steamworks(&format!("subscribe:{}", job.source));
        let ran =
            rimstack_core::base::program::run(&mut ask, rimstack_core::base::program::NETWORK)
                .map_err(|e| crate::tr!("Steam was not asked: {}", e))?;
        if !ran.status.success() {
            let why = String::from_utf8_lossy(&ran.stderr).trim().to_string();
            return Err(crate::tr!("Steam didn't subscribe: {}", why));
        }
        // Steam downloads into `workshop/downloads/<game>/<id>`, then moves it to the content
        // folder the library reads.
        let arrived = workshop.join(&job.source);
        let downloading = workshop.parent().and_then(Path::parent).map(|w| {
            w.join("downloads")
                .join(paths::APP_ID.to_string())
                .join(&job.source)
        });
        let started = Instant::now();
        while !arrived.join("About").is_dir() {
            if cancel.load(Ordering::Relaxed) {
                return Err(tr("Stopped waiting; Steam keeps the subscription").into());
            }
            if started.elapsed() > STEAM_WAIT {
                return Err(tr(
                    "Subscribed, but Steam hasn't downloaded it yet. Open Steam to see why",
                )
                .into());
            }
            let have = downloading.as_deref().map_or(0, folder_size);
            said(Update::Progress(share(have, job.size)));
            std::thread::sleep(Duration::from_secs(1));
        }
        said(Update::Installing);
        Ok(arrived)
    }
}

impl Downloader for Real {
    fn look_up(&self, ids: &[String]) -> Result<Vec<Found>, String> {
        let details = workshop::fetch_details(ids).map_err(|e| e.to_string())?;
        let mut found = Vec::new();
        for d in details {
            if d.collection {
                let items = workshop::expand_collections(std::slice::from_ref(&d.id))
                    .map_err(|e| e.to_string())?;
                let items: Vec<String> = items.into_iter().filter(|id| *id != d.id).collect();
                let titles = workshop::fetch_details(&items).unwrap_or_default();
                let title_of = |id: &String| {
                    let named = titles.iter().find(|t| t.id == *id);
                    named.map_or_else(|| format!("Workshop #{id}"), |t| t.title.clone())
                };
                let children = items.iter().map(|id| (id.clone(), title_of(id))).collect();
                found.push(Found {
                    id: d.id.clone(),
                    title: d.title.clone(),
                    size: None,
                    children: Some(children),
                });
            } else if d.refusal().is_none() {
                found.push(Found {
                    size: (d.size > 0).then_some(d.size),
                    id: d.id,
                    title: d.title,
                    children: None,
                });
            }
        }
        Ok(found)
    }

    fn fetch(
        &self,
        job: &Job,
        said: &(dyn Fn(Update) + Sync),
        cancel: &AtomicBool,
    ) -> Result<Landed, String> {
        let (folder, note) = match job.kind {
            _ if job.update => {
                let (folder, note, pulled) = self.update(job, said, cancel)?;
                let source = match folder.starts_with(self.local_mods().unwrap_or_default()) {
                    true => Source::Local,
                    false => Source::Workshop,
                };
                let m = read_mod(&folder, source, self.paths.game_version.as_deref())?;
                return Ok(Landed { m, note, pulled });
            }
            Kind::Git => {
                let local = self.local_mods()?;
                let folder = git::clone(&job.source, &local).map_err(|e| e.to_string())?;
                (folder, tr("Cloned into the game's Mods folder"))
            }
            _ => match (!job.steam_subscription)
                .then(|| redownload::steamcmd(&self.own))
                .flatten()
            {
                Some(steamcmd) => (
                    self.by_steamcmd(&steamcmd, job, said, cancel)?,
                    tr("Downloaded by SteamCMD into the game's Mods folder"),
                ),
                None => (
                    self.by_steam(job, said, cancel)?,
                    tr("Subscribed: Steam keeps it up to date"),
                ),
            },
        };
        let source = match folder.starts_with(self.local_mods().unwrap_or_default()) {
            true => Source::Local,
            false => Source::Workshop,
        };
        let m = read_mod(&folder, source, self.paths.game_version.as_deref())?;
        Ok(Landed {
            pulled: None,
            m,
            note: note.into(),
        })
    }

    fn unsubscribe(&self, ids: &[String]) -> Unsubscribed {
        if let Err(e) = std::env::current_exe() {
            return Unsubscribed::refused(crate::tr!("Steam was not asked: {}", e));
        }
        let mut ask = self.steamworks(&format!("unsubscribe:{}", ids.join(",")));
        match rimstack_core::base::program::run(&mut ask, rimstack_core::base::program::NETWORK) {
            Ok(ran) => read_child(&ran.stdout, &ran.stderr, ran.status.success()),
            Err(e) => Unsubscribed::refused(crate::tr!("Steam was not asked: {}", e)),
        }
    }
}

/// What the short-lived copy said: an `unsubscribed:<id>` line for each item Steam confirmed,
/// and, when it failed, why on its error stream ("Steam is not running, or does not own the
/// game", or each item Steam didn't do).
pub fn read_child(stdout: &[u8], stderr: &[u8], succeeded: bool) -> Unsubscribed {
    let accepted = String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|line| line.trim().strip_prefix("unsubscribed:"))
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .map(String::from)
        .collect();
    let said = String::from_utf8_lossy(stderr).trim().to_string();
    let problem = (!succeeded).then(|| match said.is_empty() {
        true => tr("Steam didn't unsubscribe, and didn't say why").to_string(),
        false => said,
    });
    Unsubscribed { accepted, problem }
}

/// The mod in `folder`, as the library shows it: its own scan of the folder's parent, kept to
/// the one folder.
fn read_mod(
    folder: &Path,
    source: Source,
    version: Option<&str>,
) -> Result<rimstack_core::mods::list::Mod, String> {
    let parent = folder
        .parent()
        .ok_or(tr("The mod's folder has no parent"))?;
    let root = ModRoot {
        path: parent.to_path_buf(),
        source,
    };
    let mods: Vec<_> = library::scan(&[root])
        .into_iter()
        .filter(|m| m.path == folder)
        .collect();
    let library = library::build(mods, &[], version.unwrap_or_default());
    library
        .inactive
        .first()
        .cloned()
        .ok_or_else(|| crate::tr!("{} isn't a mod the game can read", folder.display()))
}

fn share(have: u64, of: Option<u64>) -> Option<f32> {
    let of = of.filter(|n| *n > 0)?;
    Some((have as f32 / of as f32).min(0.99))
}

/// What SteamCMD's attempts hold so far.
fn attempts_size(scratch: &Path) -> u64 {
    let attempts = std::fs::read_dir(scratch).into_iter().flatten().flatten();
    attempts
        .filter(|e| e.file_name().to_string_lossy().starts_with("attempt-"))
        .map(|e| folder_size(&e.path()))
        .sum()
}

fn folder_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(m) if m.is_dir() => stack.push(entry.path()),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total
}

/// `rimhub --steamworks=subscribe:<id>` (or `unsubscribe:<id,id,…>`): the short-lived copy that
/// asks Steam, started by `by_steam` and `unsubscribe` with Steam's environment already set.
/// Each item Steam confirms unsubscribing from is printed as `unsubscribed:<id>`, so the app
/// tidies only those. `None` when this run isn't one.
pub fn steamworks_request() -> Option<i32> {
    let request =
        std::env::args().find_map(|a| a.strip_prefix("--steamworks=").map(String::from))?;
    let home = paths::home(&paths::from_environment);
    let found = paths::detect(&home, &paths::Overrides::from_env());
    let done = (|| {
        let (action, ids) = steamworks::parse(&request).ok_or("not a request")?;
        let library = found
            .game
            .as_deref()
            .and_then(steamworks::library)
            .ok_or(tr("the game's Steam library was not found"))?;
        steamworks::act(&library, action, &ids, |id| {
            if action == steamworks::Action::Unsubscribe {
                println!("unsubscribed:{id}");
            }
        })
        .map_err(|e| e.to_string())?;
        Ok::<(), String>(())
    })();
    Some(match done {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("{why}");
            1
        }
    })
}
