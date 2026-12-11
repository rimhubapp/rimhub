//! What the window's frame keeps beyond any one screen: the messages the status bar has shown
//! (so one that's gone can be read again), the work running behind it, how the game's last start
//! went, and where to report a problem. Nothing here is ever sent anywhere.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use rimstack_core::rimworld::logs;

use crate::app::{Action, App};
use crate::language::tr;

/// RimHub's issues page, opened in the browser for the player to write in.
pub const ISSUES: &str = "https://github.com/rimhubapp/rimhub/issues";
/// Messages kept; older ones are dropped.
pub const KEPT: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    pub text: String,
    pub failed: bool,
    /// Seconds since 1970.
    pub at: u64,
    /// What the message still offers to do.
    pub offer: Option<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastStart {
    /// When the game's log was written.
    pub time: u64,
    /// How many different errors it holds.
    pub errors: usize,
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    /// Newest first.
    pub history: VecDeque<Told>,
    /// The status message last looked at, so one that stays isn't kept twice.
    seen: String,
    pub last_start: Option<LastStart>,
    /// The game's log has changed (or was never read): `poll` reads it on a thread.
    pub stale: bool,
    reading: Option<Receiver<Option<LastStart>>>,
}

/// Keeps a message. `changed` says the load order moved with it, so Undo can take it back; only
/// the newest such message offers that, since Undo takes back the newest change.
pub fn record(app: &mut App, text: &str, failed: bool, changed: bool) {
    let shell = &mut app.shell;
    // A failure isn't the status message yet: the window puts it there afterwards.
    if !failed {
        shell.seen = text.to_owned();
    }
    if changed {
        for told in &mut shell.history {
            told.offer = None;
        }
    }
    if text.is_empty() {
        return;
    }
    let offer = (changed && !failed && app.mods.can_undo()).then_some(Action::Undo);
    let at = crate::launches::now();
    match shell.history.front_mut() {
        Some(last) if last.text == text && last.failed == failed => {
            last.at = at;
            if offer.is_some() {
                last.offer = offer;
            }
        }
        _ => {
            shell.history.push_front(Told {
                text: text.to_owned(),
                failed,
                at,
                offer,
            });
            shell.history.truncate(KEPT);
        }
    }
}

/// Keeps a message a background job left in the status bar.
pub fn record_new(app: &mut App) {
    if app.notice == app.shell.seen {
        return;
    }
    let notice = app.notice.clone();
    app.shell.seen = notice.clone();
    // A failed action was kept as one already.
    if app.shell.history.front().is_none_or(|t| t.text != notice) {
        record(app, &notice, false, false);
    }
}

/// The work running behind the window, in words.
pub fn tasks(app: &App) -> Vec<String> {
    let downloading = app.downloads.entries.iter().any(|e| e.state.running());
    [
        (app.is_saving(), "Saving the load order"),
        (downloading, "Downloading mods"),
        (app.live.is_rereading(), "Reading the mod folders"),
        (app.saves.is_reading(), "Reading the saves"),
        (app.stats.is_reading(), "Reading the saves for Stats"),
        (app.saves.backing.is_some(), "Backing up the newest save"),
        (app.logs.is_reading(), "Reading a log"),
        (app.rentry.busy(), "Waiting for Rentry.co"),
        (
            app.steamcmd.busy() && app.steamcmd.found == Some(false),
            "Installing SteamCMD",
        ),
        (app.find.is_running(), "Searching the mod files"),
        (app.textures.is_running(), "Working on textures"),
        (app.community.is_fetching(), "Downloading community data"),
        (
            app.mod_updates.remote.checking(),
            "Checking for mod updates",
        ),
    ]
    .into_iter()
    .filter(|(running, _)| *running)
    .map(|(_, what)| tr(what).to_owned())
    .collect()
}

