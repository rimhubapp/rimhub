//! What Details reads off a mod's files: what it contains, what its code does and patches, how
//! long it took to load, where its folders are and which folders the game loads from, and the
//! orders detected from the files of the active mods.
//!
//! All of it looks at the disk (the folder tree, the assemblies, `LoadFolders.xml`, the game's
//! load-time record, and every active mod's files for the detected orders), so none of it runs
//! on the window's thread: `poll` starts a read for the mod Details shows and lands it when it
//! is done. Without a waker (a headless run, a test) the read happens at once, so a snapshot
//! shows it. What was read is kept for the mods looked at lately, at most `MOST_READS`, and is
//! dropped when the game's mods or the active list change.
//!
//! Made-up mods read nothing: they get made-up facts, the same every run.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use rimstack_core::base::sentence::Sentence;
use rimstack_core::mods::describe;
use rimstack_core::mods::infer::Inferred;
use rimstack_core::mods::library::Installed;
use rimstack_core::mods::tree::folder_tree_with_files;
use rimstack_core::rimworld::code::Aim;
use rimstack_core::rimworld::{loadfolders, startup};
use rimstack_core::say;

use crate::app::App;
use crate::model::Side;

/// Facts kept for this many mods, the most recently looked at.
const MOST_READS: usize = 24;
/// More patched methods than this are cut off, as in RimStack.
const MOST_PATCHES: usize = 200;

/// What was read about one mod.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Read {
    pub contains: Sentence,
    pub code: Vec<Sentence>,
    /// "1.2 s of 31 s"; empty when the game never measured it.
    pub load_time: String,
    /// The methods its code patches and what is worth knowing about each.
    pub patches: Vec<(Sentence, Sentence)>,
    /// Each folder of the mod with the number of files in it.
    pub tree: Vec<(String, usize)>,
    /// The number and total bytes of loose texture files.
    pub textures: (usize, u64),
    pub assemblies: Vec<String>,
    /// Relative to the mod.
    pub load_folders: Vec<Sentence>,
}

/// An order found in the mod's files: it loads after `name`.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub why: Sentence,
    /// The game needs this order, rather than it only being tidy.
    pub code: bool,
}

#[derive(Default)]
pub struct Facts {
    reads: BTreeMap<u32, Read>,
    /// Least recently asked for first.
    order: Vec<u32>,
    reading: Option<(u32, Receiver<Read>)>,
    /// For which mods and active list the reads were made.
    stamp: u64,
    /// The orders detected from files, by the uid of the mod that loads after, for the active
    /// list they were detected for.
    detected: Option<(u64, BTreeMap<u32, Vec<Found>>)>,
    detecting: Option<(u64, Vec<u32>, Receiver<Vec<Inferred>>)>,
    /// The category choices under "Filed under" are open.
    pub filing: bool,
}

/// What stands for the active list and the mods read from the game, so a change drops the reads.
fn stamp_of(app: &App) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    app.game.as_ref().map(|g| g.mod_stamp).hash(&mut hasher);
    app.mods.list(Side::Active).hash(&mut hasher);
    hasher.finish()
}

impl Facts {
    pub fn of(&self, uid: u32) -> Option<&Read> {
        self.reads.get(&uid)
    }

    /// The orders detected from files for the mod, once they were read.
    pub fn detected(&self, uid: u32) -> Option<&[Found]> {
        let (_, found) = self.detected.as_ref()?;
        Some(found.get(&uid).map_or(&[], Vec::as_slice))
    }

    pub fn reading(&self) -> bool {
        self.reading.is_some() || self.detecting.is_some()
    }

    fn keep(&mut self, uid: u32, read: Read) {
        self.order.retain(|&u| u != uid);
        self.order.push(uid);
        self.reads.insert(uid, read);
        while self.order.len() > MOST_READS {
            let oldest = self.order.remove(0);
            self.reads.remove(&oldest);
        }
    }
}

/// What a read needs, owned so it can run on a thread.
struct Job {
    installed: Installed,
    version: String,
    active: HashSet<String>,
    config: Option<PathBuf>,
    game: Option<PathBuf>,
    package_id: String,
    others: Vec<(String, Vec<Aim>)>,
}

