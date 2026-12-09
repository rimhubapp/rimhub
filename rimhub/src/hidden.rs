//! Textures set aside: a texture inside a mod renamed with `.rimstack-hidden` added, so the game
//! skips it, and recorded so it can be put back exactly (`rimstack_core::mods::hidden`). A PNG's
//! DDS twin goes and comes back with it. Nothing is ever edited or deleted, and a file of the
//! same name that has come back meanwhile (Steam restoring it) is never overwritten.
//!
//! **Where the record lives.** `hidden.json` in `<data>/RimHub` (`brand::FOLDER`), RimStack's
//! format. RimStack's own `<data>/RimStack/hidden.json` is read too, so textures RimStack set aside
//! show here and can be put back; that file is never written (RimStack drops a record whose file
//! is back the next time it looks). The renamed files keep RimStack's suffix, so either app
//! recognizes them.
//!
//! **Safety.** Renames run on a thread and land in `App::poll` (in place headless). Only a real
//! window on the installed game has a record path; headless runs and tests without one refuse to
//! rename anything, and tests point `SetAside::at` at a temp dir. Made-up mods get made-up set-aside
//! files kept in memory, and nothing touches the disk.

use crate::language::tr;
use crate::{tr, tr_n};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use rimstack_core::mods::hidden::Hidden;

use crate::app::{Action, App};
use crate::model::Side;

#[derive(Default)]
pub struct SetAside {
    /// RimHub's own record.
    pub ours: Hidden,
    /// Where RimHub's record is kept; `None` refuses to rename a real mod's files.
    pub path: Option<PathBuf>,
    /// RimStack's record: read, never written.
    pub theirs: Hidden,
    /// Made-up mods' set-aside textures, by `uid`, as paths inside the mod.
    pub made_up: BTreeMap<u32, BTreeSet<String>>,
    job: Option<Receiver<Done>>,
}

/// A finished rename: both records as they now are, and what to say.
struct Done {
    ours: Hidden,
    theirs: Hidden,
    said: Result<String, String>,
    /// Each texture whose state changed: `true` set aside, `false` put back. The Textures
    /// screen follows these without reading the disk again.
    changed: Vec<(PathBuf, bool)>,
    /// What takes it back from the journal; `None` when nothing was renamed and recorded.
    undo: Option<serde_json::Value>,
}

/// The PNGs set aside in the mod at `folder`, by either record.
fn aside_in(ours: &Hidden, theirs: &Hidden, folder: &Path) -> BTreeSet<PathBuf> {
    ours.in_mod(folder)
        .into_iter()
        .chain(theirs.in_mod(folder))
        .filter(|p| is_png(p))
        .map(Path::to_path_buf)
        .collect()
}

/// RimHub's record and RimStack's, under the system's data folder.
pub fn default_files() -> (Option<PathBuf>, Option<PathBuf>) {
    let (own, rimstack) = crate::lists::default_dirs();
    let file = |lists: Option<PathBuf>| Some(lists?.parent()?.join("hidden.json"));
    (file(own), file(rimstack))
}

fn is_png(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png"))
}

