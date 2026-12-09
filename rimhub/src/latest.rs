//! The "Latest changes" card of Details: a Workshop mod's change notes, read from its Workshop
//! page when the player asks (Fetch). It goes through the same reviewed path as Mod updates
//! (`rimstack_core::sources::changes::fetch_steam_notes`, which sends only the Workshop id),
//! on a thread, and lands through `poll`. Notes already fetched for Mod updates show here too.
//! Git mods show no card: their commits are read by Mod updates.

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use rimstack_core::sources::changes::{self, Note, NotesProblem};

use crate::app::{Action, App};
use crate::language::tr;
use crate::tr;

type Fetcher = fn(&str) -> Result<Vec<Note>, NotesProblem>;
type Answer = Receiver<Result<Vec<Note>, NotesProblem>>;

/// Newest first, this many shown.
pub const MOST_NOTES: usize = 4;

pub struct Latest {
    pub notes: BTreeMap<String, Vec<Note>>,
    /// The Workshop id being asked for, and its answer on the way.
    fetching: Option<(String, Answer)>,
    /// What asks the page: the real one, unless a test puts another there.
    fetcher: Fetcher,
    /// Said under the card when the page refused or could not be read.
    pub problem: Option<String>,
}

impl Default for Latest {
    fn default() -> Self {
        Latest {
            notes: BTreeMap::new(),
            fetching: None,
            fetcher: changes::fetch_steam_notes,
            problem: None,
        }
    }
}

impl Latest {
    pub fn busy(&self, id: &str) -> bool {
        self.fetching.as_ref().is_some_and(|(asked, _)| asked == id)
    }

    #[cfg(test)]
    pub fn with_fetcher(fetcher: Fetcher) -> Self {
        Latest {
            fetcher,
            ..Latest::default()
        }
    }
}

/// The Workshop id of a mod, when it is one the page can be asked about.
pub fn workshop_id(app: &App, uid: u32) -> Option<String> {
    app.info(uid)?.workshop.filter(|id| !id.is_empty())
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    let Action::LatestFetch { name } = action else {
        unreachable!()
    };
    let uid = app
        .find(name)
        .ok_or_else(|| tr!("no mod is named {}", name))?;
    let shown = app
        .mods
        .get(uid)
        .map(|m| m.name.clone())
        .unwrap_or_default();
    let id = workshop_id(app, uid).ok_or_else(|| {
        tr!(
            "{} isn't from the Steam Workshop, so it has no change notes",
            shown
        )
    })?;
    if app.game.is_none() {
        return Err(tr("Fetching change notes needs an installed game.").into());
    }
    if app.latest.fetching.is_some() {
        return Err(tr("Already fetching change notes.").into());
    }
    app.latest.problem = None;
    let (tx, rx) = mpsc::channel();
    let fetch = app.latest.fetcher;
    let ask = id.clone();
    match app.waker.clone() {
        // A headless run or a test has no window to wake: the answer is there at once.
        None => {
            let _ = tx.send(fetch(&ask));
        }
        Some(wake) => {
            std::thread::spawn(move || {
                let _ = tx.send(fetch(&ask));
                wake();
            });
        }
    }
    app.latest.fetching = Some((id, rx));
    poll(app);
    Ok(tr!("Fetching the change notes of {}", shown))
}

pub fn poll(app: &mut App) -> bool {
    let Some((id, rx)) = &app.latest.fetching else {
        return false;
    };
    let answer = match rx.try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => Err(NotesProblem::Failed(String::new())),
    };
    let id = id.clone();
    app.latest.fetching = None;
    match answer {
        Ok(notes) => {
            let mut notes = notes;
            notes.truncate(MOST_NOTES);
            app.latest.notes.insert(id, notes);
        }
        Err(NotesProblem::Refused { .. }) => {
            app.latest.problem = Some(tr("Steam asked for a pause; try again in a minute").into());
        }
        Err(NotesProblem::Failed(why)) => {
            app.latest.problem = Some(tr!("The change notes could not be read: {}", why));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Mods;
    use rimstack_core::mods::demo;

    fn workshop_app(fetcher: Fetcher) -> App {
        use rimstack_core::mods::library::Library;
        use rimstack_core::rimworld::paths::{ModRoot, Source};
        let root = std::env::temp_dir().join(format!(
            "rimhub-latest-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let dir = root.join("2009463077");
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::write(
            dir.join("About").join("About.xml"),
            "<ModMetaData><packageId>test.latest</packageId><name>Newsy</name></ModMetaData>",
        )
        .unwrap();
        let roots = [ModRoot {
            path: root.clone(),
            source: Source::Workshop,
        }];
        let mut library = Library::default();
        library.installed = rimstack_core::mods::library::scan(&roots);
        let mut m = demo::generate(1).remove(0);
        m.name = "Newsy".into();
        m.workshop = true;
        m.installed = library.ids().next().map(|(id, _)| id);
        let mut a = App::with(Mods::new(vec![m], Vec::new()), "test");
        a.game = Some(crate::game::Game::at(dir.join("ModsConfig.xml"), library));
        a.latest = Latest::with_fetcher(fetcher);
        let _ = std::fs::remove_dir_all(root);
        a
    }

    #[test]
    fn fetch_lands_the_notes_of_a_workshop_mod() {
        let mut a = workshop_app(|id| {
            assert_eq!(id, "2009463077", "only the Workshop id is asked about");
            Ok(vec![Note {
                time: 1_700_000_000,
                text: "Fixed the thing".into(),
            }])
        });
        let said = a.apply(&Action::LatestFetch {
            name: "Newsy".into(),
        });
        assert!(said.is_ok());
        assert_eq!(a.latest.notes["2009463077"][0].text, "Fixed the thing");
        assert!(a.latest.problem.is_none());
    }

    #[test]
    fn a_refusal_is_said_and_a_made_up_mod_has_nothing_to_fetch() {
        let mut a = workshop_app(|_| Err(NotesProblem::Refused { wait: Some(30) }));
        a.apply(&Action::LatestFetch {
            name: "Newsy".into(),
        })
        .unwrap();
        assert!(a.latest.problem.is_some());
        assert!(a.latest.notes.is_empty());
        let mut made_up = App::demo();
        let name = made_up.mods.get(2).unwrap().name.clone();
        let said = made_up.apply(&Action::LatestFetch { name }).unwrap_err();
        assert!(said.contains("installed game"), "{said}");
    }
}
