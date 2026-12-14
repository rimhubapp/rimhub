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
    let prefs = &app.settings.prefs;
    let mut job = Job::new(game, prefs.launch_directly, prefs.launch_arguments.clone())?;
    // Recorded for the Logs screen's launches, once the game has started. A round of a mod hunt
    // isn't: it plays a list the player never chose, as RimStack's rounds aren't recorded.
    if app.hunt.is_none() {
        record_saved_order(app, game, &mut job);
    }
    queue(job, SystemLauncher, waker)
}

// Play can explicitly bypass a draft. Only the on-disk order belongs in launch history.
fn record_saved_order(app: &App, game: &Game, job: &mut Job) {
    job.record = app
        .logs
        .store
        .clone()
        .map(|store| (store, game.saved_ids.clone()));
    job.versions = app
        .mods
        .saved()
        .iter()
        .filter_map(|&u| app.mods.get(u))
        .map(|m| (crate::model::rule_key(m), m.version.clone()))
        .collect();
}
const RESUME_ID: &str = "rimhub.resume";
pub fn has_resume(app: &App) -> bool {
    app.game.as_ref().is_some_and(|game| {
        game.library.game_version.starts_with("1.7.")
            && game
                .saved_ids
                .iter()
                .any(|id| id.eq_ignore_ascii_case(RESUME_ID))
    })
}

fn same_order(ids: &[String], saved: &[String]) -> bool {
    let order = |list: &[String]| {
        list.iter()
            .filter(|id| !id.eq_ignore_ascii_case(RESUME_ID))
            .map(|id| id.to_ascii_lowercase())
            .collect::<Vec<_>>()
    };
    let expected = order(ids);
    !expected.is_empty() && expected == order(saved)
}

pub fn resume(app: &mut App, file: &str) -> LaunchResult {
    use crate::language::tr;
    let game = ready_game(app)?;
    if !has_resume(app) {
        return Err(tr("Enable RimHub Resume in RimWorld 1.7 first").into());
    }
    if app.live.running || app.hunt.is_some() || app.in_the_way().count() != 0 {
        return Err(tr("Close the game and resolve pending changes before resuming").into());
    }
    let save = app
        .saves
        .read
        .as_ref()
        .and_then(|r| r.saves.iter().find(|s| s.file == file))
        .ok_or_else(|| tr("Refresh Saves before resuming"))?;
    let path = save.path.clone().ok_or_else(|| tr("No local save file"))?;
    let header = save
        .header
        .as_ref()
        .map_err(|_| tr("The save could not be read"))?;
    if !same_order(&header.mod_ids, &game.saved_ids)
        || !header
            .game_version
            .as_ref()
            .is_some_and(|v| v.starts_with("1.7."))
    {
        return Err(tr("Review the game version and mod order before resuming").into());
    }
    let prefs = &app.settings.prefs;
    let mut job = Job::new(game, prefs.launch_directly, prefs.launch_arguments.clone())?;
    record_saved_order(app, game, &mut job);
    job.resume = Some(Resume {
        path,
        modified: save.modified,
        bytes: save.bytes,
        config: game.config.clone(),
        ids: game.saved_ids.clone(),
    });
    queue(job, SystemLauncher, live_waker(app)?)
}

struct Resume {
    path: PathBuf,
    modified: u64,
    bytes: u64,
    config: PathBuf,
    ids: Vec<String>,
}

