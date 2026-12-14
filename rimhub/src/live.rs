use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use rimstack_core::base::watch::{Stamps, Watcher};
use rimstack_core::mods::library::Library;
use rimstack_core::rimworld::{modsconfig, paths::Paths};

use crate::language::tr;
use crate::{app::App, game::Game, model::Side};

#[derive(Default)]
pub struct Live {
    worker: Option<Worker>,
    pub outside: Option<Vec<String>>,
    pub unavailable: bool,
    pub saved_at: Option<Instant>,
    saves_pending: bool,
    /// RimWorld is running (the process is there), as the watcher last saw.
    pub running: bool,
    /// The game emptied its list of mods, as it does on its first start on a new version: the
    /// list its last launch from RimHub had, to offer back (`Action::GameResetUseLast`).
    pub reset: Option<Vec<String>>,
    /// The mod folders being read again, asked for by `Action::ModsReread`.
    rereading: Option<Receiver<Option<(Library, u64)>>>,
}

struct Worker {
    _stop: Sender<()>,
    updates: Receiver<Update>,
}

struct Update {
    at: Instant,
    mods: Option<Library>,
    /// The mods' stamp when `mods` was read, so a library already taken (after RimHub itself
    /// moved a copy to the Recycle Bin) isn't taken again.
    stamp: u64,
    saves: bool,
    log: bool,
    config: Option<Vec<String>>,
    running: bool,
    /// The list of the last launch RimHub recorded, when this update looked for it (the first
    /// one, and whenever the file's list changed); `Some(None)` when there is none.
    launch: Option<Option<Vec<String>>>,
    /// When the game just appeared: the RimHub launch it belongs to, if it was started from
    /// RimHub (`Some` only then).
    started: Option<crate::session::Session>,
}

fn mark(path: &Path, hash: &mut DefaultHasher) {
    path.hash(hash);
    if let Ok(metadata) = std::fs::metadata(path) {
        metadata.modified().ok().hash(hash);
        metadata.len().hash(hash);
    }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    paths.sort_unstable();
    paths
}

pub fn mod_stamp(paths: &Paths) -> u64 {
    let mut hash = DefaultHasher::new();
    for root in paths.roots() {
        mark(&root.path, &mut hash);
        for path in entries(&root.path) {
            mark(&path, &mut hash);
            if let Some(about) = rimstack_core::rimworld::about::locate(&path) {
                mark(&about, &mut hash);
            }
            mark(&path.join(".git/logs/HEAD"), &mut hash);
        }
    }
    if let Some(record) = paths.steam_record() {
        mark(&record, &mut hash);
    }
    hash.finish()
}

fn save_stamp(settings: &Path) -> u64 {
    let dir = settings.join("Saves");
    let mut hash = DefaultHasher::new();
    mark(&dir, &mut hash);
    for path in entries(&dir) {
        mark(&path, &mut hash);
    }
    hash.finish()
}

fn last_launch(store: Option<&crate::launches::Store>) -> Option<Vec<String>> {
    let launch = rimstack_core::kept::launches::read(&store?.file()).pop()?;
    Some(launch.ids)
}

/// When the running game's process started, in seconds since 1970; `None` when it isn't found or
/// the time can't be read. Inside a Flatpak the sandbox shows only its own processes, so nothing.
/// The game is picked out the way `maintenance::game_running` does it.
fn game_began(game_dir: &Path) -> Option<u64> {
    use rimstack_core::sources::maintenance::{Process, game_among};
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    if rimstack_core::base::sandbox::sandboxed() {
        return None;
    }
    let mut system = System::new().ok()?;
    let wanted = ProcessRefreshKind::nothing()
        .with_exe(UpdateKind::Always)
        .with_cmd(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, wanted);
    system
        .processes()
        .values()
        .filter(|process| {
            let listed = Process {
                program: process.exe().map(Path::to_path_buf),
                command: process.cmd().to_vec(),
            };
            game_among(std::slice::from_ref(&listed), game_dir)
        })
        .map(sysinfo::Process::start_time)
        // 0 is what's given when the time couldn't be read.
        .filter(|&began| began > 0)
        .max()
}

