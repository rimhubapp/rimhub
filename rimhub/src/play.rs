//! Play checks the load order in the window and leaves process and file work to a worker.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::SystemTime;

use rimstack_core::rimworld::saves;
use rune::Waker;

use crate::app::App;
use crate::game::Game;

const BACKUPS: usize = 5;
const STARTING: &str = rimstack_core::base::translate::named("Starting RimWorld…");
const HEADLESS: &str =
    rimstack_core::base::translate::named("RimWorld can only be launched from a live window.");
type LaunchResult = Result<String, String>;

// The desktop binary has one App. Keep the pending result on its window thread so Play and
// poll share it without a lock. A second press cannot queue another backup or launch.
thread_local! {
    static PENDING: RefCell<Option<Receiver<LaunchResult>>> = const { RefCell::new(None) };
}

pub fn launch(app: &mut crate::app::App) -> Result<String, String> {
    let game = ready_game(app)?;
    let waker = live_waker(app)?;
    let mut job = Job::new(game)?;
    // Recorded for the Logs screen's launches, once the game has started.
    job.record = app
        .logs
        .store
        .clone()
        .map(|store| (store, app.mods.active_ids()));
    queue(job, SystemLauncher, waker)
}

fn ready_game(app: &App) -> Result<&Game, String> {
    let game = app.game.as_ref().ok_or_else(|| {
        crate::language::tr("Open your installed mods before launching RimWorld.")
    })?;
    if app.is_saving() {
        return Err(
            crate::language::tr("Wait for Save to finish before launching RimWorld.").into(),
        );
    }
    if app.live.outside.is_some() || app.live.unavailable {
        return Err(crate::language::tr(
            "Resolve the outside change to ModsConfig.xml before launching RimWorld.",
        )
        .into());
    }
    if app.mods.changes() != 0 {
        return Err(crate::language::tr(
            "Use Save first to keep your load order changes before launching RimWorld.",
        )
        .into());
    }
    Ok(game)
}

fn live_waker(app: &App) -> Result<Waker, String> {
    if cfg!(test) || rune::is_headless() {
        return Err(crate::language::tr(HEADLESS).into());
    }
    app.waker
        .clone()
        .ok_or_else(|| crate::language::tr(HEADLESS).into())
}

fn queue(job: Job, launcher: impl Launcher + Send + 'static, waker: Waker) -> LaunchResult {
    PENDING.with_borrow_mut(|pending| {
        if pending.is_some() {
            return Err(crate::language::tr("A RimWorld launch is already in progress.").into());
        }
        let (tx, rx) = mpsc::channel();
        let locale = crate::language::current_locale();
        std::thread::Builder::new()
            .name("rimworld-launch".into())
            .spawn(move || {
                crate::language::install(Some(locale));
                let _ = tx.send(job.run(&launcher));
                waker();
            })
            .map_err(|why| crate::tr!("Could not schedule the RimWorld launch. {}", why))?;
        *pending = Some(rx);
        Ok(crate::language::tr(STARTING).into())
    })
}

