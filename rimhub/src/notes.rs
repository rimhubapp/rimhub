//! Your notes on mods: a few words of your own and tags, kept by package ID so they follow a mod
//! wherever it's installed (a local copy and its Workshop subscription share one note), as
//! RimStack keeps them (`rimstack_core::kept::notes`).
//!
//! **Where they live.** `notes.json` in `<data>/RimHub` (`brand::FOLDER`), the same file and format
//! RimStack keeps in `<data>/RimStack/notes.json`. Until RimHub has its own, RimStack's is read, so
//! a RimStack player's notes come along; the first change writes RimHub's copy, and RimStack's file
//! is never written. The fields RimHub doesn't edit yet (a chosen category, "works on this
//! version", problems not to warn about) are kept as they were read. Headless runs and made-up mods
//! keep notes for the run only.
//!
//! Notes name mods by `model::rule_key`: the package ID, or a made-up mod's name.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rimstack_core::kept::notes::{self, Note, Notes as Kept};
use rune::TextEdit;

use crate::app::{Action, App};
use crate::model::{Side, rule_key};

#[derive(Default)]
pub struct Notes {
    pub kept: Kept,
    /// RimHub's `notes.json`; `None` keeps the notes for this run only.
    pub path: Option<PathBuf>,
    /// Read from RimStack's file, and not yet changed here.
    pub from_rimstack: bool,
    /// The mod whose note is being written in Details (view state, like the palette's text).
    pub editing: Option<u32>,
    pub text: TextEdit,
    pub tags: TextEdit,
    /// Writes off the window's thread, newest wins; `None` writes in place (tests).
    writer: Option<(Sender<Kept>, Receiver<String>)>,
}

/// RimHub's notes file and RimStack's, under the system's data folder.
pub fn default_files() -> (Option<PathBuf>, Option<PathBuf>) {
    let (own, rimstack) = crate::lists::default_dirs();
    let file = |lists: Option<PathBuf>| Some(lists?.parent()?.join("notes.json"));
    (file(own), file(rimstack))
}

impl Notes {
    /// Reads RimHub's file, or RimStack's when RimHub has none yet. Small, and read once before
    /// the window opens, as `rules.json` is.
    pub fn load(own: PathBuf, rimstack: Option<&Path>) -> Notes {
        let (kept, from_rimstack) = match (own.is_file(), rimstack) {
            (false, Some(theirs)) if theirs.is_file() => (Kept::read(theirs), true),
            _ => (Kept::read(&own), false),
        };
        Notes {
            kept,
            path: Some(own),
            from_rimstack,
            ..Notes::default()
        }
    }

    /// Keeps the notes on a thread of their own, so the window never waits on the disk.
    pub fn write_in_background(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let (tx, rx) = channel::<Kept>();
        let (said, heard) = channel();
        std::thread::spawn(move || {
            while let Ok(mut kept) = rx.recv() {
                // Only the newest of a burst is worth writing.
                while let Ok(newer) = rx.try_recv() {
                    kept = newer;
                }
                if let Err(why) = kept.write(&path) {
                    let _ = said.send(format!("Your notes weren't kept: {why}"));
                }
            }
        });
        self.writer = Some((tx, heard));
    }

    fn changed(&mut self) -> Result<(), String> {
        self.from_rimstack = false;
        let Some(path) = &self.path else {
            return Ok(());
        };
        match &self.writer {
            Some((tx, _)) => {
                let _ = tx.send(self.kept.clone());
                Ok(())
            }
            None => self
                .kept
                .write(path)
                .map_err(|why| format!("Your notes weren't kept: {why}")),
        }
    }

    /// A failed background write, said once.
    pub fn poll(&mut self) -> Option<String> {
        let (_, heard) = self.writer.as_ref()?;
        heard.try_recv().ok()
    }

    /// The note kept for a mod's key, when it says anything.
    pub fn of_key(&self, key: &str) -> Option<&Note> {
        self.kept
            .get(key)
            .filter(|n| !n.text.trim().is_empty() || !n.tags.is_empty())
    }
}

impl App {
    /// The note on `uid`, when it has one that says something.
    pub fn note_of(&self, uid: u32) -> Option<&Note> {
        let m = self.mods.get(uid)?;
        self.notes.of_key(&rule_key(m))
    }
}