/// `file` as written inside the mod, `/`-separated, the way the Files tab shows it.
fn inside(folder: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(folder).unwrap_or(file);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// A path inside a mod as given (`Textures/Things/Wall.png`), refused when it reaches out.
fn within(folder: &Path, file: &str) -> Result<PathBuf, String> {
    let rel = Path::new(file.trim());
    let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
    if file.trim().is_empty() || !plain {
        return Err(tr!("{} isn't a file inside the mod", format!("{file:?}")));
    }
    Ok(folder.join(rel))
}

impl SetAside {
    /// The records at `own` (RimHub's) and `rimstack` (read only). Small, read once before the
    /// window opens, as `rules.json` is.
    pub fn at(own: PathBuf, rimstack: Option<&Path>) -> SetAside {
        SetAside {
            ours: Hidden::read(&own),
            theirs: rimstack.map(Hidden::read).unwrap_or_default(),
            path: Some(own),
            ..SetAside::default()
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The textures set aside in the mod at `folder` (PNGs; each one's DDS goes with it), as
    /// paths inside the mod.
    pub fn in_folder(&self, folder: &Path) -> Vec<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        for p in self
            .ours
            .in_mod(folder)
            .into_iter()
            .chain(self.theirs.in_mod(folder))
        {
            if is_png(p) {
                out.insert(inside(folder, p));
            }
        }
        out.into_iter().collect()
    }
}

impl App {
    /// The folder of an installed mod.
    fn mod_folder(&self, uid: u32) -> Option<PathBuf> {
        let at = self.mods.get(uid)?.installed?;
        Some(self.game.as_ref()?.library.get(at)?.path.clone())
    }

    /// The textures set aside in `uid`, as paths inside the mod.
    pub fn set_aside(&self, uid: u32) -> Vec<String> {
        if let Some(files) = self.hidden.made_up.get(&uid) {
            return files.iter().cloned().collect();
        }
        match self.mod_folder(uid) {
            Some(folder) => self.hidden.in_folder(&folder),
            None => Vec::new(),
        }
    }
}

/// Made-up textures set aside in one made-up texture mod, so the Files tab shows what that
/// looks like. Memory only.
pub fn made_up(s: &mut App) {
    let pick = s.mods.list(Side::Active).iter().copied().find(|&u| {
        s.mods
            .get(u)
            .is_some_and(|m| m.category == rimstack_core::mods::list::Category::Textures)
    });
    if let Some(uid) = pick {
        let files = [
            "Textures/Things/Building/Wall_Atlas.png",
            "Textures/UI/Icons/Stockpile.png",
        ];
        s.hidden
            .made_up
            .insert(uid, files.iter().map(|f| f.to_string()).collect());
    }
}

/// What a job does to the records.
enum Op {
    Hide(PathBuf),
    Unhide(PathBuf),
    UnhideAll(PathBuf),
}

/// Runs on a thread (or in place headless): renames, then keeps RimHub's record at once, so the
/// record never lags behind the disk.
fn work(mut ours: Hidden, mut theirs: Hidden, path: PathBuf, op: Op, shown: String) -> Done {
    // The Textures screen writes the same record from its own thread, so start from what's on
    // disk rather than this copy, which may be older.
    if path.is_file() {
        ours = Hidden::read(&path);
    }
    // What the job can change: one file, or every file in one mod.
    let scope = match &op {
        Op::Hide(file) | Op::Unhide(file) => file.clone(),
        Op::UnhideAll(folder) => folder.clone(),
    };
    let before = aside_in(&ours, &theirs, &scope);
    let said = (|| -> Result<String, String> {
        let e = |why: rimstack_core::base::error::Error| why.to_string();
        let said = match op {
            Op::Hide(file) => {
                ours.hide(&file).map_err(e)?;
                tr!(
                    "Set aside {} in {}: the game skips it",
                    name_of(&file),
                    shown
                )
            }
            Op::Unhide(file) => {
                let back = file.exists();
                if theirs.in_mod(&file).contains(&file.as_path()) {
                    theirs.unhide(&file).map_err(e)?;
                }
                ours.unhide(&file).map_err(e)?;
                match back {
                    true => tr!(
                        "{} in {} was already back (Steam restored it); the set-aside copy is left as it is",
                        name_of(&file),
                        shown
                    ),
                    false => tr!("Put back {} in {}", name_of(&file), shown),
                }
            }
            Op::UnhideAll(folder) => {
                let n =
                    theirs.unhide_all(&folder).map_err(e)? + ours.unhide_all(&folder).map_err(e)?;
                tr_n!(
                    n,
                    "Put back {} texture in {}",
                    "Put back {} textures in {}",
                    shown
                )
            }
        };
        ours.write(&path)
            .map_err(|why| tr!("The record of set-aside files wasn't kept: {}", why))?;
        Ok(said)
    })();
    let after = aside_in(&ours, &theirs, &scope);
    let changed: Vec<(PathBuf, bool)> = before
        .difference(&after)
        .map(|p| (p.clone(), false))
        .chain(after.difference(&before).map(|p| (p.clone(), true)))
        .collect();
    // Only a change recorded can be taken back.
    let undo = said
        .is_ok()
        .then(|| crate::textures::journalled(&changed))
        .flatten();
    Done {
        ours,
        theirs,
        said,
        changed,
        undo,
    }
}

fn name_of(file: &Path) -> String {
    file.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    let name = match action {
        Action::HideFile { name, .. }
        | Action::UnhideFile { name, .. }
        | Action::UnhideAll { name } => name,
        _ => unreachable!("only set-aside actions reach here"),
    };
    let uid = s
        .find(name)
        .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
    let shown = s.mods.get(uid).map_or(String::new(), |m| m.name.clone());
    // The Textures screen writes the same record from its own thread: one at a time.
    if s.textures.is_running() {
        return Err(tr("Wait for the Textures screen's job to finish").into());
    }
    // Made-up mods: the record only, nothing on disk.
    if s.game.is_none() || s.mods.get(uid).is_some_and(|m| m.installed.is_none()) {
        return made_up_run(s, uid, &shown, action);
    }
    if s.hidden.busy() {
        return Err(tr("Still renaming files: try again in a moment").into());
    }
    let folder = s
        .mod_folder(uid)
        .ok_or_else(|| tr!("{} isn't installed", shown))?;
    let Some(path) = s.hidden.path.clone() else {
        return Err(tr("RimHub renames a mod's files only in its window on your game").into());
    };
    let op = match action {
        Action::HideFile { file, .. } => {
            let file = within(&folder, file)?;
            if !is_png(&file) {
                return Err(tr!("{} isn't a texture (a .png)", name_of(&file)));
            }
            if s.hidden.ours.in_mod(&file).contains(&file.as_path()) {
                return Err(tr!("{} is already set aside", name_of(&file)));
            }
            if !file.is_file() {
                return Err(tr!("{} has no file {}", shown, inside(&folder, &file)));
            }
            Op::Hide(file)
        }
        Action::UnhideFile { file, .. } => {
            let file = within(&folder, file)?;
            let recorded = |h: &Hidden| h.in_mod(&file).contains(&file.as_path());
            if !recorded(&s.hidden.ours) && !recorded(&s.hidden.theirs) {
                return Err(tr!("{} isn't set aside", name_of(&file)));
            }
            Op::Unhide(file)
        }
        _ => {
            if s.hidden.in_folder(&folder).is_empty() {
                return Err(tr!("Nothing in {} is set aside", shown));
            }
            Op::UnhideAll(folder)
        }
    };
    let (ours, theirs) = (s.hidden.ours.clone(), s.hidden.theirs.clone());
    match &s.waker {
        Some(waker) => {
            let (tx, rx) = channel();
            let waker = waker.clone();
            let locale = s.settings.prefs.language.clone();
            std::thread::spawn(move || {
                crate::language::install(locale.as_deref());
                let _ = tx.send(work(ours, theirs, path, op, shown));
                waker();
            });
            s.hidden.job = Some(rx);
            Ok(tr("Renaming…").into())
        }
        None => land(s, work(ours, theirs, path, op, shown)),
    }
}

fn land(s: &mut App, done: Done) -> Result<String, String> {
    s.hidden.ours = done.ours;
    s.hidden.theirs = done.theirs;
    crate::textures::set_aside_changed(s, &done.changed);
    if let (Ok(what), Some(undo)) = (&done.said, done.undo) {
        s.history
            .note(crate::textures::JOURNAL, "image", what.clone(), undo);
    }
    done.said
}

/// Lands a finished rename; true when something changed on screen.
pub fn poll(s: &mut App) -> bool {
    let Some(rx) = &s.hidden.job else {
        return false;
    };
    let Ok(done) = rx.try_recv() else {
        return false;
    };
    s.hidden.job = None;
    s.notice = match land(s, done) {
        Ok(said) | Err(said) => said,
    };
    true
}

fn made_up_run(s: &mut App, uid: u32, shown: &str, action: &Action) -> Result<String, String> {
    let files = s.hidden.made_up.entry(uid).or_default();
    let mut changed = Vec::new();
    let said = match action {
        Action::HideFile { file, .. } => {
            let file = file.trim().replace('\\', "/");
            within(Path::new("mod"), &file)?;
            if !is_png(Path::new(&file)) {
                return Err(tr!("{} isn't a texture (a .png)", file));
            }
            if !files.insert(file.clone()) {
                return Err(tr!("{} is already set aside", file));
            }
            changed.push((file.clone(), true));
            tr!(
                "Set aside {} in {} (made up: nothing on disk changed)",
                file,
                shown
            )
        }
        Action::UnhideFile { file, .. } => {
            let file = file.trim().replace('\\', "/");
            if !files.remove(&file) {
                return Err(tr!("{} isn't set aside", file));
            }
            changed.push((file.clone(), false));
            tr!("Put back {} in {}", file, shown)
        }
        _ => {
            let n = files.len();
            if n == 0 {
                s.hidden.made_up.remove(&uid);
                return Err(tr!("Nothing in {} is set aside", shown));
            }
            changed.extend(std::mem::take(files).into_iter().map(|f| (f, false)));
            tr_n!(
                n,
                "Put back {} texture in {}",
                "Put back {} textures in {}",
                shown
            )
        }
    };
    if s.hidden.made_up.get(&uid).is_some_and(BTreeSet::is_empty) {
        s.hidden.made_up.remove(&uid);
    }
    crate::textures::made_up_set_aside_changed(s, uid, &changed);
    // With a game, this is a mod that isn't installed: there's nothing to keep a record of.
    if s.game.is_none() {
        let undo = crate::textures::made_up_journalled(uid, &changed);
        s.history
            .note(crate::textures::JOURNAL, "image", said.clone(), undo);
    }
    Ok(said)
}

/// Set-aside textures in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let mods: Vec<_> = Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter().copied())
        .filter_map(|uid| {
            let files = s.set_aside(uid);
            (!files.is_empty()).then(|| {
                let name = s.mods.get(uid).map_or("", |m| m.name.as_str());
                serde_json::json!({ "uid": uid, "name": name, "files": files })
            })
        })
        .take(20)
        .collect();
    serde_json::json!({
        "mods": mods,
        "kept_in": s.hidden.path,
        "renaming": s.hidden.busy(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimstack_core::mods::library::{Library, scan};
    use rimstack_core::rimworld::paths::{ModRoot, Source};
    use std::fs;

    /// One made-up mod installed in a temp dir, with two textures; never the real game.
    fn installed() -> (tempfile::TempDir, App, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("mods/Walls");
        fs::create_dir_all(dir.join("About")).unwrap();
        fs::create_dir_all(dir.join("Textures/Things")).unwrap();
        fs::write(
            dir.join("About/About.xml"),
            "<ModMetaData><packageId>test.walls</packageId><name>Walls</name></ModMetaData>",
        )
        .unwrap();
        fs::write(dir.join("Textures/Things/Wall.png"), "png").unwrap();
        fs::write(dir.join("Textures/Things/Wall.dds"), "dds").unwrap();
        fs::write(dir.join("Textures/Things/Door.png"), "door").unwrap();
        let roots = [ModRoot {
            path: tmp.path().join("mods"),
            source: Source::Local,
        }];
        let mut library = Library::default();
        library.installed = scan(&roots);
        let mut m = rimstack_core::mods::demo::generate(1).remove(0);
        m.name = "Walls".into();
        m.id = "test.walls".into();
        m.installed = library.ids().next().map(|(id, _)| id);
        let mut s = App::with(crate::model::Mods::new(vec![m], Vec::new()), "test");
        s.game = Some(crate::game::Game::at(
            tmp.path().join("ModsConfig.xml"),
            library,
        ));
        (tmp, s, dir)
    }

    fn hide(file: &str) -> Action {
        Action::HideFile {
            name: "Walls".into(),
            file: file.into(),
        }
    }

    #[test]
    fn a_texture_is_set_aside_with_its_dds_recorded_and_put_back_exactly() {
        let (tmp, mut s, dir) = installed();
        let record = tmp.path().join("data/RimHub/hidden.json");
        s.hidden = SetAside::at(record.clone(), None);
        s.apply(&hide("Textures/Things/Wall.png")).unwrap();
        let things = dir.join("Textures/Things");
        assert!(!things.join("Wall.png").exists() && !things.join("Wall.dds").exists());
        assert!(things.join("Wall.png.rimstack-hidden").exists());
        assert!(things.join("Wall.dds.rimstack-hidden").exists());
        assert_eq!(s.set_aside(0), ["Textures/Things/Wall.png"]);
        assert_eq!(Hidden::read(&record), s.hidden.ours, "kept at once");

        assert!(s.apply(&hide("Textures/Things/Wall.png")).is_err());
        assert!(s.apply(&hide("About/About.xml")).is_err(), "only textures");
        assert!(s.apply(&hide("../outside.png")).is_err());
        assert!(s.apply(&hide("Textures/Nope.png")).is_err());

        s.apply(&Action::UnhideFile {
            name: "Walls".into(),
            file: "Textures/Things/Wall.png".into(),
        })
        .unwrap();
        assert_eq!(fs::read_to_string(things.join("Wall.png")).unwrap(), "png");
        assert_eq!(fs::read_to_string(things.join("Wall.dds")).unwrap(), "dds");
        assert!(s.set_aside(0).is_empty());
        assert_eq!(Hidden::read(&record), Hidden::default());
    }

    #[test]
    fn the_textures_screen_follows_what_the_files_tab_sets_aside_and_puts_back() {
        use crate::textures::{Pair, Scan, Shared};
        let (tmp, mut s, dir) = installed();
        s.hidden = SetAside::at(tmp.path().join("data/RimHub/hidden.json"), None);
        let wall = dir.join("Textures/Things/Wall.png");
        let shared = Shared {
            name: "things/wall".into(),
            earlier: tmp.path().join("other/Textures/Things/Wall.png"),
            later: wall.clone(),
            earlier_hidden: false,
            later_hidden: false,
            earlier_bytes: 0,
            later_bytes: 0,
            earlier_size: None,
            later_size: None,
        };
        s.textures.scan = Some(Scan {
            pairs: vec![Pair {
                earlier: 7,
                later: 0,
                textures: vec![shared],
            }],
            ..Scan::default()
        });
        let later_hidden = |s: &App| s.textures.pairs()[0].textures[0].later_hidden;
        s.apply(&hide("Textures/Things/Wall.png")).unwrap();
        assert!(later_hidden(&s), "set aside shows on Textures at once");
        s.apply(&Action::UnhideAll {
            name: "Walls".into(),
        })
        .unwrap();
        assert!(!later_hidden(&s), "and put back");
        assert!(wall.exists());
    }

    #[test]
    fn all_of_a_mod_comes_back_including_what_rimstack_set_aside_whose_record_is_left() {
        let (tmp, mut s, dir) = installed();
        let things = dir.join("Textures/Things");
        let theirs_file = tmp.path().join("data/RimStack/hidden.json");
        let mut theirs = Hidden::default();
        theirs.hide(&things.join("Door.png")).unwrap();
        theirs.write(&theirs_file).unwrap();
        let written = fs::read_to_string(&theirs_file).unwrap();

        s.hidden = SetAside::at(
            tmp.path().join("data/RimHub/hidden.json"),
            Some(&theirs_file),
        );
        assert_eq!(s.set_aside(0), ["Textures/Things/Door.png"]);
        s.apply(&hide("Textures/Things/Wall.png")).unwrap();
        assert_eq!(s.set_aside(0).len(), 2);
        s.apply(&Action::UnhideAll {
            name: "Walls".into(),
        })
        .unwrap();
        assert!(s.notice.contains("Put back 2 textures"), "{}", s.notice);
        for f in ["Wall.png", "Wall.dds", "Door.png"] {
            assert!(things.join(f).exists(), "{f} is back");
        }
        assert!(s.set_aside(0).is_empty());
        assert_eq!(
            fs::read_to_string(&theirs_file).unwrap(),
            written,
            "RimStack's record is never written"
        );
        assert!(
            s.apply(&Action::UnhideAll {
                name: "Walls".into()
            })
            .is_err()
        );
    }

    #[test]
    fn files_tab_changes_are_in_the_journal_and_taken_back() {
        let (tmp, mut s, dir) = installed();
        s.hidden = SetAside::at(tmp.path().join("data/RimHub/hidden.json"), None);
        s.textures.files = Some(crate::textures::Files {
            own: tmp.path().join("data/RimHub"),
            theirs: tmp.path().join("data/RimStack"),
        });
        let (wall, dds) = (
            dir.join("Textures/Things/Wall.png"),
            dir.join("Textures/Things/Wall.dds"),
        );
        s.apply(&hide("Textures/Things/Wall.png")).unwrap();
        let entry = s.history.kept.journal.last().unwrap().clone();
        assert_eq!(entry.kind, crate::textures::JOURNAL);
        assert!(entry.what.contains("Wall.png"), "{}", entry.what);
        assert!(s.history.takes_back(&entry));

        s.apply(&Action::HistoryTakeBack { id: entry.id }).unwrap();
        assert!(wall.exists() && dds.exists(), "{}", s.notice);
        assert!(s.set_aside(0).is_empty());

        // Putting back is a change of its own, and taking it back sets the file aside again.
        s.apply(&hide("Textures/Things/Wall.png")).unwrap();
        s.apply(&Action::UnhideAll {
            name: "Walls".into(),
        })
        .unwrap();
        let entry = s.history.kept.journal.last().unwrap().clone();
        s.apply(&Action::HistoryTakeBack { id: entry.id }).unwrap();
        assert!(!wall.exists() && !dds.exists(), "{}", s.notice);
        assert_eq!(s.set_aside(0), ["Textures/Things/Wall.png"]);
    }

    #[test]
    fn made_up_files_tab_changes_are_in_the_journal_and_taken_back() {
        let mut s = App::demo();
        let name = s.mods.get(0).unwrap().name.clone();
        let file = "Textures/Things/Wall.png";
        s.apply(&Action::HideFile {
            name,
            file: file.into(),
        })
        .unwrap();
        let entry = s.history.kept.journal.last().unwrap().clone();
        s.apply(&Action::HistoryTakeBack { id: entry.id }).unwrap();
        assert!(s.set_aside(0).is_empty());
    }

    #[test]
    fn a_file_steam_restored_is_never_overwritten() {
        let (tmp, mut s, dir) = installed();
        s.hidden = SetAside::at(tmp.path().join("hidden.json"), None);
        s.apply(&hide("Textures/Things/Door.png")).unwrap();
        let door = dir.join("Textures/Things/Door.png");
        fs::write(&door, "restored").unwrap();
        s.apply(&Action::UnhideFile {
            name: "Walls".into(),
            file: "Textures/Things/Door.png".into(),
        })
        .unwrap();
        assert!(s.notice.contains("already back"), "{}", s.notice);
        assert_eq!(
            s.history.kept.journal.len(),
            1,
            "nothing was renamed, so there's nothing new to take back"
        );
        assert_eq!(fs::read_to_string(&door).unwrap(), "restored");
        assert!(
            dir.join("Textures/Things/Door.png.rimstack-hidden")
                .exists()
        );
    }

    #[test]
    fn without_a_record_nothing_real_is_renamed() {
        let (_tmp, mut s, dir) = installed();
        let refused = s.apply(&hide("Textures/Things/Wall.png")).unwrap_err();
        assert!(refused.contains("window"), "{refused}");
        assert!(dir.join("Textures/Things/Wall.png").exists());
    }

    #[test]
    fn made_up_mods_set_aside_in_memory_only() {
        let mut s = App::demo();
        let (&uid, files) = s.hidden.made_up.iter().next().expect("a made-up one");
        assert_eq!(files.len(), 2);
        let name = format!("#{uid}");
        s.apply(&Action::HideFile {
            name: name.clone(),
            file: "Textures/Extra.png".into(),
        })
        .unwrap();
        assert_eq!(s.set_aside(uid).len(), 3);
        s.apply(&Action::UnhideFile {
            name: name.clone(),
            file: "Textures/Extra.png".into(),
        })
        .unwrap();
        s.apply(&Action::UnhideAll { name: name.clone() }).unwrap();
        assert!(s.set_aside(uid).is_empty());
        assert!(s.apply(&Action::UnhideAll { name }).is_err());
    }
}
