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

use crate::language::tr;
use crate::tr;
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
    pub grouping: Option<Vec<String>>,
    pub group_name: TextEdit,
    pub colour_revision: u64,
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
                    let _ = said.send(why.to_string());
                }
            }
        });
        self.writer = Some((tx, heard));
    }

    pub(crate) fn changed(&mut self) -> Result<(), String> {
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
                .map_err(|why| tr!("Your notes weren't kept: {}", why)),
        }
    }

    /// A failed background write, said once.
    pub fn poll(&mut self) -> Option<String> {
        let (_, heard) = self.writer.as_ref()?;
        heard
            .try_recv()
            .ok()
            .map(|why| tr!("Your notes weren't kept: {}", why))
    }

    /// The note kept for a mod's key, when it says anything.
    pub fn of_key(&self, key: &str) -> Option<&Note> {
        self.kept
            .get(key)
            .filter(|n| !n.text.trim().is_empty() || !n.tags.is_empty())
    }
}

impl App {
    pub fn mod_colour(
        &self,
        m: &rimstack_core::mods::list::Mod,
    ) -> Option<rimstack_core::mods::list::Category> {
        self.notes
            .kept
            .get(&rule_key(m))
            .and_then(|note| rimstack_core::mods::list::Category::from_kept(&note.category))
    }

    pub fn has_ignored_warnings(&self, uid: u32) -> bool {
        self.mods
            .get(uid)
            .and_then(|m| self.notes.kept.get(&rule_key(m)))
            .is_some_and(|note| note.version_ok || !note.ignored.is_empty())
    }

    /// Whether the player set this mod's game version warning aside.
    pub fn version_ok(&self, uid: u32) -> bool {
        self.mods
            .get(uid)
            .and_then(|m| self.notes.kept.get(&rule_key(m)))
            .is_some_and(|note| note.version_ok)
    }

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
    version_ok(s);
}