impl Resume {
    fn argument(&self, saves: &Path, arguments: &str) -> Result<String, String> {
        use crate::language::tr;
        use sha2::{Digest, Sha256};
        let changed = || tr("The save or load order changed. Refresh before resuming.").to_owned();
        let args = arguments.to_ascii_lowercase();
        if ["quicktest", "savedatafolder", "rimhub-resume"]
            .iter()
            .any(|s| args.contains(s))
            || saves.join("autostart.rws").try_exists().unwrap_or(true)
        {
            return Err(
                tr("Another startup option or autostart save conflicts with Resume").into(),
            );
        }
        let file = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(changed)?;
        if self.path.parent() != Some(saves) || !file.to_ascii_lowercase().ends_with(".rws") {
            return Err(changed());
        }
        let meta = self.path.symlink_metadata().map_err(|_| changed())?;
        if !meta.is_file()
            || meta.len() != self.bytes
            || meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                != Some(self.modified)
        {
            return Err(changed());
        }
        let header = saves::read_header(&self.path).map_err(|_| changed())?;
        if !same_order(&header.mod_ids, &self.ids)
            || !header.game_version.is_some_and(|v| v.starts_with("1.7."))
        {
            return Err(changed());
        }
        let mut reader = std::fs::File::open(&self.path).map_err(|_| changed())?;
        let mut hash = Sha256::new();
        let mut buf = [0u8; 65536];
        loop {
            let n = std::io::Read::read(&mut reader, &mut buf).map_err(|_| changed())?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        if rimstack_core::rimworld::modsconfig::read(&self.config)
            .map_err(|_| changed())?
            .active
            != self.ids
        {
            return Err(changed());
        }
        let mut token = String::from("-rimhub-resume=");
        use std::fmt::Write as _;
        for byte in Sha256::digest(file.as_bytes())
            .iter()
            .chain(hash.finalize().iter())
        {
            write!(token, "{byte:02X}").expect("writing a string");
        }
        Ok(token)
    }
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
    // Unsaved changes don't stop it: the game reads the saved file, so "Play with the saved
    // list" starts it as it is on disk. Play itself asks first (`before_play`).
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
    fn start(&self, method: Method, game: &Path, arguments: &str) -> Result<(), String>;
}

/// Where RimHub keeps its copies of saves.
pub fn save_backups(home: &Path) -> Result<PathBuf, String> {
    use rimstack_core::rimworld::paths;
    let (_, data) = paths::app_dirs(paths::Os::running(), home, &paths::from_environment);
    if !data.is_absolute() {
        return Err(crate::language::tr(
            "Your data folder could not be found for RimWorld save backups.",
        )
        .into());
    }
    Ok(data.join(crate::brand::FOLDER).join("save-backups"))
}

fn now_stamp() -> u64 {
    SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
}

/// `Action::SaveBackUp`: the copy Play makes, on request, off the UI thread.
pub fn back_up_newest(app: &mut crate::app::App) -> Result<String, String> {
    use crate::language::tr;
    let game = app
        .game
        .as_ref()
        .ok_or_else(|| tr("The made-up mods have no saves to back up").to_owned())?;
    if app.saves.backing.is_some() {
        return Err(tr("Already backing up the newest save").into());
    }
    let saves_dir = game.settings_dir().join("Saves");
    let backups = match &app.saves.backups_at {
        Some(at) => at.clone(),
        None => save_backups(&game.home)?,
    };
    let waker = app.waker.clone();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let said = match saves::list(&saves_dir).into_iter().next() {
            None => Err(crate::language::tr("There's no save to back up yet").to_owned()),
            Some(newest) => saves::back_up(&newest.path, &backups, now_stamp(), BACKUPS)
                .map(|copy| {
                    let name = copy.file_name().unwrap_or_default().to_string_lossy();
                    crate::tr!("Backed up the newest save as {}", name)
                })
                .map_err(|why| crate::tr!("The newest save could not be backed up. {}", why)),
        };
        let _ = send.send(said);
        if let Some(wake) = waker {
            wake();
        }
    });
    app.saves.backing = Some(receive);
    Ok(tr("Backing up the newest save…").into())
}

pub fn poll_backup(app: &mut crate::app::App) -> bool {
    let Some(said) = app.saves.backing.as_ref().and_then(|rx| rx.try_recv().ok()) else {
        return false;
    };
    app.saves.backing = None;
    app.notice = said.unwrap_or_else(|why| why);
    true
}

struct Job {
    resume: Option<Resume>,
    game: PathBuf,
    home: PathBuf,
    saves: PathBuf,
    backups: PathBuf,
    method: Method,
    /// Given to the game, as in Steam's launch options.
    arguments: String,
    /// Where to record the launch and the load order it started with.
    record: Option<(crate::launches::Store, Vec<String>)>,
    /// The active mods' `modVersion`s (folded id, version), kept with the launch.
    versions: Vec<(String, String)>,
}