/// Puts every kept note's tags on the mods they name, so the filter finds them. Run once the
/// notes are read.
pub fn attach(s: &mut App) {
    let tags: Vec<(u32, Vec<String>)> = Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).to_vec())
        .filter_map(|uid| {
            let m = s.mods.get(uid)?;
            let note = s.notes.kept.get(&rule_key(m))?;
            (!note.tags.is_empty()).then(|| (uid, note.tags.clone()))
        })
        .collect();
    s.mods.set_tags(&tags);
}

/// Two made-up notes, so the made-up mods show what a note looks like.
pub fn made_up(s: &mut App) {
    let active = s.mods.list(Side::Active).to_vec();
    let picks = [
        (
            5,
            "Turn off its raids in the mod settings before a long run.",
            "raids, check",
        ),
        (
            11,
            "Keep: the colony's freezers are built from this.",
            "base",
        ),
    ];
    for (at, text, tags) in picks {
        let Some(m) = active.get(at).and_then(|&u| s.mods.get(u)) else {
            continue;
        };
        let note = Note {
            text: text.into(),
            tags: notes::tags_in(tags),
            ..Note::default()
        };
        s.notes.kept.set(&rule_key(m), note);
    }
    attach(s);
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::NoteSet { name, text, tags } => {
            let uid = s
                .find(name)
                .ok_or_else(|| format!("no mod is named {name:?}"))?;
            let m = s.mods.get(uid).ok_or("That mod is gone")?;
            let (key, shown) = (rule_key(m), m.name.clone());
            if key.is_empty() {
                return Err(format!("{shown} has no package ID to keep a note under"));
            }
            let before = s.notes.kept.get(&key).cloned().unwrap_or_default();
            let mut note = before.clone();
            note.text = text.trim().to_string();
            if let Some(tags) = tags {
                note.tags = notes::tags_in(tags);
            }
            if s.notes.editing == Some(uid) {
                s.notes.editing = None;
            }
            if note == before {
                return Ok(format!("Your note on {shown} is as it was"));
            }
            let says_something = !note.text.is_empty() || !note.tags.is_empty();
            s.notes.kept.set(&key, note.clone());
            // Every copy of the mod shares the note, and its tags.
            let copies: Vec<(u32, Vec<String>)> = Side::ALL
                .into_iter()
                .flat_map(|side| s.mods.list(side).to_vec())
                .filter(|&u| s.mods.get(u).is_some_and(|o| rule_key(o) == key))
                .map(|u| (u, note.tags.clone()))
                .collect();
            s.mods.set_tags(&copies);
            s.notes.changed()?;
            Ok(match says_something {
                true => format!("Kept your note on {shown}"),
                false => format!("Removed your note on {shown}"),
            })
        }
        Action::NoteEdit { name } => {
            let uid = s
                .find(name)
                .ok_or_else(|| format!("no mod is named {name:?}"))?;
            crate::palette::go_to(s, uid)?;
            s.inspector = crate::workbench::Inspector::Details;
            let note = s.note_of(uid).cloned().unwrap_or_default();
            s.notes.text = TextEdit::new(note.text.as_str());
            s.notes.tags = TextEdit::new(note.tags.join(", ").as_str());
            s.notes.editing = Some(uid);
            let shown = s.mods.get(uid).map_or("", |m| m.name.as_str());
            Ok(format!("Writing a note on {shown}"))
        }
        Action::NoteCancel => match s.notes.editing.take() {
            Some(_) => Ok("Note left as it was".into()),
            None => Err("No note is being written".into()),
        },
        _ => unreachable!("only the notes' actions reach here"),
    }
}