/// Tells the lists which mods have their game version warning set aside.
pub fn version_ok(s: &mut App) {
    let keys = s.notes.kept.version_ok().map(str::to_owned).collect();
    s.mods.set_version_ok(keys);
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

/// The mods named by `names`, each once.
fn named_mods(s: &App, names: &[String]) -> Result<Vec<u32>, String> {
    if names.is_empty() {
        return Err(tr("Name at least one mod").into());
    }
    let mut uids: Vec<u32> = Vec::new();
    for name in names {
        let uid = s
            .find(name)
            .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
        if !uids.contains(&uid) {
            uids.push(uid);
        }
    }
    Ok(uids)
}

/// Takes `tag` off the notes of `uids`: how many had it, and the tag as written. Every copy of a
/// mod shares its note, so a mod's other copies lose it too.
fn untag(s: &mut App, uids: &[u32], tag: &str) -> Result<(usize, String), String> {
    let keys: std::collections::BTreeSet<String> = uids
        .iter()
        .filter_map(|&u| s.mods.get(u).map(rule_key))
        .filter(|key| !key.is_empty())
        .collect();
    let mut removed = 0;
    for key in &keys {
        let Some(mut note) = s.notes.kept.get(key).cloned() else {
            continue;
        };
        if !note.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            continue;
        }
        note.remove_tag(tag);
        s.notes.kept.set(key, note);
        removed += 1;
    }
    // Mods that had no note at all carry no tag in their rows either; the rest are redone.
    let copies: Vec<(u32, Vec<String>)> = Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).to_vec())
        .filter_map(|u| {
            let key = rule_key(s.mods.get(u)?);
            keys.contains(&key).then(|| {
                (
                    u,
                    s.notes
                        .kept
                        .get(&key)
                        .map_or_else(Vec::new, |n| n.tags.clone()),
                )
            })
        })
        .collect();
    s.mods.set_tags(&copies);
    s.notes.changed()?;
    Ok((removed, tag.to_owned()))
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::ModColour { name, colour } => {
            use rimstack_core::mods::list::Category;
            let uid = s
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", name))?;
            let m = s.mods.get(uid).ok_or_else(|| tr("That mod is gone"))?;
            let key = rule_key(m);
            let label = m.name.clone();
            let colour = colour
                .as_deref()
                .map(|colour| {
                    Category::from_kept(colour).ok_or_else(|| tr!("Unknown mod colour: {}", colour))
                })
                .transpose()?;
            let mut note = s.notes.kept.get(&key).cloned().unwrap_or_default();
            note.category = colour.map_or("", Category::key).into();
            s.notes.kept.set(&key, note);
            s.notes.colour_revision += 1;
            s.notes.changed()?;
            Ok(tr!("Updated colour for {}", label))
        }
        Action::ModGroupAsk { mods } => {
            s.notes.grouping = Some(mods.clone());
            s.notes.group_name = TextEdit::default();
            Ok(tr("Name the new tag").into())
        }
        Action::ModGroup { mods, tag } => {
            let tag = tag.trim();
            if tag.is_empty() || tag.contains(',') {
                return Err(tr("Enter one tag name").into());
            }
            let keys: std::collections::BTreeSet<_> = mods
                .iter()
                .map(|name| {
                    s.find(name)
                        .and_then(|uid| s.mods.get(uid))
                        .map(rule_key)
                        .filter(|key| !key.is_empty())
                        .ok_or_else(|| tr!("no mod is named {}", name))
                })
                .collect::<Result<_, _>>()?;
            for key in &keys {
                let mut note = s.notes.kept.get(key).cloned().unwrap_or_default();
                note.set_group(tag);
                s.notes.kept.set(key, note);
            }
            attach(s);
            s.notes.changed()?;
            s.notes.grouping = None;
            Ok(tr!("Grouped under {}", tag))
        }
        Action::ModGroupCancel => {
            s.notes.grouping = None;
            Ok(tr("Grouping cancelled").into())
        }
        Action::WarnAgain { name } => {
            let uid = s
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
            let m = s.mods.get(uid).ok_or_else(|| tr("That mod is gone"))?;
            let (key, name) = (rule_key(m), m.name.clone());
            let Some(mut note) = s.notes.kept.get(&key).cloned() else {
                return Ok(tr("No warnings are ignored for this mod").into());
            };
            note.version_ok = false;
            note.ignored.clear();
            s.notes.kept.set(&key, note);
            version_ok(s);
            s.notes.changed()?;
            Ok(tr!("Restored warnings for {}", name))
        }
        Action::ModVersionIgnore { mods, on } => {
            let uids = named_mods(s, mods)?;
            let keys: std::collections::BTreeSet<String> = uids
                .iter()
                .filter_map(|&u| s.mods.get(u).map(rule_key))
                .filter(|key| !key.is_empty())
                .collect();
            for key in &keys {
                let mut note = s.notes.kept.get(key).cloned().unwrap_or_default();
                note.version_ok = *on;
                s.notes.kept.set(key, note);
            }
            version_ok(s);
            s.notes.changed()?;
            let said = match uids.as_slice() {
                [one] => s.mods.get(*one).map(|m| m.name.clone()).unwrap_or_default(),
                many => crate::tr_n!(many.len(), "{} mod", "{} mods"),
            };
            Ok(if *on {
                tr!("The game version of {} won't be warned about", said)
            } else {
                tr!("Warning about the game version of {} again", said)
            })
        }
        Action::ModUntag { mods, tag } => {
            let uids = named_mods(s, mods)?;
            let (removed, said) = untag(s, &uids, tag)?;
            Ok(match removed {
                0 => tr!("None of those mods is under {}", said),
                _ => tr!(
                    "Took {} off {}",
                    said,
                    crate::tr_n!(removed, "{} mod", "{} mods")
                ),
            })
        }
        Action::TagTakeOff { side, name } => {
            let uid = s
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
            let m = s.mods.get(uid).ok_or_else(|| tr("That mod is gone"))?;
            let (category, tag) = (m.category, m.sub.clone());
            if tag.is_empty() {
                return Err(tr!("{} isn't under a tag", m.name));
            }
            // Every mod in that list under the tag in that category, as RimStack takes it off.
            let under: Vec<u32> = s
                .mods
                .list(*side)
                .iter()
                .copied()
                .filter(|&u| {
                    s.mods
                        .get(u)
                        .is_some_and(|o| o.category == category && o.sub == tag)
                })
                .collect();
            let (removed, _) = untag(s, &under, &tag)?;
            Ok(tr!(
                "Took {} off {}",
                tag,
                crate::tr_n!(removed, "{} mod", "{} mods")
            ))
        }
        Action::NoteSet { name, text, tags } => {
            let uid = s
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
            let m = s.mods.get(uid).ok_or_else(|| tr("That mod is gone"))?;
            let (key, shown) = (rule_key(m), m.name.clone());
            if key.is_empty() {
                return Err(tr!("{} has no package ID to keep a note under", shown));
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
                return Ok(tr!("Your note on {} is as it was", shown));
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
                true => tr!("Kept your note on {}", shown),
                false => tr!("Removed your note on {}", shown),
            })
        }
        Action::NoteEdit { name } => {
            let uid = s
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
            crate::palette::go_to(s, uid)?;
            s.inspector = crate::workbench::Inspector::Details;
            let note = s.note_of(uid).cloned().unwrap_or_default();
            s.notes.text = TextEdit::new(note.text.as_str());
            s.notes.tags = TextEdit::new(note.tags.join(", ").as_str());
            s.notes.editing = Some(uid);
            let shown = s.mods.get(uid).map_or("", |m| m.name.as_str());
            Ok(tr!("Writing a note on {}", shown))
        }
        Action::NoteCancel => match s.notes.editing.take() {
            Some(_) => Ok(tr("Note left as it was").into()),
            None => Err(tr("No note is being written").into()),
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

    #[test]
    fn mod_colour_grouping_and_warn_again_update_notes_without_clobbering_other_fields() {
        use rimstack_core::mods::list::Category;

        let mut s = App::demo();
        let uid_a = s.mods.list(Side::Active)[2];
        let uid_b = s.mods.list(Side::Active)[3];
        let (name_a, name_b) = (format!("#{uid_a}"), format!("#{uid_b}"));
        let key_a = rule_key(s.mods.get(uid_a).unwrap());

        s.notes.kept.set(
            &key_a,
            Note {
                text: "Keep me".into(),
                tags: vec!["existing".into()],
                version_ok: true,
                ignored: vec!["missing-dep".into()],
                ..Note::default()
            },
        );
        attach(&mut s);
        assert!(s.has_ignored_warnings(uid_a));

        assert!(
            s.apply(&Action::ModColour {
                name: name_a.clone(),
                colour: Some("neon-pink".into()),
            })
            .is_err()
        );
        let rev_before = s.notes.colour_revision;
        s.apply(&Action::ModColour {
            name: name_a.clone(),
            colour: Some("textures".into()),
        })
        .unwrap();
        assert_eq!(s.notes.colour_revision, rev_before + 1);
        assert_eq!(
            s.mod_colour(s.mods.get(uid_a).unwrap()),
            Some(Category::Textures)
        );

        s.apply(&Action::ModGroupAsk {
            mods: vec![name_a.clone(), name_b.clone()],
        })
        .unwrap();
        assert_eq!(
            s.notes.grouping.as_deref(),
            Some(&[name_a.clone(), name_b.clone()][..])
        );
        s.apply(&Action::ModGroupCancel).unwrap();
        assert!(s.notes.grouping.is_none());

        s.apply(&Action::ModGroupAsk {
            mods: vec![name_a.clone(), name_b.clone()],
        })
        .unwrap();
        assert!(
            s.apply(&Action::ModGroup {
                mods: vec![name_a.clone()],
                tag: "two, tags".into(),
            })
            .is_err()
        );
        s.apply(&Action::ModGroup {
            mods: vec![name_a.clone(), name_b.clone()],
            tag: "  Late Game  ".into(),
        })
        .unwrap();
        assert!(s.notes.grouping.is_none());
        assert_eq!(s.mods.get(uid_a).unwrap().tags[0], "Late Game");
        assert!(
            s.mods
                .get(uid_a)
                .unwrap()
                .tags
                .contains(&"existing".to_string())
        );
        assert_eq!(s.mods.get(uid_b).unwrap().tags, ["Late Game"]);

        s.apply(&Action::WarnAgain {
            name: name_a.clone(),
        })
        .unwrap();
        assert!(!s.has_ignored_warnings(uid_a));
        assert_eq!(s.note_of(uid_a).unwrap().text, "Keep me");
        assert_eq!(
            s.mod_colour(s.mods.get(uid_a).unwrap()),
            Some(Category::Textures)
        );

        s.apply(&Action::ModColour {
            name: name_a,
            colour: None,
        })
        .unwrap();
        assert_eq!(s.mod_colour(s.mods.get(uid_a).unwrap()), None);
    }
}