/// Land the worker's answer from the window's poll hook.
pub fn poll(app: &mut App) -> bool {
    PENDING.with_borrow_mut(|pending| {
        app.notice = match pending.as_ref().map(Receiver::try_recv) {
            // The game started: every installed mod is seen, as RimStack records a launch.
            Some(Ok(Ok(said))) => {
                crate::inactive::see_all(app);
                crate::mod_updates::launched(app);
                said
            }
            Some(Ok(Err(said))) => said,
            Some(Err(TryRecvError::Disconnected)) => {
                crate::language::tr("The RimWorld launch was interrupted.").into()
            }
            Some(Err(TryRecvError::Empty)) | None => return false,
        };
        *pending = None;
        true
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Method {
    Steam,
    Direct,
}

trait Launcher {
    fn running(&self, game: &Path, home: &Path) -> bool;
    fn start(&self, method: Method, game: &Path) -> Result<(), String>;
}

struct Job {
    game: PathBuf,
    home: PathBuf,
    saves: PathBuf,
    backups: PathBuf,
    method: Method,
    /// Where to record the launch and the load order it started with.
    record: Option<(crate::launches::Store, Vec<String>)>,
}

impl Job {
    fn new(game: &Game) -> Result<Self, String> {
        use rimstack_core::base::sandbox;
        use rimstack_core::rimworld::paths;

        let dir = game.game_dir.as_ref().ok_or(crate::language::tr(
            "RimWorld's folder was not found. Set RIMSTACK_GAME to its folder.",
        ))?;
        let (_, data) = paths::app_dirs(paths::Os::running(), &game.home, &paths::from_environment);
        if !data.is_absolute() {
            return Err(crate::language::tr(
                "Your data folder could not be found for RimWorld save backups.",
            )
            .into());
        }
        Ok(Self {
            game: dir.clone(),
            home: game.home.clone(),
            saves: game.settings_dir().join("Saves"),
            backups: data.join(crate::brand::FOLDER).join("save-backups"),
            method: launch_method(dir, sandbox::sandboxed()),
            record: None,
        })
    }

    fn run(self, launcher: &dyn Launcher) -> LaunchResult {
        let check_running = || {
            if launcher.running(&self.game, &self.home) {
                Err(crate::language::tr("RimWorld is already running.").to_owned())
            } else {
                Ok(())
            }
        };
        check_running()?;
        let mut warning = String::new();
        if let Some(newest) = saves::list(&self.saves).into_iter().next() {
            let stamp = SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_secs();
            if let Err(why) = saves::back_up(&newest.path, &self.backups, stamp, BACKUPS) {
                warning = crate::tr!(" The newest save could not be backed up. {}", why);
            }
            // A large copy can give the player time to start the game elsewhere.
            check_running()?;
        }
        launcher
            .start(self.method, &self.game)
            .map_err(|why| crate::tr!("Could not launch RimWorld. {}{}", why, warning))?;
        // Only a launch that started is recorded, as RimStack records them.
        if let Some((store, ids)) = &self.record
            && let Err(why) = store.record(ids, crate::launches::now())
        {
            eprintln!("rimhub: launch not recorded: {why}");
        }
        let said = match self.method {
            Method::Steam => "Asked Steam to launch RimWorld.",
            Method::Direct => "Started RimWorld.",
        };
        Ok(format!("{}{warning}", crate::language::tr(said)))
    }
}

fn launch_method(game: &Path, sandboxed: bool) -> Method {
    // An install can be a macOS bundle just below this directory. Workshop downloads alone
    // do not mean Steam owns the installation.
    let steam_install = game
        .ancestors()
        .any(|dir| dir.ends_with("steamapps/common"));
    if sandboxed || steam_install {
        Method::Steam
    } else {
        Method::Direct
    }
}

struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn running(&self, game: &Path, home: &Path) -> bool {
        rimstack_core::sources::maintenance::game_running(game, home)
    }

    fn start(&self, method: Method, game: &Path) -> Result<(), String> {
        match method {
            Method::Steam => start_steam(),
            Method::Direct => rimstack_core::sources::maintenance::start_game(game, "")
                .map_err(|why| why.to_string()),
        }
    }
}

fn start_steam() -> Result<(), String> {
    let uri = format!(
        "steam://rungameid/{}",
        rimstack_core::rimworld::paths::APP_ID
    );
    let status = steam_command(&uri)
        .status()
        .map_err(|why| crate::tr!("Could not open the Steam link. {}", why))?;
    if status.success() {
        Ok(())
    } else {
        Err(crate::tr!("Could not open the Steam link ({}).", status))
    }
}

/// Hands a `steam://` link to Steam without waiting for it: Rune's `open_url` only opens web
/// links, so pages the player chose to see in Steam go through the system's opener here.
pub fn open_steam_link(uri: &str) -> Result<(), String> {
    if !uri.starts_with("steam://") {
        return Err(crate::language::tr("That isn't a Steam link").into());
    }
    steam_command(uri)
        .spawn()
        .map(drop)
        .map_err(|why| crate::tr!("Could not open the Steam link. {}", why))
}

fn steam_command(uri: &str) -> std::process::Command {
    use std::process::{Command, Stdio};

    #[cfg(target_os = "windows")]
    let mut command = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = Command::new("cmd.exe");
        // START needs an empty window title when opening a protocol URI.
        command
            .args(["/D", "/C"])
            .raw_arg("start \"\"")
            .creation_flags(CREATE_NO_WINDOW);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = Command::new("xdg-open");

    command
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, FileTimes, OpenOptions};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use crate::model::Side;

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "rimhub-play-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            Self { root }
        }

        fn app(&self) -> App {
            let mut app = App::demo();
            let mut game = Game::at(self.root.join("Config/ModsConfig.xml"), Default::default());
            game.home = self.root.clone();
            game.game_dir = Some(self.root.join("RimWorld"));
            app.game = Some(game);
            app
        }

        fn job(&self) -> Job {
            Job {
                game: self.root.join("RimWorld"),
                home: self.root.clone(),
                saves: self.root.join("Saves"),
                backups: self.root.join(crate::brand::FOLDER).join("save-backups"),
                method: Method::Direct,
                record: None,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    struct FakeLauncher<F> {
        running: bool,
        start: F,
    }

    impl<F> Launcher for FakeLauncher<F>
    where
        F: Fn(Method, &Path) -> Result<(), String>,
    {
        fn running(&self, _: &Path, _: &Path) -> bool {
            self.running
        }

        fn start(&self, method: Method, game: &Path) -> Result<(), String> {
            (self.start)(method, game)
        }
    }

    #[test]
    fn made_up_mods_cannot_launch_rimworld() {
        assert_eq!(
            launch(&mut App::demo()).unwrap_err(),
            "Open your installed mods before launching RimWorld."
        );
    }

    #[test]
    fn unsaved_changes_ask_the_player_to_save_first() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        let uid = app.mods.list(Side::Inactive)[0];
        assert!(app.mods.move_to(uid, Side::Active, None));
        assert!(launch(&mut app).unwrap_err().contains("Save first"));
        assert_eq!(app.mods.changes(), 1);
        assert!(!app.game.unwrap().config.exists());
    }

    #[test]
    fn an_installed_game_stays_hands_off_headless() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        // Rune can provide a waker in an offscreen run too.
        app.waker = Some(Arc::new(|| panic!("launch is unavailable here")));
        assert_eq!(launch(&mut app), Err(HEADLESS.into()));
    }

    #[test]
    fn an_already_running_game_is_refused_before_backing_up() {
        let fixture = Fixture::new();
        let job = fixture.job();
        fs::create_dir(&job.saves).unwrap();
        fs::write(job.saves.join("Colony.rws"), "save").unwrap();
        let backups = job.backups.clone();
        let fake = FakeLauncher {
            running: true,
            start: |_: Method, _: &Path| panic!("already running"),
        };
        assert_eq!(job.run(&fake), Err("RimWorld is already running.".into()));
        assert!(!backups.exists());
    }

    #[test]
    fn play_backs_up_the_newest_save_before_launching_and_wakes_the_window() {
        let fixture = Fixture::new();
        let job = fixture.job();
        fs::create_dir(&job.saves).unwrap();
        let older = job.saves.join("A-older.rws");
        fs::write(&older, "older save").unwrap();
        OpenOptions::new()
            .write(true)
            .open(&older)
            .unwrap()
            .set_times(
                FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(60)),
            )
            .unwrap();
        fs::write(job.saves.join("Z-newest.rws"), "newest save").unwrap();
        let backups = job.backups.clone();
        let game = job.game.clone();
        let window = std::thread::current().id();
        let fake = FakeLauncher {
            running: false,
            start: move |method, game_dir: &Path| {
                assert_ne!(std::thread::current().id(), window);
                assert_eq!(method, Method::Direct);
                assert_eq!(game_dir, game);
                let copies: Vec<_> = fs::read_dir(&backups).unwrap().collect();
                assert_eq!(copies.len(), 1);
                let copy = copies.into_iter().next().unwrap().unwrap().path();
                assert_eq!(fs::read_to_string(copy).unwrap(), "newest save");
                Ok(())
            },
        };
        let (tx, rx) = mpsc::channel();
        let waker: Waker = Arc::new(move || tx.send(()).unwrap());
        assert_eq!(queue(job, fake, waker.clone()), Ok(STARTING.into()));
        let duplicate = FakeLauncher {
            running: false,
            start: |_: Method, _: &Path| panic!("launch already pending"),
        };
        assert_eq!(
            queue(fixture.job(), duplicate, waker),
            Err("A RimWorld launch is already in progress.".into())
        );
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut app = fixture.app();
        assert!(poll(&mut app));
        assert_eq!(app.notice, "Started RimWorld.");
        assert!(!poll(&mut app));
    }

    #[test]
    fn a_started_launch_is_recorded_with_its_load_order_and_a_failed_one_is_not() {
        let fixture = Fixture::new();
        let store = crate::launches::Store {
            dir: fixture.root.join(crate::brand::FOLDER),
        };
        let ids = vec!["ludeon.rimworld".to_string(), "ann.roads".to_string()];
        let failing = FakeLauncher {
            running: false,
            start: |_: Method, _: &Path| Err("no".to_string()),
        };
        let mut job = fixture.job();
        job.record = Some((store.clone(), ids.clone()));
        assert!(job.run(&failing).is_err());
        assert!(!store.file().exists(), "a failed start records nothing");
        let starting = FakeLauncher {
            running: false,
            start: |_: Method, _: &Path| Ok(()),
        };
        let mut job = fixture.job();
        job.record = Some((store.clone(), ids.clone()));
        job.run(&starting).unwrap();
        let record = rimstack_core::kept::launches::read(&store.file());
        assert_eq!(record.len(), 1);
        assert_eq!(record[0].ids, ids);
        assert_eq!(record[0].errors, None);
    }

    #[test]
    fn steam_installations_and_sandboxes_use_steam() {
        assert_eq!(
            launch_method(Path::new("Games/RimWorld"), true),
            Method::Steam
        );
        assert_eq!(
            launch_method(Path::new("Games/RimWorld"), false),
            Method::Direct
        );
        assert_eq!(
            launch_method(
                Path::new("Library/steamapps/common/RimWorld/RimWorld.app"),
                false
            ),
            Method::Steam
        );
    }
}