fn start(game: &Game, waker: rune::Waker, store: Option<crate::launches::Store>) -> Worker {
    let (stop, alive) = mpsc::channel();
    let (send, updates) = mpsc::sync_channel(1);
    let paths = game.paths.clone();
    let home = game.home.clone();
    let config = game.config.clone();
    let settings = game.settings_dir();
    let log = settings.join("Player.log");
    let mut previous = Some(game.saved_ids.clone());
    let initial = game.mod_stamp;
    std::thread::spawn(move || {
        let mut watcher = Watcher::default();
        watcher.look(
            Stamps {
                mods: initial,
                saves: save_stamp(&settings),
                ..Stamps::default()
            },
            false,
            false,
        );
        let mut reload = false;
        let mut first = true;
        let mut was_running = false;
        let mut last_mods = initial;
        let mut last_log = rimstack_core::base::watch::changed_at(&log);
        loop {
            let mods = mod_stamp(&paths);
            let quiet = mods == last_mods;
            last_mods = mods;
            let noticed = watcher.look(
                Stamps {
                    mods,
                    saves: save_stamp(&settings),
                    ..Stamps::default()
                },
                false,
                false,
            );
            reload |= noticed.mods;
            let at = Instant::now();
            let observed = modsconfig::read(&config).ok().map(|read| read.active);
            let changed = previous != observed;
            let log_stamp = rimstack_core::base::watch::changed_at(&log);
            let log_changed = log_stamp != last_log;
            let running_now = paths
                .game
                .as_ref()
                .is_some_and(|dir| rimstack_core::sources::maintenance::game_running(dir, &home));
            let running = (changed || log_changed) && running_now;
            let log_changed = log_changed && !running;
            if log_changed {
                last_log = log_stamp;
            }
            let config = if running { previous.clone() } else { observed };
            let library = if reload && quiet && !running {
                Game::load(home.clone(), &paths)
                    .ok()
                    .map(|fresh| fresh.library)
            } else {
                None
            };
            reload &= library.is_none();
            // Looked for when the file's list is new to RimHub, and at the start: a game that
            // emptied it before RimHub opened is told then.
            let started = (running_now && !was_running)
                .then(|| {
                    let launches = store
                        .as_ref()
                        .map(|s| rimstack_core::kept::launches::read(&s.file()))
                        .unwrap_or_default();
                    let versions = store
                        .as_ref()
                        .map(|s| crate::launches::read_versions(&s.versions_file()))
                        .unwrap_or_default();
                    // Running at the first look: RimHub opened while the game ran, so the game's
                    // own start time says whether it was this launch.
                    match first {
                        true => crate::session::resumed(
                            &launches,
                            &versions,
                            paths.game.as_deref().and_then(game_began),
                        ),
                        false => {
                            crate::session::started(&launches, &versions, crate::launches::now())
                        }
                    }
                })
                .flatten();
            let launch = (first || previous != config).then(|| last_launch(store.as_ref()));
            let told_launch = first && launch.as_ref().is_some_and(Option::is_some);
            if previous != config
                || noticed.saves
                || library.is_some()
                || log_changed
                || running_now != was_running
                || told_launch
            {
                if send
                    .send(Update {
                        at,
                        mods: library,
                        stamp: mods,
                        saves: noticed.saves,
                        log: log_changed,
                        config: config.clone(),
                        running: running_now,
                        launch,
                        started,
                    })
                    .is_err()
                {
                    break;
                }
                waker();
            }
            previous = config;
            was_running = running_now;
            first = false;
            if !matches!(
                alive.recv_timeout(Duration::from_secs(2)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                break;
            }
        }
    });
    Worker {
        _stop: stop,
        updates,
    }
}

/// Reads the mod folders again on a thread; `poll` takes what it found.
pub fn reread(app: &mut App) -> Result<String, String> {
    let game = app
        .game
        .as_ref()
        .ok_or_else(|| tr("The made-up mods have no folders to read").to_owned())?;
    if app.live.rereading.is_some() {
        return Err(tr("Already reading the mod folders").into());
    }
    let (home, paths) = (game.home.clone(), game.paths.clone());
    let waker = app.waker.clone();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let stamp = mod_stamp(&paths);
        let _ = send.send(
            Game::load(home, &paths)
                .ok()
                .map(|fresh| (fresh.library, stamp)),
        );
        if let Some(wake) = waker {
            wake();
        }
    });
    app.live.rereading = Some(receive);
    Ok(tr("Reading the mod folders…").into())
}