impl Job {
    fn new(game: &Game, directly: Option<bool>, arguments: String) -> Result<Self, String> {
        use rimstack_core::base::sandbox;

        let dir = game.game_dir.as_ref().ok_or(crate::language::tr(
            "RimWorld's folder was not found. Set RIMSTACK_GAME to its folder.",
        ))?;
        let backups = save_backups(&game.home)?;
        Ok(Self {
            resume: None,
            game: dir.clone(),
            home: game.home.clone(),
            saves: game.settings_dir().join("Saves"),
            backups,
            method: launch_method(sandbox::sandboxed(), chosen_or_guessed(directly, Some(dir))),
            arguments,
            record: None,
            versions: Vec::new(),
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
            let stamp = now_stamp();
            if let Err(why) = saves::back_up(&newest.path, &self.backups, stamp, BACKUPS) {
                warning = crate::tr!(" The newest save could not be backed up. {}", why);
            }
            // A large copy can give the player time to start the game elsewhere.
            check_running()?;
        }
        let mut arguments = self.arguments;
        if let Some(resume) = self.resume {
            let token = resume.argument(&self.saves, &arguments)?;
            if !warning.is_empty() {
                return Err(warning);
            }
            arguments = format!("{} {}", arguments.trim(), token).trim().to_string();
            check_running()?;
        }
        launcher
            .start(self.method, &self.game, &arguments)
            .map_err(|why| crate::tr!("Could not launch RimWorld. {}{}", why, warning))?;
        // Only a launch that started is recorded, as RimStack records them.
        if let Some((store, ids)) = &self.record
            && let Err(why) =
                store.record_with_versions(ids, &self.versions, crate::launches::now())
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

/// Whether Play starts the game's own program rather than asking Steam to: as chosen in Settings.
pub fn launches_directly(app: &App) -> bool {
    let dir = app.game.as_ref().and_then(|game| game.game_dir.as_deref());
    chosen_or_guessed(app.settings.prefs.launch_directly, dir)
}

/// The player's choice, or until they make one, a guess from where the game is: an install
/// outside `steamapps/common` isn't Steam's (a DRM-free copy), so asking Steam would fail.
/// An install can be a macOS bundle just below that directory. Workshop downloads alone do not
/// mean Steam owns the installation.
fn chosen_or_guessed(chosen: Option<bool>, game: Option<&Path>) -> bool {
    chosen.unwrap_or_else(|| {
        game.is_some_and(|dir| !dir.ancestors().any(|up| up.ends_with("steamapps/common")))
    })
}

/// Steam unless Play starts the game's own program; a Flatpak's sandbox can
/// only ask Steam, whatever the setting says (RimStack's `through_steam`).
fn launch_method(sandboxed: bool, directly: bool) -> Method {
    if sandboxed || !directly {
        Method::Steam
    } else {
        Method::Direct
    }
}

/// The text as JavaScript's `encodeURIComponent` gives it: Steam reads the launch arguments of a
/// `steam://run` address that way.
fn uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => out.push(char::from(byte)),
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => {
                out.push(char::from(byte))
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The address that asks Steam to start the game, with `arguments` as its launch options.
fn steam_address(arguments: &str) -> String {
    let app = rimstack_core::rimworld::paths::APP_ID;
    match arguments.trim() {
        "" => format!("steam://rungameid/{app}"),
        given => format!("steam://run/{app}//{}/", uri_component(given)),
    }
}

struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn running(&self, game: &Path, home: &Path) -> bool {
        rimstack_core::sources::maintenance::game_running(game, home)
    }

    fn start(&self, method: Method, game: &Path, arguments: &str) -> Result<(), String> {
        match method {
            Method::Steam => start_steam(arguments),
            Method::Direct => rimstack_core::sources::maintenance::start_game(game, arguments)
                .map_err(|why| why.to_string()),
        }
    }
}

fn start_steam(arguments: &str) -> Result<(), String> {
    let uri = steam_address(arguments);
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
                resume: None,
                game: self.root.join("RimWorld"),
                home: self.root.clone(),
                saves: self.root.join("Saves"),
                backups: self.root.join(crate::brand::FOLDER).join("save-backups"),
                method: Method::Direct,
                arguments: String::new(),
                record: None,
                versions: Vec::new(),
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
        F: Fn(Method, &Path, &str) -> Result<(), String>,
    {
        fn running(&self, _: &Path, _: &Path) -> bool {
            self.running
        }

        fn start(&self, method: Method, game: &Path, arguments: &str) -> Result<(), String> {
            (self.start)(method, game, arguments)
        }
    }

    #[test]
    fn resume_token_binds_the_filename_and_content_and_refuses_external_changes() {
        let f = Fixture::new();
        let dir = f.root.join("Saves");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("Demo.rws");
        let xml = "<savegame><meta><gameVersion>1.7.5028</gameVersion><modIds><li>core</li></modIds></meta></savegame>";
        fs::write(&path, xml).unwrap();
        let config = f.root.join("ModsConfig.xml");
        fs::write(&config,"<ModsConfigData><version>1.7.5028</version><activeMods><li>core</li><li>rimhub.resume</li></activeMods></ModsConfigData>").unwrap();
        let selected = saves::list(&dir).remove(0);
        let req = Resume {
            path,
            modified: selected.modified,
            bytes: selected.bytes,
            config,
            ids: vec!["core".into(), RESUME_ID.into()],
        };
        let arg = req.argument(&dir, "").unwrap();
        assert_eq!(
            arg,
            "-rimhub-resume=434D480E6DF826FCE680F2ADECAA1A6ECC5B85B0422E04927CE846A9B9BD81169FCB76143B253C54AA2C10A2CA1F067EF48DAD933D8C2CD4E152F876277E6588"
        );
        assert!(req.argument(&dir, "-quicktest").is_err());
        fs::write(&req.config, "<ModsConfigData/>").unwrap();
        assert!(req.argument(&dir, "").is_err());
    }

    #[test]
    fn resume_checks_order_ignoring_only_the_bridge() {
        let a = vec!["a".into(), "B".into()];
        assert!(same_order(&a, &["a".into(), RESUME_ID.into(), "b".into()]));
        assert!(!same_order(&a, &["B".into(), "a".into()]));
        assert!(!same_order(&a, &["a".into()]));
        assert!(!same_order(&[], &[]));
        assert!(
            App::demo()
                .apply(&crate::app::Action::ResumeSave {
                    file: "test".into()
                })
                .is_err()
        );
    }

    #[test]
    fn made_up_mods_cannot_launch_rimworld() {
        assert_eq!(
            launch(&mut App::demo()).unwrap_err(),
            "Open your installed mods before launching RimWorld."
        );
    }

    #[test]
    fn unsaved_changes_do_not_stop_a_launch_that_plays_the_saved_list() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        app.waker = Some(Arc::new(|| panic!("launch is unavailable here")));
        let uid = app.mods.list(Side::Inactive)[0];
        assert!(app.mods.move_to(uid, Side::Active, None));
        app.logs.store = Some(crate::launches::Store {
            dir: std::path::PathBuf::new(),
        });
        let mut job = fixture.job();
        let game = app.game.as_ref().unwrap();
        record_saved_order(&app, game, &mut job);
        assert_eq!(job.record.unwrap().1, game.saved_ids);
        assert_eq!(job.versions.len(), app.mods.saved().len());
        // It gets as far as the window check: nothing about the unsaved change refuses it.
        assert_eq!(launch(&mut app), Err(HEADLESS.into()));
        assert_eq!(app.mods.changes(), 1);
        assert!(!app.game.unwrap().config.exists(), "nothing is written");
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
            start: |_: Method, _: &Path, _: &str| panic!("already running"),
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
            start: move |method, game_dir: &Path, _: &str| {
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
            start: |_: Method, _: &Path, _: &str| panic!("launch already pending"),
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
            start: |_: Method, _: &Path, _: &str| Err("no".to_string()),
        };
        let mut job = fixture.job();
        job.record = Some((store.clone(), ids.clone()));
        assert!(job.run(&failing).is_err());
        assert!(!store.file().exists(), "a failed start records nothing");
        let starting = FakeLauncher {
            running: false,
            start: |_: Method, _: &Path, _: &str| Ok(()),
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
    fn steam_starts_the_game_in_a_flatpak_whatever_the_setting_says() {
        assert_eq!(launch_method(false, false), Method::Steam);
        assert_eq!(launch_method(false, true), Method::Direct);
        assert_eq!(launch_method(true, false), Method::Steam);
        assert_eq!(launch_method(true, true), Method::Steam);
    }

    #[test]
    fn until_the_player_chooses_only_a_steam_install_is_started_through_steam() {
        let steam = Path::new("/home/a/.steam/steamapps/common/RimWorld");
        let drm_free = Path::new("/home/a/Games/RimWorld");
        assert!(!chosen_or_guessed(None, Some(steam)));
        assert!(chosen_or_guessed(None, Some(drm_free)));
        assert!(!chosen_or_guessed(None, None));
        assert!(chosen_or_guessed(Some(true), Some(steam)));
        assert!(!chosen_or_guessed(Some(false), Some(drm_free)));
    }

    #[test]
    fn steam_is_given_the_arguments_as_a_browser_would_encode_them() {
        assert_eq!(steam_address("  "), "steam://rungameid/294100");
        assert_eq!(
            steam_address("-logfile /tmp/a b.txt é"),
            "steam://run/294100//-logfile%20%2Ftmp%2Fa%20b.txt%20%C3%A9/"
        );
    }

    #[test]
    fn the_launch_arguments_reach_the_start() {
        let fixture = Fixture::new();
        let mut job = fixture.job();
        job.arguments = "-popupwindow".into();
        let fake = FakeLauncher {
            running: false,
            start: |method: Method, _: &Path, arguments: &str| {
                assert_eq!(method, Method::Direct);
                assert_eq!(arguments, "-popupwindow");
                Ok(())
            },
        };
        assert_eq!(job.run(&fake), Ok("Started RimWorld.".into()));
    }
}
