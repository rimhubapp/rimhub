//! Importing RimSort's mod tags into RimHub's notes.
//!
//! RimSort keeps them in its instance's `aux_metadata.db` (see
//! `rimstack_core::sources::rimsort_tags`). The database is read only: RimSort's files are never
//! written. Tags go into the notes' tags, whose first tag is the mod's group, so they show in the
//! lists and Sort keeps each group together.
//!
//! A tag the player set in RimHub is kept in its place; RimSort's tags are added alongside it,
//! skipping any tag the note already has in any case. The first tag (the group) is never replaced.
//!
//! The last import can be taken back until RimHub closes: it removes only the tags that import
//! added, so tags or text edited since stay as they are.

use crate::language::tr;
use crate::tr;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use rimstack_core::sources::rimsort_tags as core;

use crate::app::App;
use crate::model::{Mods, Side, rule_key};

/// Where RimSort's tags come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// RimSort's instance database, read off the window's thread.
    File(PathBuf),
    /// Made-up tags for the made-up mods: no disk.
    MadeUp {
        tags: BTreeMap<String, Vec<String>>,
        missing: usize,
    },
}

#[derive(Default)]
pub struct State {
    pub source: Option<Source>,
    reading: Option<Receiver<Result<Vec<core::Tagged>, String>>>,
    /// What the last import added, by note key, for "Undo import".
    pub added: Option<BTreeMap<String, Vec<String>>>,
}

impl State {
    pub fn is_importing(&self) -> bool {
        self.reading.is_some()
    }

    /// Replaces the source (and drops any read in progress), as a library change does.
    pub fn reset(&mut self, source: Option<Source>) {
        self.source = source;
        self.reading = None;
    }
}

/// The database of the RimSort instance in use, when RimSort keeps one.
pub fn find() -> Option<Source> {
    let (own, _) = crate::lists::default_dirs();
    let hub = own?.parent()?.to_path_buf();
    let rimsort = crate::community::rimsort_dir(&hub)?;
    core::database(&rimsort).map(Source::File)
}

/// Made-up tags on a few made-up mods, so the first-run and Settings scenes show the import.
pub fn made_up(mods: &Mods) -> Source {
    let active = mods.list(Side::Active);
    let mut tags = BTreeMap::new();
    for (at, names) in [
        (1, &["Framework"][..]),
        (2, &["QoL", "Tweaks"][..]),
        (3, &["Graphics"][..]),
    ] {
        let Some(uid) = active.get(at).copied() else {
            continue;
        };
        let Some(m) = mods.get(uid) else {
            continue;
        };
        let imported: Vec<String> = names.iter().map(|tag| (*tag).to_string()).collect();
        tags.insert(rule_key(m), imported);
    }
    Source::MadeUp { tags, missing: 2 }
}

fn read_file(database: &Path) -> Result<Vec<core::Tagged>, String> {
    core::read(database).map_err(|why| tr!("RimSort's tags couldn't be read ({})", why))
}

pub fn run(s: &mut App) -> Result<String, String> {
    if s.rimsort_tags.is_importing() {
        return Err(tr("Already importing RimSort's tags").into());
    }
    let source = s.rimsort_tags.source.clone().ok_or_else(|| {
        tr!("RimSort's tags weren't found: RimSort keeps them in its instance folder as aux_metadata.db")
    })?;
    match source {
        Source::File(database) => match &s.waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                let locale = s.settings.prefs.language.clone();
                std::thread::spawn(move || {
                    crate::language::install(locale.as_deref());
                    let _ = tx.send(read_file(&database));
                    waker();
                });
                s.rimsort_tags.reading = Some(rx);
                Ok(tr("Reading RimSort's tags…").into())
            }
            None => {
                let tagged = read_file(&database)?;
                land(s, tagged)
            }
        },
        Source::MadeUp { tags, missing } => apply(s, tags, missing),
    }
}