fn poll_reread(app: &mut App) -> bool {
    let Some(found) = app
        .live
        .rereading
        .as_ref()
        .and_then(|rx| rx.try_recv().ok())
    else {
        return false;
    };
    app.live.rereading = None;
    match found {
        Some((fresh, stamp)) if app.game.is_some() => {
            take_library(app, fresh, stamp);
            app.notice = tr("Installed mods refreshed").into();
        }
        _ => app.notice = tr("The mod folders couldn't be read").into(),
    }
    true
}

impl Live {
    pub fn is_rereading(&self) -> bool {
        self.rereading.is_some()
    }
}

pub fn poll(app: &mut App) -> bool {
    let reread = poll_reread(app);
    // Tests that exercise the watcher start it explicitly with their own fixture.
    if cfg!(test) || rune::is_headless() {
        return reread;
    }
    let Some(game) = &app.game else { return reread };
    let Some(waker) = app.waker.as_ref() else {
        return reread;
    };
    if app.live.worker.is_none() {
        app.live.worker = Some(start(game, waker.clone(), app.logs.store.clone()));
        app.shell.stale = true;
    }
    if app.is_saving() {
        return reread;
    }
    let mut changed = reread;
    if let Some(update) = app
        .live
        .worker
        .as_ref()
        .and_then(|w| w.updates.try_recv().ok())
    {
        app.live.running = update.running;
        app.sessions.observe_at(
            update.running,
            update.started.clone(),
            app.settings.prefs.ask_after_games,
            crate::launches::now(),
            &app.mods.current_game(),
        );
        if app.live.saved_at.is_none_or(|saved| update.at >= saved) {
            app.live.unavailable = update.config.is_none();
            if let (Some(ids), Some(launch)) = (&update.config, update.launch) {
                app.live.reset =
                    launch.filter(|last| crate::game::emptied_by_game(&game.library, ids, last));
            }
            app.live.outside = update
                .config
                .filter(|ids| !modsconfig::same_order(ids, &game.saved_ids));
        }
        app.live.saves_pending |= update.saves;
        if update.log {
            app.mod_updates.log_changed();
            app.shell.stale = true;
        }
        if let Some(fresh) = update.mods
            && game.mod_stamp != update.stamp
        {
            take_library(app, fresh, update.stamp);
            app.notice = tr("Installed mods refreshed").into();
        }
        changed = true;
    }
    if app.live.saves_pending && !app.saves.is_reading() {
        app.live.saves_pending = false;
        if app.saves.read.is_some() || app.screen == crate::layout::Screen::Saves {
            let _ = crate::saves::run(app, &crate::app::Action::SavesRead);
            changed = true;
        }
    }
    changed
}

/// Puts a freshly read library in place of the old one, keeping the load order and selection.
pub fn take_library(app: &mut App, fresh: Library, stamp: u64) {
    let game = app.game.as_mut().unwrap();
    game.mod_stamp = stamp;
    let old = std::mem::replace(&mut game.library, fresh);
    app.columns.forget_sizes();
    refresh(app, Some(&old), false);
    app.images = Default::default();
    app.images.run_in_background();
    app.downloads.installed = app
        .game
        .as_ref()
        .unwrap()
        .library
        .ids()
        .map(|(_, m)| m.folder.clone())
        .collect();
    app.downloads.set_paste(&app.downloads.paste.text.clone());
    crate::downloads::relink(app);
    crate::hub::scanned(app);
    app.source = rimstack_core::base::sentence::Sentence::named("Installed mods");
}

fn refresh(app: &mut App, old: Option<&Library>, use_disk: bool) {
    let game = app.game.as_ref().unwrap();
    app.mods.refresh_installed(
        old.unwrap_or(&game.library),
        &game.library,
        &game.saved_ids,
        use_disk,
    );
    if app.selected.is_none_or(|uid| app.mods.get(uid).is_none()) {
        app.selected = app.mods.list(Side::Active).first().copied();
    }
    app.sort = None;
    app.dep_prompt = None;
    app.copies = Default::default();
    crate::notes::attach(app);
    crate::inactive::refresh_new(app);
    crate::columns::learn(app);
    crate::inactive::sync(app);
    crate::selection::tidy(app);
}

