//! How downloads hook into the rest of the app: which downloader a run gets, `--describe`, and
//! the `downloads` scene.

use crate::language::tr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::{
    Downloader, Downloads, Fake, Found, Job, Kind, Landed, Real, State, Unsubscribed, Update,
    default_file,
};
use crate::app::{Action, App};

/// A downloader that only says why there isn't one, so a real game never gets made-up mods.
pub struct Unavailable(pub String);

impl Downloader for Unavailable {
    fn look_up(&self, _: &[String]) -> Result<Vec<Found>, String> {
        Err(self.0.clone())
    }

    fn fetch(
        &self,
        _: &Job,
        _: &(dyn Fn(Update) + Sync),
        _: &AtomicBool,
    ) -> Result<Landed, String> {
        Err(self.0.clone())
    }

    fn unsubscribe(&self, _: &[String]) -> Unsubscribed {
        Unsubscribed::refused(self.0.clone())
    }
}

/// After a restart: finished rows find their mod again by package ID.
pub fn relink(s: &mut App) {
    let found: Vec<(usize, Option<u32>)> = s
        .downloads
        .entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e.kind {
            // By its Workshop folder, never a local copy with the same package ID: a row tried
            // again hides its mod while it runs.
            Kind::Unsubscribe => Some((i, crate::unsubscribe::installed_from(s, &e.source))),
            _ if e.state == State::Done && !e.package_id.is_empty() => {
                Some((i, s.find(&e.package_id)))
            }
            _ => None,
        })
        .collect();
    for (i, uid) in found {
        s.downloads.entries[i].uid = uid;
    }
}

/// Sets downloads up for this run.
///
/// - Made-up mods: the fake, paced in the window so progress shows, instant headless.
/// - An installed game in the window: the real downloader, its queue kept in the app's folder.
/// - An installed game headless: nothing downloads and nothing is kept; headless runs never use
///   the network or write outside the temp folder.
pub fn attach(s: &mut App, headless: bool) {
    let installed = s
        .game
        .as_ref()
        .map(|game| game.library.ids().map(|(_, m)| m.folder.clone()).collect());
    let Some(installed) = installed else {
        if !headless {
            s.downloads = Downloads::new(Arc::new(Fake::paced()));
        }
        return;
    };
    // Only a window builds the real one, so headless runs never look on the disk for it.
    let real = (!headless)
        .then(|| Real::detect(&s.settings.prefs.folders.overrides()))
        .flatten();
    let backend: Arc<dyn Downloader> = match (headless, real) {
        (false, Some(real)) => Arc::new(real),
        (true, _) => Arc::new(Unavailable(
            tr("Downloads run only in the window: headless runs never use the network").into(),
        )),
        (false, None) => Arc::new(Unavailable(
            tr("There's no folder to keep downloads in: the system's config folder isn't known")
                .into(),
        )),
    };
    s.downloads = Downloads::new(backend);
    s.downloads.installed = installed;
    if !headless {
        s.downloads.background_writes = true;
        if let Some(file) = default_file() {
            s.downloads.keep_in(file);
        }
        relink(s);
    }
}

/// The queue in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let d = &s.downloads;
    serde_json::json!({
        "section": d.section,
        "pasted": d.pasted,
        "not_understood": d.not_understood,
        "looking_up": d.is_looking_up(),
        "look_up_error": d.look_up_error,
        "running": d.is_busy(),
        "waiting_to_resume": !d.started && d.count(|st| *st == State::Queued) > 0,
        "queue": d.entries.iter().map(|e| serde_json::json!({
            "id": e.id, "kind": e.kind, "title": e.title, "source": e.source,
            "state": e.state, "note": e.note, "uid": e.uid,
        })).collect::<Vec<_>>(),
    })
}

/// The `downloads` scene: a queue in every state, and a fresh paste showing what it understood.
/// All from the fake; the two rows still running are set by hand, as a snapshot mid-download.
pub fn scene(s: &mut App) {
    let run = |s: &mut App, a: Action| {
        let _ = s.apply(&a);
    };
    run(
        s,
        Action::Screen {
            screen: crate::layout::Screen::Downloads,
        },
    );
    run(
        s,
        Action::DownloadsPaste {
            text: "https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\n\
                   https://github.com/ann/Roads 2009463013\n\
                   https://steamcommunity.com/sharedfiles/filedetails/?id=2009463001"
                .into(),
        },
    );
    run(s, Action::DownloadsStart);
    let d = &mut s.downloads;
    let n = d.entries.len();
    if n >= 2 {
        d.entries[n - 2].state = State::Downloading {
            progress: Some(0.62),
        };
        d.entries[n - 1].state = State::Queued;
        for e in &mut d.entries[n - 2..] {
            e.note.clear();
            e.uid = None;
        }
    }
    d.revision += 1;
    run(
        s,
        Action::DownloadsPaste {
            text: "2009463077, 1884025115 1884025115 2009463404 \
                   https://github.com/ann/Bridges.git hello"
                .into(),
        },
    );
}