/// Lands tags read from the database: match them to the installed mods and add them to notes.
fn land(s: &mut App, tagged: Vec<core::Tagged>) -> Result<String, String> {
    if tagged.is_empty() {
        return Ok(tr("RimSort has no tags").into());
    }
    let library = s
        .game
        .as_ref()
        .map(|game| &game.library)
        .ok_or_else(|| tr("RimSort's tags need the installed mods").to_string())?;
    let found = core::matched(library, &tagged);
    apply(s, found.tags, found.missing)
}

fn apply(
    s: &mut App,
    tags: BTreeMap<String, Vec<String>>,
    missing: usize,
) -> Result<String, String> {
    let mut mods = 0;
    let before = s.notes.kept.clone();
    let mut added: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, tags) in tags {
        let mut note = s.notes.kept.get(&key).cloned().unwrap_or_default();
        let had = note.tags.len();
        for tag in tags {
            let tag = tag.trim();
            if tag.is_empty() {
                continue;
            }
            // Add RimSort's tag alongside the player's: an existing tag keeps its place (the
            // first one is the mod's group), and one already there in any case is skipped.
            // Players type tags in any language, so case is folded beyond ASCII.
            let folded = tag.to_lowercase();
            if !note.tags.iter().any(|t| t.to_lowercase() == folded) {
                note.tags.push(tag.to_string());
                added.entry(key.clone()).or_default().push(tag.to_string());
            }
        }
        if note.tags.len() > had {
            mods += 1;
            s.notes.kept.set(&key, note);
        }
    }
    if s.notes.kept != before {
        crate::notes::attach(s);
        s.notes.changed()?;
        // Sort groups by a mod's first tag, so a preview on show was worked out without these.
        s.sort = None;
        s.rimsort_tags.added = Some(added);
    }
    let imported = match mods {
        0 => tr("RimSort's tags are already in your notes.").to_string(),
        _ => crate::tr_n!(mods, "Tags added to {} mod.", "Tags added to {} mods."),
    };
    let missing = crate::tr_n!(
        missing,
        "{} RimSort tagged mod was not found.",
        "{} RimSort tagged mods were not found."
    );
    Ok(format!("{imported} {missing}"))
}

/// Takes back the last import: removes the tags it added that are still there.
pub fn undo(s: &mut App) -> Result<String, String> {
    let Some(added) = s.rimsort_tags.added.take() else {
        return Err(tr("No RimSort tags import to undo").into());
    };
    let mut mods = 0;
    for (key, tags) in added {
        let Some(mut note) = s.notes.kept.get(&key).cloned() else {
            continue;
        };
        let had = note.tags.len();
        let gone: Vec<String> = tags.iter().map(|t| t.to_lowercase()).collect();
        note.tags.retain(|t| !gone.contains(&t.to_lowercase()));
        if note.tags.len() < had {
            mods += 1;
            s.notes.kept.set(&key, note);
        }
    }
    if mods > 0 {
        crate::notes::attach(s);
        s.notes.changed()?;
        s.sort = None;
    }
    Ok(crate::tr_n!(
        mods,
        "Removed RimSort's tags from {} mod.",
        "Removed RimSort's tags from {} mods."
    ))
}

/// Lands a finished read; true when something changed on screen.
pub fn poll(s: &mut App) -> bool {
    let landed = match &s.rimsort_tags.reading {
        Some(rx) => match rx.try_recv() {
            Ok(read) => Some(read),
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err(tr("RimSort's tags couldn't be read").into()))
            }
        },
        None => return false,
    };
    s.rimsort_tags.reading = None;
    let Some(read) = landed else {
        return false;
    };
    s.notice = match read {
        Ok(tagged) => land(s, tagged).unwrap_or_else(|why| why),
        Err(why) => why,
    };
    true
}