pub fn resolve(app: &mut App, use_disk: bool) -> Result<String, String> {
    if app.is_saving() {
        return Err(tr("Wait for the current save to finish.").into());
    }
    let ids = app
        .live
        .outside
        .take()
        .ok_or(tr("No outside load order is available."))?;
    app.live.reset = None;
    let game = app.game.as_mut().ok_or(tr("No installed game is open."))?;
    game.saved_ids = ids;
    refresh(app, None, use_disk);
    Ok(if use_disk {
        tr("Loaded the order from ModsConfig.xml")
    } else {
        tr("Kept your order. Use Save to write it to ModsConfig.xml")
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;
    use crate::model::Mods;

    fn write_mod(root: &Path, folder: &str, id: &str, name: &str) {
        let about = root.join(folder).join("About");
        std::fs::create_dir_all(&about).unwrap();
        std::fs::write(
            about.join("About.xml"),
            format!("<ModMetaData><name>{name}</name><packageId>{id}</packageId></ModMetaData>"),
        )
        .unwrap();
    }

    fn write_config(config: &Path, ids: &[&str]) {
        let entries: String = ids.iter().map(|id| format!("<li>{id}</li>")).collect();
        std::fs::write(
            config,
            format!("<ModsConfigData><activeMods>{entries}</activeMods></ModsConfigData>"),
        )
        .unwrap();
    }

    fn fixture() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let settings = temp.path().join("settings");
        let local_game = temp.path().join("steamapps/common/RimWorld");
        std::fs::create_dir_all(settings.join("Config")).unwrap();
        std::fs::create_dir_all(settings.join("Saves")).unwrap();
        let paths = Paths {
            game: Some(local_game.clone()),
            config: Some(settings),
            ..Paths::default()
        };
        write_mod(&local_game.join("Mods"), "first", "test.first", "First");
        write_mod(&local_game.join("Mods"), "second", "test.second", "Second");
        write_config(&paths.mods_config().unwrap(), &["test.first"]);
        let game = Game::load(temp.path().to_owned(), &paths).unwrap();
        let mut app = App::with(
            Mods::new(game.library.active.clone(), game.library.inactive.clone()),
            "fixture",
        );
        app.game = Some(game);
        (temp, app)
    }

    #[test]
    fn the_folders_are_read_again_and_the_newest_save_copied_aside_on_request() {
        let (dir, mut app) = fixture();
        let settle = |app: &mut App| {
            let until = Instant::now() + Duration::from_secs(10);
            while app.live.is_rereading() || app.saves.backing.is_some() {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
                app.poll();
            }
        };
        let backups = dir.path().join("backups");
        app.saves.backups_at = Some(backups.clone());
        app.apply(&crate::app::Action::SaveBackUp).unwrap();
        settle(&mut app);
        assert_eq!(app.notice, "There's no save to back up yet");

        let saves = app.game.as_ref().unwrap().settings_dir().join("Saves");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("Ashfall.rws"), "<savegame/>").unwrap();
        app.apply(&crate::app::Action::SaveBackUp).unwrap();
        settle(&mut app);
        assert!(app.notice.starts_with("Backed up"), "{}", app.notice);
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1);

        app.apply(&crate::app::Action::ModsReread).unwrap();
        settle(&mut app);
        assert_eq!(app.notice, "Installed mods refreshed");
    }

    #[test]
    fn outside_order_requires_a_choice_and_adopting_it_can_be_undone() {
        let (_temp, mut app) = fixture();
        let config = app.game.as_ref().unwrap().config.clone();
        app.apply(&Action::Activate {
            name: "Second".into(),
        })
        .unwrap();
        write_config(&config, &["test.second"]);
        app.live.outside = Some(modsconfig::read(&config).unwrap().active);
        assert!(app.apply(&Action::Save).is_err());
        assert_eq!(app.mods.active_ids(), ["test.first", "test.second"]);
        app.apply(&Action::UseOutsideOrder).unwrap();
        assert_eq!(app.mods.active_ids(), ["test.second"]);
        assert_eq!(app.mods.changes(), 0);
        app.apply(&Action::Undo).unwrap();
        assert_eq!(app.mods.active_ids(), ["test.first", "test.second"]);

        write_config(&config, &["test.first"]);
        app.live.outside = Some(modsconfig::read(&config).unwrap().active);
        app.apply(&Action::KeepMyOrder).unwrap();
        assert_eq!(app.mods.active_ids(), ["test.first", "test.second"]);
        assert_eq!(modsconfig::read(&config).unwrap().active, ["test.first"]);
        app.apply(&Action::Save).unwrap();
        assert_eq!(
            modsconfig::read(&config).unwrap().active,
            ["test.first", "test.second"]
        );
        assert_eq!(
            modsconfig::read(&crate::game::backup_of(&config))
                .unwrap()
                .active,
            ["test.first"]
        );
    }

    #[test]
    fn the_watcher_tells_the_last_launch_at_the_start() {
        let (temp, app) = fixture();
        let store = crate::launches::Store {
            dir: temp.path().join("kept"),
        };
        let was = vec!["test.first".to_string(), "test.second".to_string()];
        store.record(&was, 1).unwrap();
        let game = app.game.as_ref().unwrap();
        let worker = start(game, std::sync::Arc::new(|| {}), Some(store));
        let first = worker
            .updates
            .recv_timeout(Duration::from_secs(12))
            .unwrap();
        assert_eq!(first.launch, Some(Some(was.clone())));
        assert_eq!(first.config, Some(vec!["test.first".to_string()]));
        assert!(!first.running, "no game is running in a test folder");
        // Nobody launched anything: nothing is told.
        assert_eq!(last_launch(None), None);
        let other = crate::launches::Store {
            dir: temp.path().join("none"),
        };
        assert_eq!(last_launch(Some(&other)), None);
    }

    #[test]
    fn watcher_reports_workshop_installs_updates_removals_and_save_changes() {
        let (_temp, mut app) = fixture();
        let game = app.game.as_ref().unwrap();
        let paths = game.paths.clone();
        let workshop = paths.workshop.as_ref().unwrap();
        let save = game.settings_dir().join("Saves/Test.rws");
        write_config(&game.config, &["test.second"]);
        let worker = start(game, std::sync::Arc::new(|| {}), None);
        let next = || {
            worker
                .updates
                .recv_timeout(Duration::from_secs(12))
                .unwrap()
        };
        assert_eq!(next().config.unwrap(), ["test.second"]);
        let selected = app.find("First").unwrap();
        app.apply(&Action::Activate {
            name: "Second".into(),
        })
        .unwrap();

        std::fs::write(&save, "<savegame/>").unwrap();
        write_mod(workshop, "123456789", "test.steam", "Workshop mod");
        let first = next();
        assert!(first.saves);
        let installed = first.mods.unwrap_or_else(|| next().mods.unwrap());
        let old = std::mem::replace(&mut app.game.as_mut().unwrap().library, installed);
        refresh(&mut app, Some(&old), false);
        assert_eq!(app.find("First"), Some(selected));
        assert_eq!(app.mods.active_ids(), ["test.first", "test.second"]);
        assert_eq!(app.mods.changes(), 1);
        app.apply(&Action::Undo).unwrap();
        assert_eq!(app.mods.active_ids(), ["test.first"]);
        let steam = app.find("Workshop mod").unwrap();
        assert!(app.mods.list(Side::Inactive).contains(&steam));

        std::fs::write(
            paths.steam_record().unwrap(),
            r#""WorkshopItemsInstalled" { "123456789" { "timeupdated" "123" } }"#,
        )
        .unwrap();
        let updated = next().mods.unwrap();
        let old = std::mem::replace(&mut app.game.as_mut().unwrap().library, updated);
        refresh(&mut app, Some(&old), false);
        assert_eq!(app.find("Workshop mod"), Some(steam));
        assert_eq!(app.mods.get(steam).unwrap().updated, Some(123));

        std::fs::remove_file(workshop.join("123456789/About/About.xml")).unwrap();
        std::fs::remove_dir(workshop.join("123456789/About")).unwrap();
        std::fs::remove_dir(workshop.join("123456789")).unwrap();
        let removed = next().mods.unwrap();
        let old = std::mem::replace(&mut app.game.as_mut().unwrap().library, removed);
        refresh(&mut app, Some(&old), false);
        assert!(app.mods.get(steam).is_none());
        crate::deps::DepGraph::build(&app.mods, app.game.as_ref(), false);
    }
}
