//! Whether RimHub has SteamCMD, and installing it with core's installer into RimHub's own folder
//! (nowhere else) after the player has been told and has pressed Install.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use rimstack_core::sources::redownload;

use crate::app::{Action, App};
use crate::language::tr;
use crate::tr;

/// Valve's page on SteamCMD, for systems it isn't installed on from here.
pub const INSTRUCTIONS: &str = "https://developer.valvesoftware.com/wiki/SteamCMD";

type Install = fn(&Path) -> Result<PathBuf, String>;

fn with_core(dir: &Path) -> Result<PathBuf, String> {
    redownload::install(dir).map_err(|e| e.to_string())
}

enum Done {
    Looked(bool),
    Installed(Result<PathBuf, String>),
}

pub struct State {
    /// RimHub's own folder; `None` for made-up mods and headless runs, where nothing is
    /// looked for or installed.
    pub dir: Option<PathBuf>,
    pub install: Install,
    /// `None` until looked for.
    pub found: Option<bool>,
    pub asking: bool,
    busy: Option<Receiver<Done>>,
}

impl Default for State {
    fn default() -> Self {
        State {
            dir: None,
            install: with_core,
            found: None,
            asking: false,
            busy: None,
        }
    }
}

impl State {
    pub fn busy(&self) -> bool {
        self.busy.is_some()
    }

    /// Core installs it on Windows and Linux only.
    pub fn installable() -> bool {
        cfg!(any(windows, target_os = "linux"))
    }
}

fn start(app: &mut App, job: impl FnOnce() -> Done + Send + 'static) {
    let waker = app.waker.clone();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(job());
        if let Some(wake) = waker {
            wake();
        }
    });
    app.steamcmd.busy = Some(receive);
}

pub fn attach(app: &mut App, headless: bool) {
    app.steamcmd = State::default();
    if app.game.is_some()
        && !headless
        && let Some(dir) = crate::downloads::own_folder()
    {
        app.steamcmd.dir = Some(dir.clone());
        start(app, move || {
            Done::Looked(redownload::steamcmd(&dir).is_some())
        });
    }
}

pub fn poll(app: &mut App) -> bool {
    let Some(done) = app.steamcmd.busy.as_ref().and_then(|rx| rx.try_recv().ok()) else {
        return false;
    };
    app.steamcmd.busy = None;
    match done {
        Done::Looked(found) => app.steamcmd.found = Some(found),
        Done::Installed(Ok(_)) => {
            app.steamcmd.found = Some(true);
            app.notice = tr("SteamCMD is installed").into();
        }
        Done::Installed(Err(why)) => app.notice = tr!("SteamCMD wasn't installed. {}", why),
    }
    true
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    let ready = |app: &App| -> Result<PathBuf, String> {
        if app.steamcmd.busy() {
            return Err(tr("SteamCMD is still being looked after").into());
        }
        if app.steamcmd.found == Some(true) {
            return Err(tr("SteamCMD is installed already").into());
        }
        if !State::installable() {
            return Err(tr("SteamCMD isn't installed from here on this system").into());
        }
        app.steamcmd
            .dir
            .clone()
            .ok_or_else(|| tr("SteamCMD is only installed for your installed game").into())
    };
    match action {
        Action::SteamCmdAsk => {
            ready(app)?;
            app.steamcmd.asking = true;
            Ok(tr("Press Install to download SteamCMD from Valve").into())
        }
        Action::SteamCmdCancel => {
            app.steamcmd.asking = false;
            Ok(String::new())
        }
        Action::SteamCmdInstall => {
            if !app.steamcmd.asking {
                return Err(tr("Choose Install SteamCMD first").into());
            }
            let dir = ready(app)?;
            let install = app.steamcmd.install;
            app.steamcmd.asking = false;
            start(app, move || Done::Installed(install(&dir)));
            Ok(tr("Installing SteamCMD…").into())
        }
        Action::SteamCmdHelp => {
            app.opening
                .push(crate::info::Opening::Page(INSTRUCTIONS.to_owned()));
            Ok(tr("Opening Valve's SteamCMD page in your browser").into())
        }
        _ => Err(tr("Not a window action").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn fake(dir: &Path) -> Result<PathBuf, String> {
        Ok(dir.join("steamcmd"))
    }

    #[test]
    fn installing_waits_for_a_press_after_the_question() {
        let mut a = App::demo();
        assert!(a.apply(&Action::SteamCmdAsk).is_err(), "made-up mods");
        let dir = tempfile::tempdir().unwrap();
        a.steamcmd.dir = Some(dir.path().to_path_buf());
        a.steamcmd.install = fake;
        a.steamcmd.found = Some(false);
        assert!(a.apply(&Action::SteamCmdInstall).is_err());
        if !State::installable() {
            return;
        }
        a.apply(&Action::SteamCmdAsk).unwrap();
        a.apply(&Action::SteamCmdCancel).unwrap();
        assert!(a.apply(&Action::SteamCmdInstall).is_err());
        a.apply(&Action::SteamCmdAsk).unwrap();
        a.apply(&Action::SteamCmdInstall).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while a.steamcmd.busy() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
            a.poll();
        }
        assert_eq!(a.steamcmd.found, Some(true));
        assert!(a.apply(&Action::SteamCmdAsk).is_err(), "already there");
        a.apply(&Action::SteamCmdHelp).unwrap();
        assert_eq!(
            a.opening,
            [crate::info::Opening::Page(INSTRUCTIONS.to_owned())]
        );
    }
}
