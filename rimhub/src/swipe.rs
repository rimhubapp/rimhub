//! What Mod Swipe shows beside the mod on offer: its own pictures to leaf through, other mods
//! that go by the same name, and how far through the round it is.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Panel;
use crate::model::{Row, Side};

/// Duplicates named at most: more than this and the Inactive list's filter serves better.
const DUPLICATES: usize = 4;

#[derive(Clone)]
pub enum Shot {
    File(PathBuf),
    /// Painted in memory: made-up mods have no files.
    Painted(rune::Pixels),
}

#[derive(Default)]
pub struct State {
    /// The mod the pictures are of.
    of: Option<u32>,
    pub shots: Vec<Shot>,
    pub at: usize,
    /// Mods added this round.
    pub added: usize,
    reading: Option<Receiver<Vec<PathBuf>>>,
}

/// Follows the mod on offer: its preview at once, the rest of its `About` pictures when a
/// thread has listed them.
pub fn sync(app: &mut App) {
    let next = app
        .layout
        .contains(&Panel::Swipe)
        .then(|| app.swipe_next())
        .flatten();
    if next == app.swipe.of {
        return;
    }
    app.swipe.of = next;
    app.swipe.at = 0;
    app.swipe.shots.clear();
    app.swipe.reading = None;
    let Some(uid) = next else { return };
    let Some(m) = app.mods.get(uid) else { return };
    let Some(game) = &app.game else {
        let made_up = |what: String| Shot::Painted(crate::gallery::painted(&what));
        app.swipe.shots = vec![
            made_up(crate::tr!("{} preview", m.name)),
            made_up(crate::tr!("{} icon", m.name)),
        ];
        return;
    };
    let Some(installed) = m.installed.and_then(|at| game.library.get(at)) else {
        return;
    };
    let preview = installed.preview.clone();
    let about = installed.path.join("About");
    app.swipe.shots = preview.iter().cloned().map(Shot::File).collect();
    let waker = app.waker.clone();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(crate::gallery::list_about(&about, preview.as_deref()));
        if let Some(wake) = waker {
            wake();
        }
    });
    app.swipe.reading = Some(receive);
}

pub fn poll(app: &mut App) -> bool {
    sync(app);
    let Some(found) = app.swipe.reading.as_ref().and_then(|rx| rx.try_recv().ok()) else {
        return false;
    };
    app.swipe.reading = None;
    app.swipe.shots.extend(found.into_iter().map(Shot::File));
    true
}

/// Where the round is: the mod on offer's number, and how many the round holds.
pub fn count(app: &App) -> (usize, usize) {
    let skipped = app
        .mods
        .rows(Side::Inactive)
        .iter()
        .filter(|row| matches!(row, Row::Mod(uid) if app.skipped.contains(uid)))
        .count();
    let seen = skipped + app.swipe.added;
    (seen + 1, seen + app.swipe_left())
}

/// Other installed mods that go by `uid`'s name, each with who made it and its package ID.
pub fn duplicates(app: &App, uid: u32) -> Vec<String> {
    let Some(m) = app.mods.get(uid) else {
        return Vec::new();
    };
    let all = || {
        Side::ALL
            .into_iter()
            .flat_map(|side| app.mods.list(side).iter().copied())
            .filter(|&other| other != uid)
    };
    let same: Vec<u32> = match (&app.game, m.installed) {
        (Some(game), Some(at)) => {
            let group = game
                .library
                .name_duplicate_groups()
                .find(|group| group.contains(&at))
                .unwrap_or_default();
            all()
                .filter(|&u| {
                    app.mods
                        .get(u)
                        .and_then(|m| m.installed)
                        .is_some_and(|at| group.contains(&at))
                })
                .collect()
        }
        _ => {
            let plain = |name: &str| {
                name.to_lowercase()
                    .replace("(continued)", "")
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .collect::<String>()
            };
            let wanted = plain(&m.name);
            all()
                .filter(|&u| app.mods.get(u).is_some_and(|m| plain(&m.name) == wanted))
                .collect()
        }
    };
    same.into_iter()
        .filter_map(|u| app.mods.get(u))
        .filter(|other| m.id.is_empty() || !other.id.eq_ignore_ascii_case(&m.id))
        .take(DUPLICATES)
        .map(|other| {
            let about: Vec<&str> = [other.author.as_str(), other.id.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect();
            format!("{} ({})", other.name, about.join(" · "))
        })
        .collect()
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::SwipePhoto { by } => {
            sync(app);
            let n = app.swipe.shots.len();
            if n < 2 {
                return Err(tr("There are no other pictures").into());
            }
            app.swipe.at = (app.swipe.at as isize + by).rem_euclid(n as isize) as usize;
            Ok(crate::tr!("Picture {} of {}", app.swipe.at + 1, n))
        }
        _ => Err(tr("Not a window action").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_round_counts_and_the_pictures_follow_the_mod_on_offer() {
        let mut a = App::demo();
        a.apply(&Action::Open {
            panel: Panel::Swipe,
        })
        .unwrap();
        let left = a.swipe_left();
        assert_eq!(count(&a), (1, left));
        assert_eq!(a.swipe.shots.len(), 2);
        a.apply(&Action::SwipePhoto { by: -1 }).unwrap();
        assert_eq!(a.swipe.at, 1);
        a.apply(&Action::SwipeSkip).unwrap();
        assert_eq!(a.swipe.at, 0, "the next mod starts at its preview");
        a.apply(&Action::SwipeAdd).unwrap();
        assert_eq!(count(&a), (3, left));
        a.apply(&Action::SwipeRestart).unwrap();
        assert_eq!(count(&a).0, 1);
    }

    #[test]
    fn a_mod_by_the_same_name_is_pointed_out() {
        let mut a = App::demo();
        let [first, second] = a.mods.list(Side::Inactive)[..2] else {
            panic!("two inactive mods")
        };
        assert!(duplicates(&a, first).is_empty());
        let name = format!("{} (Continued)", a.mods.get(first).unwrap().name);
        a.mods.set_name(second, &name);
        a.mods.set_id(first, "ann.roads");
        a.mods.set_id(second, "bob.roads");
        assert_eq!(duplicates(&a, first).len(), 1);
        assert!(duplicates(&a, first)[0].contains("bob.roads"));
    }
}
