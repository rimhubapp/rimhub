//! Unsubscribe rows in the queue, as RimStack queues them: every waiting one goes to Steam in
//! one question (one short-lived copy of the program, so Steam starts once), each row says what
//! Steam did with its mod, and the folders of the mods Steam confirmed are given a few seconds
//! to go before RimHub moves what's left to the Recycle Bin (`unsubscribe::tidy`). Then the
//! library is read again on the same thread, and `poll` takes it.
//!
//! The mods stay hidden from the lists from the confirmation (`Mods::hide`) until their folder
//! is gone; a mod Steam refused, or whose folder couldn't be tidied, shows again.

use crate::language::tr;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use rimstack_core::mods::library::Library;

use super::{Entry, Kind, Msg, State, run_job};
use crate::app::App;

/// How long Steam is given to remove an unsubscribed item's folder before RimHub does: Steam
/// often leaves it until it next tidies up, and the mod would be read back meanwhile.
pub const GRACE: Duration = Duration::from_secs(5);

/// What Steam did with an unsubscribe request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unsubscribed {
    /// The Workshop ids Steam confirmed it unsubscribed from.
    pub accepted: HashSet<String>,
    /// Why the rest weren't, as Steam (or the request) said it; `None` when all went well.
    pub problem: Option<String>,
}

impl Unsubscribed {
    pub fn refused(why: impl Into<String>) -> Unsubscribed {
        Unsubscribed {
            accepted: HashSet::new(),
            problem: Some(why.into()),
        }
    }

    /// Why `id` wasn't unsubscribed: its own part of Steam's answer ("22: Steam refused it,
    /// access denied (15)") when the answer names it, else the whole answer (Steam not running).
    pub fn why(&self, id: &str) -> String {
        let Some(problem) = &self.problem else {
            return tr("Steam did not confirm it").into();
        };
        let named = format!("{id}: ");
        let start = problem.match_indices(&named).find_map(|(at, _)| {
            // The id must stand alone: not the end of a longer number.
            let before = problem[..at].chars().next_back();
            (!before.is_some_and(|c| c.is_ascii_digit())).then_some(at + named.len())
        });
        let Some(start) = start else {
            return problem.clone();
        };
        let rest = &problem[start..];
        // Steam lists the items it didn't do as "<id>: why, <id>: why".
        let end = rest
            .match_indices(", ")
            .map(|(at, _)| at)
            .find(|&at| {
                let next = &rest[at + 2..];
                let digits = next.bytes().take_while(u8::is_ascii_digit).count();
                digits > 0 && next[digits..].starts_with(": ")
            })
            .unwrap_or(rest.len());
        rest[..end].trim().to_string()
    }
}

/// What the tidying thread sends back: each row's outcome, and the library read afterwards.
pub struct Tidied {
    pub rows: Vec<(u32, Result<String, String>)>,
    pub fresh: Option<(Library, u64)>,
}

/// Queues one row per mod, each `(uid, Workshop id, name, package ID)`, to run at once (without
/// Start). Returns how many were queued.
pub fn queue(s: &mut App, items: &[(u32, String, String, String)]) -> usize {
    let d = &mut s.downloads;
    let mut n = 0;
    for (uid, workshop, title, package) in items {
        let busy = d
            .entries
            .iter()
            .any(|e| e.kind == Kind::Unsubscribe && e.source == *workshop && !e.state.finished());
        if busy {
            continue;
        }
        let id = d.next;
        d.next += 1;
        d.entries.push(Entry {
            id,
            kind: Kind::Unsubscribe,
            steam_subscription: false,
            update: false,
            source: workshop.clone(),
            title: title.clone(),
            state: State::Queued,
            size: None,
            from: None,
            package_id: package.clone(),
            note: String::new(),
            uid: Some(*uid),
        });
        n += 1;
    }
    if n > 0 {
        d.armed = true;
        d.changed(true);
        super::pump(s);
    }
    n
}

/// Whether a Workshop id waits or runs in an unsubscribe row.
pub fn is_queued(s: &App, workshop: &str) -> bool {
    s.downloads
        .entries
        .iter()
        .any(|e| e.kind == Kind::Unsubscribe && e.source == workshop && !e.state.finished())
}

