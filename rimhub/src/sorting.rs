//! Sort, shown before it is kept: the order `rimstack-core` works out from the mods' own rules
//! (requirements, load-after and load-before) and their categories, with the reason for each move.

use crate::language::tr;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;

use rimstack_core::mods::community::Community;
use rimstack_core::mods::infer::{self, Inferred};
use rimstack_core::mods::library::{Installed, Library};
use rimstack_core::mods::list::Category;
use rimstack_core::mods::list::Mod;
use rimstack_core::mods::ordering::{self, Sources};
use rimstack_core::mods::sort_reasons;
use rimstack_core::mods::userrules::UserRules;
use rimstack_core::rimworld::about::About;
use rimstack_core::rimworld::loadfolders;
use rimstack_core::rimworld::paths::Source;
use serde::Serialize;

use crate::game::Game;
use crate::model::{Mods, Side};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Move {
    pub uid: u32,
    pub name: String,
    /// 1-based places, as the load order numbers them.
    pub from: usize,
    pub to: usize,
    pub group: &'static str,
    pub why: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub order: Vec<u32>,
    /// Where each mod sits after the sort: a rule can keep a mod in an earlier category.
    pub categories: Vec<(u32, Category)>,
    pub moves: Vec<Move>,
}

impl Preview {
    /// The moves in the groups their reasons fall in, groups in first-seen order.
    pub fn grouped(&self) -> Vec<(&'static str, Vec<&Move>)> {
        let mut groups: Vec<(&'static str, Vec<&Move>)> = Vec::new();
        for m in &self.moves {
            match groups.iter_mut().find(|(g, _)| *g == m.group) {
                Some((_, list)) => list.push(m),
                None => groups.push((m.group, vec![m])),
            }
        }
        groups
    }
}

/// The rules beyond the mods' own that Sort follows: yours always, the community's when
/// downloaded and switched on.
#[derive(Clone, Copy)]
pub struct Extra<'a> {
    pub yours: &'a UserRules,
    pub community: Option<&'a Community>,
    pub hints: bool,
}

/// File-derived rules refer to positions in this exact active order.
#[derive(PartialEq, Eq)]
pub struct Scan {
    config: PathBuf,
    version: String,
    game_assemblies: HashSet<String>,
    active: Vec<Member>,
}

#[derive(PartialEq, Eq)]
struct Member {
    uid: u32,
    name: String,
    root: PathBuf,
    key: Option<String>,
    official: bool,
}

impl Scan {
    pub fn of(mods: &Mods, game: &Game) -> Option<Self> {
        let library = &game.library;
        let active: Vec<_> = mods
            .list(Side::Active)
            .iter()
            .map(|&uid| {
                let m = mods.get(uid).expect("active mod");
                let installed = m.installed.and_then(|id| library.get(id));
                Member {
                    uid,
                    name: m.name.clone(),
                    root: installed.map(|m| m.path.clone()).unwrap_or_default(),
                    key: installed.and_then(Installed::key),
                    official: installed.is_some_and(|m| m.source == Source::Official),
                }
            })
            .collect();
        active
            .iter()
            .any(|m| !m.root.as_os_str().is_empty())
            .then(|| Self {
                config: game.config.clone(),
                version: library.game_version.clone(),
                game_assemblies: library.game_assemblies.clone(),
                active,
            })
    }

    pub fn read(&self) -> Vec<Inferred> {
        let active: HashSet<_> = self
            .active
            .iter()
            .filter_map(|m| m.key.as_deref())
            .collect();
        let scanned: Vec<_> = self
            .active
            .iter()
            .map(|m| {
                if m.root.as_os_str().is_empty() {
                    return infer::Scanned::default();
                }
                let folders =
                    loadfolders::folders(&m.root, &self.version, &|key| active.contains(key));
                infer::scan(&folders, &self.game_assemblies)
            })
            .collect();
        let names: Vec<_> = self.active.iter().map(|m| m.name.clone()).collect();
        let official: Vec<_> = self.active.iter().map(|m| m.official).collect();
        let roots: Vec<_> = self.active.iter().map(|m| m.root.clone()).collect();
        infer::infer(
            &scanned.iter().collect::<Vec<_>>(),
            &names,
            &official,
            &roots,
        )
    }
}

pub struct Pending {
    pub scan: Arc<Scan>,
    pub result: mpsc::Receiver<Vec<Inferred>>,
}