fn read_last_start(settings: PathBuf) -> Option<LastStart> {
    let path = logs::files(&settings).into_iter().next()?;
    let time = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let text = logs::read(&path).ok()?;
    Some(LastStart {
        time,
        errors: logs::errors(&text).len(),
    })
}

pub fn poll(app: &mut App) -> bool {
    if app.shell.stale
        && app.shell.reading.is_none()
        && let Some(game) = &app.game
    {
        let settings = game.settings_dir();
        let waker = app.waker.clone();
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(read_last_start(settings));
            if let Some(wake) = waker {
                wake();
            }
        });
        app.shell.stale = false;
        app.shell.reading = Some(receive);
    }
    let Some(found) = app.shell.reading.as_ref().and_then(|rx| rx.try_recv().ok()) else {
        return false;
    };
    app.shell.reading = None;
    app.shell.last_start = found;
    true
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        // Opening and closing leave the status bar saying what it said.
        Action::NoticesOpen => {
            app.shell.open = true;
            Ok(app.notice.clone())
        }
        Action::NoticesClose => {
            app.shell.open = false;
            Ok(app.notice.clone())
        }
        Action::NoticesClear => {
            app.shell.history.clear();
            app.shell.seen.clear();
            Ok(String::new())
        }
        Action::ReportProblem => {
            app.opening
                .push(crate::info::Opening::Page(ISSUES.to_owned()));
            Ok(tr("Opening the problem reports page in your browser").into())
        }
        Action::LastStartOpen => {
            app.shell.open = false;
            app.show(crate::layout::Screen::Logs);
            app.pick_log(crate::launches::Pick::Last)
        }
        _ => Err(tr("Not a window action").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Side;

    #[test]
    fn messages_are_kept_bounded_and_the_newest_change_offers_undo() {
        let mut a = App::demo();
        let uid = a.mods.list(Side::Inactive)[0];
        let name = format!("#{uid}");
        a.apply(&Action::Activate { name: name.clone() }).unwrap();
        assert_eq!(a.shell.history[0].offer, Some(Action::Undo));
        a.apply(&Action::Deactivate { name }).unwrap();
        let offering = a.shell.history.iter().filter(|t| t.offer.is_some());
        assert_eq!(offering.count(), 1);
        assert!(a.apply(&Action::ModsReread).is_err());
        assert!(a.shell.history[0].failed);
        // A background job's message is kept once, however often the window looks.
        a.notice = "Something finished".into();
        a.poll();
        a.poll();
        let finished = |t: &&Told| t.text == "Something finished";
        assert_eq!(a.shell.history.iter().filter(finished).count(), 1);
        for n in 0..KEPT + 10 {
            record(&mut a, &format!("message {n}"), false, false);
        }
        assert_eq!(a.shell.history.len(), KEPT);
        a.apply(&Action::NoticesOpen).unwrap();
        assert!(a.shell.open);
        a.apply(&Action::NoticesClear).unwrap();
        a.apply(&Action::NoticesClose).unwrap();
        assert!(a.shell.history.is_empty() && !a.shell.open);
    }

    #[test]
    fn reporting_a_problem_only_opens_the_issues_page() {
        let mut a = App::demo();
        a.apply(&Action::ReportProblem).unwrap();
        assert_eq!(a.opening, [crate::info::Opening::Page(ISSUES.to_owned())]);
    }

    #[test]
    fn the_last_starts_errors_are_counted_from_the_games_log() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Player.log"),
            "Hello\nNullReferenceException: Object reference not set\n  at A.B ()\n\nHello\n",
        )
        .unwrap();
        let read = read_last_start(dir.path().to_path_buf()).unwrap();
        assert_eq!(read.errors, 1);
        assert_eq!(read_last_start(dir.path().join("nothing")), None);
        let mut a = App::demo();
        a.apply(&Action::LastStartOpen).unwrap();
        assert_eq!(a.screen, crate::layout::Screen::Logs);
        assert!(a.logs.loaded.is_some());
    }
}