/// Starts every waiting unsubscribe row as one job. True when one started.
pub(super) fn start(s: &mut App) -> bool {
    let d = &mut s.downloads;
    let batch: Vec<u32> = d
        .entries
        .iter()
        .filter(|e| e.kind == Kind::Unsubscribe && e.state == State::Queued)
        .map(|e| e.id)
        .collect();
    if batch.is_empty() {
        return false;
    }
    d.armed = false;
    let mut ids = Vec::new();
    let mut hide = Vec::new();
    for &row in &batch {
        if let Some(e) = d.entry_mut(row) {
            e.state = State::Unsubscribing;
            e.note.clear();
            ids.push(e.source.clone());
            hide.extend(e.uid);
        }
    }
    d.busy = Some((None, Arc::new(AtomicBool::new(false))));
    d.changed(false);
    // A row tried again, or read back after a restart, hides its mod again while it runs.
    let hide: Vec<u32> = hide
        .into_iter()
        .filter(|&uid| s.mods.get(uid).is_some())
        .collect();
    s.mods.hide(&hide);
    let backend = s.downloads.backend.clone();
    let tx = s.downloads.tx.clone();
    let (grace, bin) = (s.downloads.grace, s.downloads.bin);
    // Only an installed game has folders to tidy and a library to read again.
    let game = s
        .game
        .as_ref()
        .map(|g| (g.paths.workshop.clone(), g.home.clone(), g.paths.clone()));
    run_job(s, move || {
        let answer = backend.unsubscribe(&ids);
        let confirmed: Vec<(u32, String)> = batch
            .iter()
            .zip(&ids)
            .filter(|(_, id)| answer.accepted.contains(*id))
            .map(|(row, id)| (*row, id.clone()))
            .collect();
        let _ = tx.send(Msg::Unsubscribed {
            entries: batch,
            answer,
        });
        let tidied = match game {
            None => Tidied {
                rows: confirmed
                    .into_iter()
                    .map(|(row, _)| (row, Ok(tr("Unsubscribed").into())))
                    .collect(),
                fresh: None,
            },
            Some((workshop, home, paths)) => {
                let rows = match &workshop {
                    Some(workshop) => {
                        let ids: Vec<String> = confirmed.iter().map(|(_, id)| id.clone()).collect();
                        let done = crate::unsubscribe::tidy(workshop, &ids, grace, bin);
                        confirmed
                            .iter()
                            .map(|(row, _)| *row)
                            .zip(done.into_iter().map(|(_, said)| said))
                            .collect()
                    }
                    None => confirmed
                        .iter()
                        .map(|(row, _)| {
                            (
                                *row,
                                Err(tr("Unsubscribed, but the Workshop folder isn't known").into()),
                            )
                        })
                        .collect(),
                };
                let fresh = (!confirmed.is_empty())
                    .then(|| crate::game::Game::load(home, &paths).ok())
                    .flatten()
                    .map(|g| (g.library, g.mod_stamp));
                Tidied { rows, fresh }
            }
        };
        let _ = tx.send(Msg::Tidied(Box::new(tidied)));
    });
    true
}

/// Steam answered: the rows it confirmed wait for their folder; the rest fail, and their mods
/// show again.
pub(super) fn answered(s: &mut App, entries: &[u32], answer: Unsubscribed) {
    let mut back = Vec::new();
    let mut refused = Vec::new();
    let d = &mut s.downloads;
    for &row in entries {
        let Some(e) = d.entry_mut(row).filter(|e| e.state == State::Unsubscribing) else {
            continue;
        };
        if answer.accepted.contains(&e.source) {
            e.state = State::Tidying;
            e.note = tr("Steam unsubscribed; waiting for its folder to go").into();
        } else {
            e.state = State::Failed {
                why: answer.why(&e.source),
            };
            back.extend(e.uid);
            refused.push(e.title.clone());
        }
    }
    // The job isn't over: the tidying that follows frees the queue.
    d.changed(true);
    s.mods.unhide(&back);
    if !refused.is_empty() {
        s.notice = crate::tr!(
            "Steam didn't unsubscribe from {}: {}. {} back among your mods",
            refused.join(", "),
            answer
                .problem
                .as_deref()
                .unwrap_or(tr("it did not confirm it")),
            if refused.len() == 1 {
                "It's"
            } else {
                "They're"
            }
        );
    }
}

/// The folders were tidied: rows finish, and the library read afterwards is taken in.
pub(super) fn tidied(s: &mut App, tidied: Tidied) {
    let d = &mut s.downloads;
    d.busy = None;
    let mut back = Vec::new();
    let mut gone = Vec::new();
    let mut failed = Vec::new();
    for (row, said) in tidied.rows {
        let Some(e) = d.entry_mut(row).filter(|e| e.state == State::Tidying) else {
            continue;
        };
        match said {
            Ok(note) => {
                e.state = State::Done;
                e.note = note;
                gone.extend(e.uid);
            }
            Err(why) => {
                e.state = State::Failed { why };
                e.note.clear();
                back.extend(e.uid);
                failed.push(e.title.clone());
            }
        }
    }
    d.changed(true);
    s.mods.unhide(&back);
    match tidied.fresh {
        Some((library, stamp)) if s.game.is_some() => {
            crate::live::take_library(s, library, stamp);
        }
        // Made-up mods have no folder to read again: they leave the lists here.
        _ if s.game.is_none() => s.mods.forget(&gone),
        _ => {}
    }
    s.notice = match (gone.len(), failed.is_empty()) {
        (0, true) => return,
        (n, true) => crate::tr_n!(n, "Unsubscribed from {} mod", "Unsubscribed from {} mods"),
        (n, false) => crate::tr!(
            "Unsubscribed from {}; {} still has its folder and is back among your mods",
            n,
            failed.join(", ")
        ),
    };
}

/// For the `unsubscribe-queue` scene: holds the unsubscribe rows that finished well at each
/// step a snapshot can catch (waiting, asking Steam, tidying), as the downloads scene holds its
/// downloads.
pub fn hold(s: &mut App) {
    let d = &mut s.downloads;
    let steps = [
        (State::Queued, ""),
        (State::Unsubscribing, ""),
        (
            State::Tidying,
            "Steam unsubscribed; waiting for its folder to go",
        ),
    ];
    let done: Vec<usize> = d
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == Kind::Unsubscribe && e.state == State::Done)
        .map(|(i, _)| i)
        .collect();
    for (at, (state, note)) in done.into_iter().rev().zip(steps) {
        d.entries[at].state = state;
        d.entries[at].note = note.into();
    }
    d.revision += 1;
}