impl Pending {
    pub fn start(scan: Scan, waker: rune::Waker) -> Result<Self, String> {
        let scan = Arc::new(scan);
        let input = Arc::clone(&scan);
        let (send, result) = mpsc::channel();
        thread::Builder::new()
            .name("sort-file-scan".into())
            .spawn(move || {
                // Drop the sender before waking the window, even if the worker fails.
                let rules = std::panic::catch_unwind(|| input.read());
                if let Ok(rules) = rules {
                    let _ = send.send(rules);
                }
                drop(send);
                waker();
            })
            .map_err(|_| tr("Could not start checking mod files").to_owned())?;
        Ok(Self { scan, result })
    }
}

pub fn preview(mods: &Mods, library: &Library, extra: Extra, from_files: &[Inferred]) -> Preview {
    let uids = mods.list(Side::Active).to_vec();
    let mut before: Vec<_> = uids.iter().filter_map(|&u| mods.get(u).cloned()).collect();
    // Rules name mods by package ID, which core reads from each mod's About.xml. Made-up mods
    // have no library behind them, so they get one made of their rule keys, and your rules and
    // the community's sort them as they would installed mods.
    let made_up;
    let library = if library.installed.is_empty() && !before.is_empty() {
        made_up = stand_in(&mut before, &mods.current_game());
        &made_up
    } else {
        library
    };
    let sources = Sources {
        yours: extra.yours,
        community: extra.community,
        from_files,
        hints: extra.hints,
    };
    let (after, sorted) = ordering::sorted_by_category(library, before, sources);
    let names: Vec<&str> = after.iter().map(|m| m.name.as_str()).collect();
    let categories: Vec<Category> = after.iter().map(|m| m.category).collect();
    let moved = sorted.moved();
    let moves = sorted
        .order
        .iter()
        .zip(&moved)
        .enumerate()
        .filter(|(_, (_, moved))| **moved)
        .map(|(to, (&old, _))| {
            let why = sort_reasons::moved(old, &sorted.kept, &names, &categories);
            Move {
                uid: uids[old],
                name: names[old].to_owned(),
                from: old + 1,
                to: to + 1,
                group: why.group,
                why: why.text.to_string(),
            }
        })
        .collect();
    Preview {
        order: sorted.order.iter().map(|&old| uids[old]).collect(),
        categories: uids.iter().copied().zip(categories).collect(),
        moves,
    }
}

