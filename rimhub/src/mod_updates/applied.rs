//! Updates the player applied, in the journal (History's "What RimHub changed"), and a Git pull
//! taken back.
//!
//! - Every applied update is a journal entry: the mod, the source, and old → new (a Workshop
//!   mod's time updated, or a Git commit). A Steam update and a SteamCMD download again are only
//!   recorded (`History::log`): Steam owns its folder, and SteamCMD's copy has no older one kept.
//! - A Git pull is noted with the commit the checkout was on (`History::note`), and can be taken
//!   back. The take-back resets the checkout to that commit only while the checkout has no
//!   changes of its own and is still on the commit the pull left; otherwise it refuses with a
//!   sentence and changes nothing. It runs on a thread, and the entry is marked taken back only
//!   when that job has worked.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};

use rimstack_core::sources::git;
use serde::{Deserialize, Serialize};

use super::remote::Available;
use crate::app::App;
use crate::downloads::{Kind, Pulled};
use crate::history::Entry;
use crate::language::tr;
use crate::tr;

/// The journal kind the take-back is registered for (`journal_writers` in `app.rs`).
pub const JOURNAL: &str = "mod-updates";

/// What a pull's take-back needs, in the entry's `undo`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Undo {
    folder: PathBuf,
    /// The commit before the pull, to go back to; and the one the pull left, to check against.
    from: String,
    to: String,
    /// A made-up mod's pull: nothing on disk to reset.
    #[serde(default)]
    made_up: bool,
}

/// What the take-back thread found: the entry, its sentence, and whether it worked.
pub struct Taken {
    id: u64,
    said: Result<String, String>,
}