impl Job {
    fn run(self) -> Read {
        let Job {
            installed,
            version,
            active,
            config,
            game,
            package_id,
            others,
        } = self;
        let others: Vec<(&str, &[Aim])> = others
            .iter()
            .map(|(name, aims)| (name.as_str(), aims.as_slice()))
            .collect();
        let also = describe::also_patching(&installed.code.aims, &others);
        let load_folders = loadfolders::folders(&installed.path, &version, &|k| active.contains(k))
            .iter()
            .map(|folder| match folder.strip_prefix(&installed.path) {
                Ok(inside) if !inside.as_os_str().is_empty() => {
                    Sentence::Plain(inside.to_string_lossy().into_owned())
                }
                _ => say!("(the mod's own folder)"),
            })
            .collect();
        let (tree, textures) = read_tree(&installed.path);
        Read {
            contains: installed.contains(),
            code: describe::code(&installed.code.facts),
            load_time: load_time(config.as_deref(), game.as_deref(), &package_id),
            patches: describe::aims(&installed.code.aims, &also, MOST_PATCHES),
            tree,
            textures,
            assemblies: installed.assemblies(),
            load_folders,
        }
    }
}

fn read_tree(root: &Path) -> (Vec<(String, usize)>, (usize, u64)) {
    let mut textures = (0, 0);
    let tree = folder_tree_with_files(root, |path, within| {
        let under_textures = within.parent().is_some_and(|folder| {
            folder
                .iter()
                .any(|part| part.eq_ignore_ascii_case("textures"))
        });
        let is_texture = path.extension().is_some_and(|ext| {
            ["png", "dds", "jpg", "jpeg", "tga"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        });
        if under_textures && is_texture {
            textures.0 += 1;
            textures.1 += path.metadata().map_or(0, |metadata| metadata.len());
        }
    });
    (tree, textures)
}

/// "1.2 s of 31 s", from the load times the game recorded: not those of an older game.
fn load_time(config: Option<&Path>, game: Option<&Path>, package_id: &str) -> String {
    let Some(config) = config else {
        return String::new();
    };
    startup::in_words(&crate::columns::measured(config, game), package_id)
}

fn job(app: &App, uid: u32) -> Option<Job> {
    let game = app.game.as_ref()?;
    let installed = game.library.get(app.mods.get(uid)?.installed?)?;
    let patches = !installed.code.aims.is_empty();
    let others = if patches {
        app.mods
            .list(Side::Active)
            .iter()
            .filter(|&&other| other != uid)
            .filter_map(|&other| {
                let other = game.library.get(app.mods.get(other)?.installed?)?;
                Some((other.display_name().to_owned(), other.code.aims.clone()))
            })
            .collect()
    } else {
        Vec::new()
    };
    Some(Job {
        version: game.library.game_version.clone(),
        active: app
            .mods
            .list(Side::Active)
            .iter()
            .filter_map(|&u| game.library.get(app.mods.get(u)?.installed?)?.key())
            .collect(),
        config: game.paths.config.clone(),
        game: game.paths.game.clone(),
        package_id: installed
            .about
            .as_ref()
            .map(|a| a.package_id.clone())
            .unwrap_or_default(),
        installed: installed.clone(),
        others,
    })
}

/// Facts for a made-up mod, the same every run.
fn made_up(uid: u32) -> Read {
    let words: [&'static str; 4] = ["defs", "patches", "code", "textures"];
    let kinds: Vec<Sentence> = words
        .iter()
        .enumerate()
        .filter(|(at, _)| !(uid as usize + at).is_multiple_of(3) || *at == 0)
        .map(|(_, word)| Sentence::named(word))
        .collect();
    let has_code = kinds.contains(&Sentence::named("code"));
    let patches = if has_code {
        vec![
            (
                Sentence::Plain("Verse.Pawn.TickRare".into()),
                say!("postfix · while playing"),
            ),
            (
                Sentence::Plain("RimWorld.FoodUtility.WillEat".into()),
                say!("prefix"),
            ),
        ]
    } else {
        Vec::new()
    };
    Read {
        contains: Sentence::listed(kinds),
        code: if has_code {
            vec![say!("{} types", 14 + uid as i64 % 9)]
        } else {
            Vec::new()
        },
        load_time: if uid.is_multiple_of(2) {
            format!("{} ms of 31 s", 40 + uid * 7 % 300)
        } else {
            String::new()
        },
        patches,
        tree: vec![
            ("About".into(), 2),
            ("Defs/ThingDefs".into(), 3 + uid as usize % 5),
            ("Textures/Things".into(), 12 + uid as usize % 40),
            ("1.5/Assemblies".into(), usize::from(has_code)),
        ]
        .into_iter()
        .filter(|(_, files)| *files > 0)
        .collect(),
        textures: (12 + uid as usize % 40, u64::from(12 + uid % 40) * 4096),
        assemblies: if has_code {
            vec!["madeup".into()]
        } else {
            Vec::new()
        },
        load_folders: vec![
            say!("(the mod's own folder)"),
            Sentence::Plain("1.5".into()),
        ],
    }
}

/// Orders for made-up mods: the odd ones load after the mod before them, for a made-up reason.
fn made_up_orders(app: &App) -> BTreeMap<u32, Vec<Found>> {
    let active = app.mods.list(Side::Active);
    let mut found = BTreeMap::new();
    for pair in active.windows(2) {
        let (before, uid) = (pair[0], pair[1]);
        if uid % 7 != 2 {
            continue;
        }
        let Some(first) = app.mods.get(before) else {
            continue;
        };
        found.insert(
            uid,
            vec![Found {
                name: first.name.clone(),
                why: say!("patches a def that {} adds", first.name.clone()),
                code: uid % 2 == 0,
            }],
        );
    }
    found
}

/// Starts the reads Details is waiting for, and lands those that finished: the facts of the mod
/// on show, and (on the Load order tab) the orders detected from files. True when something
/// landed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    let stamp = stamp_of(app);
    if app.facts.stamp != stamp {
        let filing = app.facts.filing;
        app.facts = Facts {
            stamp,
            filing,
            ..Facts::default()
        };
        changed = true;
    }
    if let Some((uid, rx)) = &app.facts.reading {
        let uid = *uid;
        match rx.try_recv() {
            Ok(read) => {
                app.facts.reading = None;
                app.facts.keep(uid, read);
                changed = true;
            }
            Err(TryRecvError::Disconnected) => {
                app.facts.reading = None;
                changed = true;
            }
            Err(TryRecvError::Empty) => {}
        }
    }
    if let Some((for_stamp, uids, rx)) = &app.facts.detecting {
        match rx.try_recv() {
            Ok(rules) => {
                let found = by_mod(app, uids, &rules);
                let for_stamp = *for_stamp;
                app.facts.detecting = None;
                if for_stamp == stamp {
                    app.facts.detected = Some((stamp, found));
                }
                changed = true;
            }
            Err(TryRecvError::Disconnected) => {
                app.facts.detecting = None;
                changed = true;
            }
            Err(TryRecvError::Empty) => {}
        }
    }
    let Some(uid) = app.selected.filter(|&u| app.mods.get(u).is_some()) else {
        return changed;
    };
    if app.facts.reads.contains_key(&uid) {
        // Looking at it again keeps it.
        if app.facts.order.last() != Some(&uid) {
            let read = app.facts.reads[&uid].clone();
            app.facts.keep(uid, read);
        }
    } else if app.facts.reading.is_none() {
        match job(app, uid) {
            None => {
                app.facts.keep(uid, made_up(uid));
                changed = true;
            }
            Some(job) => match app.waker.clone() {
                None => {
                    app.facts.keep(uid, job.run());
                    changed = true;
                }
                Some(wake) => {
                    let (tx, rx) = mpsc::channel();
                    app.facts.reading = Some((uid, rx));
                    std::thread::spawn(move || {
                        let _ = tx.send(job.run());
                        wake();
                    });
                }
            },
        }
    }
    if app.details_tab == crate::workbench::DetailsTab::Order
        && app.facts.detected.is_none()
        && app.facts.detecting.is_none()
    {
        changed |= detect(app, stamp);
    }
    changed
}

fn detect(app: &mut App, stamp: u64) -> bool {
    let Some(game) = &app.game else {
        app.facts.detected = Some((stamp, made_up_orders(app)));
        return true;
    };
    let Some(scan) = crate::sorting::Scan::of(&app.mods, game) else {
        app.facts.detected = Some((stamp, BTreeMap::new()));
        return true;
    };
    let uids = app.mods.list(Side::Active).to_vec();
    match app.waker.clone() {
        None => {
            let rules = scan.read();
            let found = by_mod(app, &uids, &rules);
            app.facts.detected = Some((stamp, found));
            true
        }
        Some(wake) => {
            let (tx, rx) = mpsc::channel();
            app.facts.detecting = Some((stamp, uids, rx));
            std::thread::spawn(move || {
                let rules = std::panic::catch_unwind(|| scan.read());
                if let Ok(rules) = rules {
                    let _ = tx.send(rules);
                }
                drop(tx);
                wake();
            });
            false
        }
    }
}

/// The detected orders by the uid of the mod that loads after, among the active `uids` the scan
/// was made for.
fn by_mod(app: &App, uids: &[u32], rules: &[Inferred]) -> BTreeMap<u32, Vec<Found>> {
    let mut found: BTreeMap<u32, Vec<Found>> = BTreeMap::new();
    for rule in rules {
        let (Some(&first), Some(&then)) = (uids.get(rule.first), uids.get(rule.then)) else {
            continue;
        };
        let Some(first) = app.mods.get(first) else {
            continue;
        };
        found.entry(then).or_default().push(Found {
            name: first.name.clone(),
            why: rule.why.clone(),
            code: rule.code,
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Mods;
    use rimstack_core::mods::demo;

    fn app() -> App {
        App::with(Mods::new(demo::generate(20), demo::generate(60)), "test")
    }

    #[test]
    fn a_selected_made_up_mod_gets_made_up_facts() {
        let mut a = app();
        a.apply(&crate::app::Action::Select { name: "#2".into() })
            .unwrap();
        assert!(a.facts.of(2).is_none(), "nothing is read until polled");
        assert!(poll(&mut a));
        let read = a.facts.of(2).expect("read");
        assert!(!read.tree.is_empty());
        assert!(!read.load_folders.is_empty());
        assert!(!poll(&mut a), "a mod is read once");
    }

    #[test]
    fn reads_are_bounded_and_dropped_when_the_list_changes() {
        let mut a = app();
        for uid in 0..40 {
            a.selected = Some(uid);
            poll(&mut a);
        }
        assert_eq!(a.facts.reads.len(), MOST_READS);
        assert!(a.facts.of(39).is_some(), "the latest are kept");
        assert!(a.facts.of(0).is_none(), "the oldest go");
        let inactive = a.mods.list(Side::Inactive)[0];
        a.apply(&crate::app::Action::Activate {
            name: format!("#{inactive}"),
        })
        .unwrap();
        a.selected = Some(5);
        poll(&mut a);
        assert!(a.facts.of(39).is_none(), "a new active list drops them");
        assert!(a.facts.of(5).is_some());
    }

    #[test]
    fn orders_are_detected_when_the_load_order_tab_is_on_show() {
        let mut a = app();
        a.selected = a.mods.list(Side::Active).get(1).copied();
        poll(&mut a);
        assert!(a.facts.detected(a.selected.unwrap()).is_none());
        a.apply(&crate::app::Action::DetailsTab {
            tab: crate::workbench::DetailsTab::Order,
        })
        .unwrap();
        poll(&mut a);
        let all: usize = a
            .mods
            .list(Side::Active)
            .iter()
            .map(|&u| a.facts.detected(u).map_or(0, <[Found]>::len))
            .sum();
        assert!(all > 0, "some made-up mod loads after another by its files");
    }

    #[test]
    fn an_installed_mod_is_read_from_its_folder() {
        use rimstack_core::mods::library::Library;
        use rimstack_core::rimworld::paths::{ModRoot, Source};
        let root = std::env::temp_dir().join(format!("rimhub-facts-{}", std::process::id()));
        let dir = root.join("2009463077");
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::create_dir_all(dir.join("Defs").join("ThingDefs")).unwrap();
        std::fs::write(
            dir.join("About").join("About.xml"),
            "<ModMetaData><packageId>test.facts</packageId><name>Factual</name></ModMetaData>",
        )
        .unwrap();
        std::fs::write(dir.join("Defs").join("ThingDefs").join("a.xml"), "<Defs/>").unwrap();
        std::fs::create_dir_all(dir.join("Textures/Things")).unwrap();
        std::fs::create_dir_all(dir.join("1.6/textures")).unwrap();
        for (file, contents) in [
            ("Textures/Things/wall.PNG", "png"),
            ("Textures/Things/wall.dds", "texture"),
            ("1.6/textures/extra.dds", "dds"),
            ("Textures/readme.txt", "text"),
            ("About/Preview.png", "preview"),
        ] {
            std::fs::write(dir.join(file), contents).unwrap();
        }
        let roots = [ModRoot {
            path: root.clone(),
            source: Source::Workshop,
        }];
        let mut library = Library::default();
        library.installed = rimstack_core::mods::library::scan(&roots);
        let mut m = demo::generate(1).remove(0);
        m.name = "Factual".into();
        m.installed = library.ids().next().map(|(id, _)| id);
        let mut a = App::with(Mods::new(vec![m], Vec::new()), "test");
        a.game = Some(crate::game::Game::at(dir.join("ModsConfig.xml"), library));
        a.selected = Some(0);
        poll(&mut a);
        let read = a.facts.of(0).expect("read");
        assert!(
            read.tree
                .iter()
                .any(|(f, n)| f.contains("ThingDefs") && *n == 1)
        );
        assert_eq!(read.textures, (3, 13));
        assert!(read.load_time.is_empty(), "never measured");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn filing_opens_closes_and_a_chosen_category_is_kept_and_undone() {
        use crate::app::Action;
        let mut a = app();
        a.apply(&Action::DetailsFiling { open: true }).unwrap();
        assert!(a.facts.filing);
        a.apply(&Action::DetailsFiling { open: false }).unwrap();
        assert!(!a.facts.filing);
        let m = a.mods.get(3).unwrap().clone();
        a.apply(&Action::ModColour {
            name: "#3".into(),
            colour: Some("textures".into()),
        })
        .unwrap();
        assert_eq!(
            a.mod_colour(&m),
            Some(rimstack_core::mods::list::Category::Textures)
        );
        a.apply(&Action::ModColour {
            name: "#3".into(),
            colour: None,
        })
        .unwrap();
        assert_eq!(a.mod_colour(&m), None);
    }

    #[test]
    fn copying_the_folder_path_needs_a_folder() {
        use crate::app::Action;
        use crate::mod_menu::Copied;
        let mut a = app();
        let said = a.apply(&Action::ModCopy {
            name: "#3".into(),
            what: Copied::Folder,
        });
        assert!(said.unwrap_err().contains("made up"));
        assert!(a.clipboard.is_none());
    }

    #[test]
    fn ignoring_the_version_warning_goes_through_the_existing_actions() {
        use crate::app::Action;
        let mut a = app();
        let warned: Vec<u32> = (0..a.mods.total() as u32)
            .filter(|&u| a.mods.get(u).is_some_and(|m| a.mods.is_advisory(m)))
            .collect();
        let uid = *warned.first().expect("some made-up mod is warned about");
        a.apply(&Action::ModVersionIgnore {
            mods: vec![format!("#{uid}")],
            on: true,
        })
        .unwrap();
        assert!(a.version_ok(uid));
        a.apply(&Action::IgnoreAdvisories { on: true }).unwrap();
        assert!(a.issues().1.is_empty());
    }
}