/// A library in memory with one entry per mod, whose About names it by its rule key, the mods
/// pointed at it: what made-up mods are sorted against.
fn stand_in(mods: &mut [Mod], game: &str) -> Library {
    let mut library = Library::default();
    library.game_version = game.to_owned();
    library.installed = mods
        .iter()
        .map(|m| Installed {
            path: Default::default(),
            source: Source::Local,
            folder: String::new(),
            about: Ok(About {
                package_id: crate::model::rule_key(m),
                name: Some(m.name.clone()),
                ..About::default()
            }),
            kinds: Default::default(),
            code: Default::default(),
            preview: None,
            git: false,
            created: None,
            leftover: false,
        })
        .collect();
    let ids: Vec<_> = library.ids().map(|(id, _)| id).collect();
    for (m, id) in mods.iter_mut().zip(ids) {
        m.installed = Some(id);
    }
    library
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::rule_key;

    #[test]
    fn sort_reads_conditional_patches_and_checks_the_active_order() {
        use std::fs;
        use std::sync::mpsc;
        use std::time::Duration;

        use crate::app::{Action, App};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let template = App::demo();
        let mut mods = vec![
            template
                .mods
                .get(template.mods.list(Side::Active)[0])
                .unwrap()
                .clone();
            2
        ];
        for (m, (key, name)) in mods
            .iter_mut()
            .zip([("test.patch", "Patch"), ("test.owner", "Owner")])
        {
            m.id = key.into();
            m.name = name.into();
            m.category = Category::Content;
            m.filed = Category::Content;
        }
        let mut library = stand_in(&mut mods, "1.6");
        for installed in &mut library.installed {
            installed.path = root.join(installed.key().unwrap());
        }
        let write = |path: &str, body: &str| {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, body).unwrap();
        };
        write(
            "test.owner/Defs/Owner.xml",
            "<Defs><ThingDef><defName>TestDef</defName></ThingDef></Defs>",
        );
        write(
            "test.patch/LoadFolders.xml",
            r#"<loadFolders><v1.6><li IfModActive="test.owner">Compat</li></v1.6></loadFolders>"#,
        );
        let patch = "test.patch/Compat/Patches/Patch.xml";
        write(
            patch,
            "<Patch><Operation><xpath>Defs/ThingDef[defName='TestDef']</xpath></Operation></Patch>",
        );

        let mut app = App::with(Mods::new(mods, Vec::new()), "test");
        app.game = Some(Game::at(root.join("ModsConfig.xml"), library));

        // RimStack builds its inference inputs from the completed file-facts scan.
        // Compare that route with the scan RimHub runs when Sort is pressed.
        let game = app.game.as_ref().unwrap();
        let scan = Scan::of(&app.mods, game).unwrap();
        let active_keys: HashSet<_> = scan
            .active
            .iter()
            .filter_map(|m| m.key.as_deref())
            .collect();
        let facts: Vec<_> = scan
            .active
            .iter()
            .map(|m| {
                let folders =
                    loadfolders::folders(&m.root, &scan.version, &|key| active_keys.contains(key));
                rimstack_core::mods::facts::Facts::read(folders, &scan.game_assemblies)
            })
            .collect();
        let names: Vec<_> = scan.active.iter().map(|m| m.name.clone()).collect();
        let official: Vec<_> = scan.active.iter().map(|m| m.official).collect();
        let roots: Vec<_> = scan.active.iter().map(|m| m.root.clone()).collect();
        let from_facts = infer::infer(
            &facts.iter().map(|f| &f.scanned).collect::<Vec<_>>(),
            &names,
            &official,
            &roots,
        );
        let uids = app.mods.list(Side::Active);
        let before = uids
            .iter()
            .map(|&uid| app.mods.get(uid).unwrap().clone())
            .collect();
        let (_, reference) = ordering::sorted_by_category(
            &game.library,
            before,
            Sources {
                yours: &UserRules::default(),
                community: None,
                from_files: &from_facts,
                hints: true,
            },
        );
        let reference: Vec<_> = reference.order.iter().map(|&index| uids[index]).collect();

        let (wake, woke) = mpsc::channel();
        app.waker = Some(Arc::new(move || {
            let _ = wake.send(());
        }));
        app.apply(&Action::Sort).unwrap();
        assert!(app.sort.is_none());
        assert!(app.notice.contains("Checking mod files"));
        app.apply(&Action::MoveBefore {
            name: "Owner".into(),
            before: "Patch".into(),
        })
        .unwrap();
        woke.recv_timeout(Duration::from_secs(5)).unwrap();
        app.poll();
        assert!(app.sort.is_none());
        assert!(app.notice.contains("active mods changed"));

        app.apply(&Action::Undo).unwrap();
        app.apply(&Action::Sort).unwrap();
        // Other work (Details reading the selected mod) wakes the window too.
        for _ in 0..20 {
            woke.recv_timeout(Duration::from_secs(5)).unwrap();
            app.poll();
            if app.sort.is_some() {
                break;
            }
        }
        let preview = app.sort.as_ref().unwrap();
        assert_eq!(preview.order, reference);
        assert_eq!(preview.order, [1, 0]);
        assert_eq!(preview.moves[0].group, "Detected from files");

        app.apply(&Action::SortCancel).unwrap();
        fs::remove_file(root.join(patch)).unwrap();
        app.apply(&Action::Sort).unwrap();
        for _ in 0..20 {
            woke.recv_timeout(Duration::from_secs(5)).unwrap();
            app.poll();
            if app.notice.contains("Already sorted") {
                break;
            }
        }
        assert!(app.sort.is_none());
        assert!(app.notice.contains("Already sorted"));
    }

    #[test]
    fn your_rule_moves_a_made_up_mod_and_says_so() {
        let app = crate::app::App::demo();
        let active = app.mods.list(Side::Active).to_vec();
        // Two neighbours of one category: the later is to load first.
        let (a, b) = active
            .windows(2)
            .map(|w| (w[0], w[1]))
            .find(|&(a, b)| app.mods.get(a).unwrap().category == app.mods.get(b).unwrap().category)
            .unwrap();
        let key = |u: u32| rule_key(app.mods.get(u).unwrap());
        let mut yours = UserRules::default();
        yours.add(&key(b), &key(a));
        let library = Library::default();
        let none = UserRules::default();
        let plain = preview(
            &app.mods,
            &library,
            Extra {
                yours: &none,
                community: None,
                hints: true,
            },
            &[],
        );
        let ruled = preview(
            &app.mods,
            &library,
            Extra {
                yours: &yours,
                community: None,
                hints: true,
            },
            &[],
        );
        let at = |p: &Preview, u: u32| p.order.iter().position(|&x| x == u).unwrap();
        assert!(at(&plain, a) < at(&plain, b), "control");
        assert!(at(&ruled, b) < at(&ruled, a));
        assert!(
            ruled.moves.iter().any(|m| m.why.contains("your rule")),
            "{:?}",
            ruled.moves
        );
    }
}