/// Your notes in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let on_mods: Vec<_> = Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter().copied())
        .filter_map(|uid| {
            let note = s.note_of(uid)?;
            let m = s.mods.get(uid)?;
            Some(serde_json::json!({
                "uid": uid, "name": m.name, "note": note.text, "tags": note.tags,
            }))
        })
        .take(20)
        .collect();
    serde_json::json!({
        "kept": s.notes.kept.len(),
        "on_mods": on_mods,
        "from_rimstack": s.notes.from_rimstack,
        "kept_in": s.notes.path,
        "editing": s.notes.editing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_active(s: &App) -> (String, u32) {
        let uid = s.mods.list(Side::Active)[2];
        (format!("#{uid}"), uid)
    }

    #[test]
    fn a_note_is_kept_changed_and_removed_and_its_tags_reach_the_filter() {
        let mut s = App::demo();
        let (name, uid) = first_active(&s);
        s.apply(&Action::NoteSet {
            name: name.clone(),
            text: "  Needs a fresh save  ".into(),
            tags: Some("raids, Raids, late game".into()),
        })
        .unwrap();
        assert!(s.notice.starts_with("Kept your note"), "{}", s.notice);
        let note = s.note_of(uid).unwrap();
        assert_eq!(note.text, "Needs a fresh save");
        assert_eq!(note.tags, ["raids", "late game"]);
        assert_eq!(s.mods.get(uid).unwrap().tags, ["raids", "late game"]);
        s.apply(&Action::Filter {
            text: "late game".into(),
        })
        .unwrap();
        assert_eq!(
            s.mods.matched(Side::Active),
            1,
            "a tag is found by the filter"
        );

        // The same again changes nothing; leaving tags out keeps them.
        s.apply(&Action::NoteSet {
            name: name.clone(),
            text: "Needs a fresh save".into(),
            tags: None,
        })
        .unwrap();
        assert!(s.notice.contains("as it was"));
        s.apply(&Action::NoteSet {
            name: name.clone(),
            text: String::new(),
            tags: Some(String::new()),
        })
        .unwrap();
        assert!(s.notice.starts_with("Removed"));
        assert!(s.note_of(uid).is_none());
        let key = rule_key(s.mods.get(uid).unwrap());
        assert!(s.notes.kept.get(&key).is_none(), "the entry is gone");
        assert!(s.mods.get(uid).unwrap().tags.is_empty());
    }

    #[test]
    fn editing_opens_on_the_mod_with_its_note_and_cancel_or_keep_closes_it() {
        let mut s = App::demo();
        let made_up = s.mods.list(Side::Active)[5];
        assert!(s.note_of(made_up).is_some(), "the made-up mods have a note");
        s.apply(&Action::NoteEdit {
            name: format!("#{made_up}"),
        })
        .unwrap();
        assert_eq!(s.selected, Some(made_up));
        assert_eq!(s.notes.editing, Some(made_up));
        assert!(s.notes.text.text.starts_with("Turn off"));
        assert_eq!(s.notes.tags.text, "raids, check");
        s.apply(&Action::NoteCancel).unwrap();
        assert!(s.notes.editing.is_none());
        assert!(s.apply(&Action::NoteCancel).is_err());
        s.apply(&Action::NoteEdit {
            name: format!("#{made_up}"),
        })
        .unwrap();
        s.apply(&Action::NoteSet {
            name: format!("#{made_up}"),
            text: "Changed".into(),
            tags: None,
        })
        .unwrap();
        assert!(
            s.notes.editing.is_none(),
            "keeping the note closes the editor"
        );
        assert_eq!(s.note_of(made_up).unwrap().text, "Changed");
        assert!(
            s.apply(&Action::NoteEdit {
                name: "no such mod".into()
            })
            .is_err()
        );
    }

    #[test]
    fn notes_are_kept_in_rimhub_s_file_starting_from_rimstack_s_and_keep_its_other_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let (own, theirs) = (
            tmp.path().join("RimHub/notes.json"),
            tmp.path().join("RimStack/notes.json"),
        );
        let mut s = App::demo();
        let (name, uid) = first_active(&s);
        let key = rule_key(s.mods.get(uid).unwrap());
        let mut kept = Kept::default();
        kept.set(
            &key,
            Note {
                text: "From RimStack".into(),
                version_ok: true,
                category: "textures".into(),
                ..Note::default()
            },
        );
        kept.write(&theirs).unwrap();

        s.notes = Notes::load(own.clone(), Some(&theirs));
        attach(&mut s);
        assert!(s.notes.from_rimstack);
        assert_eq!(s.note_of(uid).unwrap().text, "From RimStack");
        s.apply(&Action::NoteSet {
            name,
            text: "Mine now".into(),
            tags: Some("keep".into()),
        })
        .unwrap();
        assert!(!s.notes.from_rimstack);
        let written = Kept::read(&own);
        let note = written.get(&key).unwrap();
        assert_eq!(note.text, "Mine now");
        assert!(note.version_ok, "fields RimHub doesn't edit are kept");
        assert_eq!(note.category, "textures");
        assert_eq!(
            Kept::read(&theirs),
            kept,
            "RimStack's file is never written"
        );
        let back = Notes::load(own, Some(&theirs));
        assert!(!back.from_rimstack);
        assert_eq!(back.kept.get(&key).unwrap().tags, ["keep"]);
    }
}