pub fn describe(s: &App) -> serde_json::Value {
    serde_json::json!({
        "found": match &s.rimsort_tags.source {
            Some(Source::File(path)) => serde_json::json!(path),
            Some(Source::MadeUp { .. }) => serde_json::json!("made up"),
            None => serde_json::Value::Null,
        },
        "importing": s.rimsort_tags.is_importing(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;
    use crate::game::Game;
    use crate::model::Mods;
    use rimstack_core::kept::notes::Note;
    use rimstack_core::mods::demo;
    use rimstack_core::mods::library::{build, scan};
    use rimstack_core::rimworld::paths::{ModRoot, Source as ModSource};

    /// Two installed mods on disk, one local and one from the Workshop, with a real library.
    fn fixture(tmp: &Path) -> App {
        let local = tmp.join("game/Mods");
        let workshop = tmp.join("workshop/294100");
        for (folder, id, name) in [
            (local.join("Roads"), "ann.roads", "Roads"),
            (workshop.join("1000001"), "ann.workshop", "Workshop Mod"),
        ] {
            std::fs::create_dir_all(folder.join("About")).unwrap();
            let about = format!(
                "<ModMetaData><packageId>{id}</packageId><name>{name}</name></ModMetaData>"
            );
            std::fs::write(folder.join("About/About.xml"), about).unwrap();
        }
        let roots = [
            ModRoot {
                path: local,
                source: ModSource::Local,
            },
            ModRoot {
                path: workshop,
                source: ModSource::Workshop,
            },
        ];
        let library = build(scan(&roots), &[], "1.6");
        let mut active = demo::generate(2);
        active[0].id = "ann.roads".into();
        active[0].name = "Roads".into();
        active[1].id = "ann.workshop".into();
        active[1].name = "Workshop Mod".into();
        let mut app = App::with(Mods::new(active, Vec::new()), "test");
        app.game = Some(Game::at(tmp.join("ModsConfig.xml"), library));
        app
    }

    /// A small database as RimSort writes one.
    fn write_database(path: &Path, mods: &[(&Path, Option<&str>, &[&str])]) {
        let made = rusqlite::Connection::open(path).unwrap();
        made.execute_batch(
            "CREATE TABLE mod_tags (id INTEGER NOT NULL, tag VARCHAR NOT NULL, PRIMARY KEY (id), UNIQUE (tag));
             CREATE TABLE auxiliary_metadata (path VARCHAR NOT NULL, published_file_id VARCHAR, PRIMARY KEY (path));
             CREATE TABLE tags_table (left_id INTEGER, right_id INTEGER);",
        )
        .unwrap();
        for (folder, id, tags) in mods {
            let folder = folder.to_string_lossy().into_owned();
            made.execute(
                "INSERT INTO auxiliary_metadata VALUES (?1, ?2)",
                (folder.as_str(), id),
            )
            .unwrap();
            for tag in *tags {
                made.execute("INSERT OR IGNORE INTO mod_tags (tag) VALUES (?1)", [tag])
                    .unwrap();
                made.execute(
                    "INSERT INTO tags_table SELECT ?1, id FROM mod_tags WHERE tag = ?2",
                    (folder.as_str(), tag),
                )
                .unwrap();
            }
        }
    }

    #[test]
    fn rim_sort_tags_are_added_to_notes_and_existing_tags_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut app = fixture(root);
        let database = root.join("RimSort/instances/Default/aux_metadata.db");
        std::fs::create_dir_all(database.parent().unwrap()).unwrap();
        let roads = root.join("game/Mods/Roads");
        let old_workshop = root.join("old/Steam/294100/1000001");
        write_database(
            &database,
            &[
                (&roads, None, &["travel", "keep"]),
                (&old_workshop, Some("1000001"), &["graphics"]),
                (&root.join("gone"), Some("1000009"), &["missing"]),
            ],
        );
        let before_database = std::fs::read(&database).unwrap();
        app.rimsort_tags.reset(Some(Source::File(database.clone())));

        let roads_uid = app.find("Roads").unwrap();
        let roads_key = rule_key(app.mods.get(roads_uid).unwrap());
        app.notes.kept.set(
            &roads_key,
            Note {
                tags: vec!["mine".into(), "KEEP".into()],
                text: "mine".into(),
                ..Note::default()
            },
        );
        crate::notes::attach(&mut app);
        let notes_file = root.join("RimHub/notes.json");
        app.notes.path = Some(notes_file.clone());
        let order = app.mods.list(Side::Active).to_vec();

        app.apply(&Action::RimSortTagsImport).unwrap();
        assert_eq!(
            app.notice,
            "Tags added to 2 mods. 1 RimSort tagged mod was not found."
        );
        assert_eq!(
            app.mods.list(Side::Active),
            order,
            "the load order is untouched"
        );

        // The player's tags stay first and in place; RimSort's are alongside, a duplicate skipped.
        let note = app.notes.kept.get(&roads_key).unwrap();
        assert_eq!(note.tags, ["mine", "KEEP", "travel"]);
        assert_eq!(note.text, "mine");
        let m = app.mods.get(roads_uid).unwrap();
        assert_eq!(m.tags, ["mine", "KEEP", "travel"]);
        assert_eq!(m.sub, "mine", "the player's first tag is still the group");

        // A Workshop mod is matched by its Workshop id even when its folder moved.
        let workshop_uid = app.find("Workshop Mod").unwrap();
        let workshop = app
            .notes
            .kept
            .get(&rule_key(app.mods.get(workshop_uid).unwrap()))
            .unwrap();
        assert_eq!(workshop.tags, ["graphics"]);
        let w = app.mods.get(workshop_uid).unwrap();
        assert_eq!(w.tags, ["graphics"]);
        assert_eq!(w.sub, "graphics", "the first RimSort tag is the group");
        assert_eq!(
            app.notes.kept.len(),
            2,
            "the uninstalled tagged mod is skipped"
        );

        // The notes are kept in RimHub's file and RimSort's database is only read.
        let kept = rimstack_core::kept::notes::Notes::read(&notes_file);
        assert_eq!(
            kept.get(&roads_key).unwrap().tags,
            ["mine", "KEEP", "travel"]
        );
        assert_eq!(std::fs::read(&database).unwrap(), before_database);

        // Importing again adds no duplicate tags, and says so.
        app.apply(&Action::RimSortTagsImport).unwrap();
        assert_eq!(
            app.notice,
            "RimSort's tags are already in your notes. 1 RimSort tagged mod was not found."
        );
        assert_eq!(
            app.notes.kept.get(&roads_key).unwrap().tags,
            ["mine", "KEEP", "travel"]
        );
    }

    #[test]
    fn made_up_tags_import_through_the_action_and_group_by_first_tag() {
        let mut app = App::demo();
        app.apply(&Action::RimSortTagsImport).unwrap();
        assert_eq!(
            app.notice,
            "Tags added to 3 mods. 2 RimSort tagged mods were not found."
        );
        let active = app.mods.list(Side::Active).to_vec();
        assert_eq!(app.mods.get(active[1]).unwrap().sub, "Framework");
        assert_eq!(app.mods.get(active[2]).unwrap().tags, ["QoL", "Tweaks"]);
    }

    #[test]
    fn undo_removes_only_what_the_import_added() {
        let mut app = App::demo();
        let active = app.mods.list(Side::Active).to_vec();
        let key = rule_key(app.mods.get(active[2]).unwrap());
        // A tag the player had before the import, and text they write after it, both stay.
        let mut note = app.notes.kept.get(&key).cloned().unwrap_or_default();
        note.tags = vec!["mine".into()];
        app.notes.kept.set(&key, note);
        app.apply(&Action::RimSortTagsImport).unwrap();
        let mut note = app.notes.kept.get(&key).cloned().unwrap();
        assert_eq!(note.tags, ["mine", "QoL", "Tweaks"]);
        note.text = "Written after".into();
        app.notes.kept.set(&key, note);

        app.apply(&Action::RimSortTagsUndo).unwrap();
        assert_eq!(app.notice, "Removed RimSort's tags from 3 mods.");
        let note = app.notes.kept.get(&key).unwrap();
        assert_eq!(
            (note.tags.as_slice(), note.text.as_str()),
            (&["mine".to_string()][..], "Written after")
        );
        assert!(
            app.notes
                .kept
                .get(&rule_key(app.mods.get(active[1]).unwrap()))
                .is_none()
        );
        assert!(app.apply(&Action::RimSortTagsUndo).is_err(), "only once");
    }
}