/// A time as the player reads it: local, to the minute.
pub fn stamp(secs: u64) -> String {
    i64::try_from(secs)
        .ok()
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map_or_else(String::new, |at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// Writes an applied update in the journal.
pub fn log(
    app: &mut App,
    kind: Kind,
    title: &str,
    by_steam: bool,
    row: Option<&Available>,
    pulled: Option<Pulled>,
) {
    let from_to = |row: &Available| format!("{} → {}", stamp(row.have), stamp(row.now));
    if kind == Kind::Git {
        let Some(pulled) = pulled else {
            app.history
                .log(JOURNAL, "download", tr!("Pulled {} from Git", title));
            you_updated(app, title, row, None, "");
            return;
        };
        let moved = format!("{} → {}", short(&pulled.from), short(&pulled.to));
        let folder = pulled.folder.clone();
        let what = tr!(
            "Pulled {} from Git: {} → {}",
            title,
            short(&pulled.from),
            short(&pulled.to)
        );
        let undo = Undo {
            folder: pulled.folder,
            from: pulled.from,
            to: pulled.to,
            made_up: app.game.is_none(),
        };
        let undo = serde_json::to_value(undo).unwrap_or_default();
        app.history.note(JOURNAL, "download", what, undo);
        you_updated(app, title, row, Some(&folder), &moved);
        return;
    }
    let what = match (by_steam, row) {
        (true, Some(row)) => tr!(
            "Asked Steam to update {} (Workshop): {}",
            title,
            from_to(row)
        ),
        (true, None) => tr!("Asked Steam to update {} (Workshop)", title),
        (false, Some(row)) => tr!("Updated {} with SteamCMD: {}", title, from_to(row)),
        (false, None) => tr!("Downloaded {} again with SteamCMD", title),
    };
    app.history.log(JOURNAL, "download", what);
    let moved = row.map(from_to).unwrap_or_default();
    you_updated(app, title, row, None, &moved);
}

/// The hub's "You updated X, old → new": already read, since the
/// player did it, and about the mod so its row can show it in the list. An update whose mod can't
/// be found has nothing to be linked to and leaves no item.
fn you_updated(
    app: &mut App,
    title: &str,
    row: Option<&Available>,
    folder: Option<&Path>,
    moved: &str,
) {
    let from_row = || {
        let installed = app.game.as_ref()?.library.get(row?.mod_id?)?;
        installed.key()
    };
    let from_folder = || {
        let folder = folder?;
        app.game
            .as_ref()?
            .library
            .installed
            .iter()
            .find(|m| m.path == folder)?
            .key()
    };
    let from_name = || {
        let m = app.mods.get(app.find(title)?)?;
        (!m.id.is_empty()).then(|| rimstack_core::rimworld::id::fold(&m.id))
    };
    let Some(key) = from_row().or_else(from_folder).or_else(from_name) else {
        return;
    };
    let at = crate::launches::now();
    // Named by the mod and the moment, not the journal's number: History renumbers its entries
    // when its file lands, which would change this id or give it to another mod's.
    app.hub.add_read(vec![crate::hub::Item {
        id: format!("you:{key}:{at}"),
        source: crate::hub::Source::You,
        mod_key: Some(key),
        time: at,
        added: 0,
        title: String::new(),
        body: moved.to_owned(),
        link: None,
        state: crate::hub::State::Installed,
        acts: vec![crate::hub::Act::ShowInList, crate::hub::Act::ShowDetails],
        changes: vec![crate::hub::about::Change::YouUpdated(title.to_owned())],
        git: None,
    }]);
}

/// Takes back a Git pull from the journal.
pub fn take_back(app: &mut App, entry: &Entry) -> Result<String, String> {
    let undo: Undo = serde_json::from_value(entry.undo.clone())
        .map_err(|_| tr("This change can't be read, so it can't be taken back").to_string())?;
    if app.mod_updates.remote.taking.is_some() {
        return Err(tr("A pull is being taken back already").into());
    }
    if undo.made_up {
        app.history.took_back(entry.id);
        return Ok(tr!("Took back: {}", entry.what));
    }
    let (id, what) = (entry.id, entry.what.clone());
    let job = move || Taken {
        id,
        said: reset(&undo, &what),
    };
    let (tx, rx) = mpsc::channel();
    app.mod_updates.remote.taking = Some(rx);
    let Some(wake) = app.waker.clone() else {
        // No window to wake: the job runs here, and the answer is the action's own.
        let _ = tx.send(job());
        land(app);
        let said = app.notice.clone();
        return match app.history.entry(id).is_some_and(|e| e.taken_back) {
            true => Ok(said),
            false => Err(said),
        };
    };
    let locale = crate::language::current_locale();
    std::thread::spawn(move || {
        crate::language::install(Some(locale));
        let _ = tx.send(job());
        wake();
    });
    Ok(tr("Taking back the pull…").into())
}

/// Blocks on Git: checks the checkout is as the pull left it, then puts it back.
fn reset(undo: &Undo, what: &str) -> Result<String, String> {
    let name = folder_name(&undo.folder);
    let problem = |e: rimstack_core::base::error::Error| e.to_string();
    if !undo.folder.is_dir() {
        return Err(tr!(
            "{} is no longer there, so the pull isn't taken back",
            name
        ));
    }
    if !git::is_clean(&undo.folder).map_err(problem)? {
        return Err(tr!(
            "{} has changes of its own, so the pull isn't taken back",
            name
        ));
    }
    if git::head(&undo.folder).map_err(problem)? != undo.to {
        return Err(tr!(
            "{} has moved on since the pull, so it isn't taken back",
            name
        ));
    }
    git::reset_to(&undo.folder, &undo.from).map_err(problem)?;
    Ok(tr!("Took back: {}", what))
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Lands a finished take-back: the entry is marked only when it worked. True when anything
/// changed on screen.
pub fn land(app: &mut App) -> bool {
    let Some(rx) = &app.mod_updates.remote.taking else {
        return false;
    };
    let taken = match rx.try_recv() {
        Ok(taken) => taken,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => {
            app.mod_updates.remote.taking = None;
            return true;
        }
    };
    app.mod_updates.remote.taking = None;
    app.notice = match taken.said {
        Ok(said) => {
            app.history.took_back(taken.id);
            said
        }
        Err(why) => why,
    };
    true
}
