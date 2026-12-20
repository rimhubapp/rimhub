//! Sort, shown before it is kept: the order `rimstack-core` works out from the mods' own rules
//! (requirements, load-after and load-before) and their categories, with the reason for each move.

use crate::language::tr;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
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
use serde::{Deserialize, Serialize};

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

/// File-derived rules refer to the members in UID order, independent of their load order.
#[derive(PartialEq, Eq)]
pub struct Scan {
    config: PathBuf,
    version: String,
    game_assemblies: HashSet<String>,
    active: Vec<Member>,
    installed: HashSet<PathBuf>,
    stamp: u64,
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
        let mut active: Vec<_> = mods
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
                    official: crate::model::is_official(m)
                        || installed.is_some_and(|m| m.source == Source::Official),
                }
            })
            .collect();
        active.sort_unstable_by_key(|m| m.uid);
        active
            .iter()
            .any(|m| !m.root.as_os_str().is_empty())
            .then(|| Self {
                config: game.config.clone(),
                version: library.game_version.clone(),
                game_assemblies: library.game_assemblies.clone(),
                active,
                installed: library.installed.iter().map(|m| m.path.clone()).collect(),
                stamp: game.mod_stamp,
            })
    }

    fn uids(&self) -> Vec<u32> {
        self.active.iter().map(|m| m.uid).collect()
    }

    #[cfg(test)]
    fn read(&self) -> Vec<Inferred> {
        self.refresh(Cache::default()).rules
    }

    fn refresh(&self, mut cache: Cache) -> Refreshed {
        let active: HashSet<_> = self
            .active
            .iter()
            .filter_map(|m| m.key.as_deref())
            .collect();
        let mut dirty = false;
        let mut scanned = Vec::with_capacity(self.active.len());
        #[cfg(test)]
        let mut reads = Vec::new();
        let mut assemblies: Vec<_> = self.game_assemblies.iter().collect();
        assemblies.sort_unstable();
        cache.0.retain(|root, _| {
            let keep = self.installed.contains(root);
            dirty |= !keep;
            keep
        });
        for m in &self.active {
            if m.root.as_os_str().is_empty() {
                scanned.push(infer::Scanned::default());
                continue;
            }
            let mut fingerprint = DefaultHasher::new();
            assemblies.hash(&mut fingerprint);
            mark(&m.root, &mut fingerprint);
            if let Some(about) = rimstack_core::rimworld::about::locate(&m.root) {
                mark(&about, &mut fingerprint);
            }
            let load_file = m.root.join("LoadFolders.xml");
            let mut layout_stamp = DefaultHasher::new();
            // Files read before UTF-16 ones were understood are read again.
            "read as xml_text".hash(&mut layout_stamp);
            mark(&load_file, &mut layout_stamp);
            let layout_stamp = layout_stamp.finish();
            let old = cache.0.get(&m.root);
            let layout = match old.filter(|e| e.layout_stamp == layout_stamp) {
                Some(e) => e.layout.clone(),
                None => rimstack_core::base::xml_text::read(&load_file),
            };
            layout_stamp.hash(&mut fingerprint);
            let folders = loadfolders::resolve(&m.root, &self.version, layout.as_deref(), &|e| {
                e.applies(&|key| active.contains(key))
            });
            folders.hash(&mut fingerprint);
            for folder in &folders {
                for path in content_dirs(folder) {
                    mark(&path, &mut fingerprint);
                    let mut files = rimstack_core::base::walk::files(&path);
                    files.sort_unstable();
                    for file in files.iter().filter(|file| {
                        file.extension().is_some_and(|ext| {
                            ext.eq_ignore_ascii_case("xml") || ext.eq_ignore_ascii_case("dll")
                        })
                    }) {
                        mark(file, &mut fingerprint);
                    }
                }
            }
            let fingerprint = fingerprint.finish();
            if let Some(kept) = old.filter(|e| e.fingerprint == fingerprint) {
                scanned.push(kept.facts.clone());
                continue;
            }
            #[cfg(test)]
            reads.push(m.root.clone());
            let facts = infer::scan(&folders, &self.game_assemblies);
            scanned.push(facts.clone());
            cache.0.insert(
                m.root.clone(),
                Entry {
                    fingerprint,
                    layout_stamp,
                    layout,
                    facts,
                },
            );
            dirty = true;
        }
        let names: Vec<_> = self.active.iter().map(|m| m.name.clone()).collect();
        let official: Vec<_> = self.active.iter().map(|m| m.official).collect();
        let roots: Vec<_> = self.active.iter().map(|m| m.root.clone()).collect();
        let rules = infer::infer(
            &scanned.iter().collect::<Vec<_>>(),
            &names,
            &official,
            &roots,
        );
        Refreshed {
            cache,
            rules,
            dirty,
            #[cfg(test)]
            reads,
        }
    }
}

fn content_dirs(folder: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            ["Defs", "Patches", "Assemblies"]
                .iter()
                .any(|name| e.file_name().eq_ignore_ascii_case(name))
                && e.path().is_dir()
        })
        .map(|e| e.path())
        .collect();
    dirs.sort_unstable();
    dirs
}

fn mark(path: &Path, hash: &mut DefaultHasher) {
    path.hash(hash);
    let stamp = std::fs::metadata(path)
        .ok()
        .map(|m| (m.modified().ok(), m.len()));
    stamp.hash(hash);
}

const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Cache(BTreeMap<PathBuf, Entry>);

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    fingerprint: u64,
    layout_stamp: u64,
    layout: Option<String>,
    facts: infer::Scanned,
}

impl Cache {
    fn read(path: &Path) -> Self {
        let Ok(file) = std::fs::File::open(path) else {
            return Self::default();
        };
        let mut data = Vec::new();
        if file
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut data)
            .is_err()
            || data.len() > MAX_BYTES
        {
            return Self::default();
        }
        serde_json::from_slice::<Self>(&data)
            .ok()
            .filter(|cache| cache.0.len() <= MAX_ENTRIES)
            .unwrap_or_default()
    }

    fn bound(&mut self, active: &Scan) {
        let mut bytes = 2;
        let mut count = 0;
        let active: HashSet<_> = active.active.iter().map(|m| &m.root).collect();
        // Give the current active mods priority over previously used mods.
        let mut entries: Vec<_> = std::mem::take(&mut self.0).into_iter().collect();
        entries.sort_by_key(|(root, _)| !active.contains(root));
        for (root, entry) in entries {
            let Ok(encoded) = serde_json::to_vec(&(&root, &entry)) else {
                continue;
            };
            if count < MAX_ENTRIES && bytes + encoded.len() <= MAX_BYTES {
                bytes += encoded.len();
                count += 1;
                self.0.insert(root, entry);
            }
        }
    }
}

struct Refreshed {
    cache: Cache,
    rules: Vec<Inferred>,
    dirty: bool,
    #[cfg(test)]
    reads: Vec<PathBuf>,
}

struct Pending {
    scan: Arc<Scan>,
    result: mpsc::Receiver<Refreshed>,
}

#[derive(Default)]
pub struct FileRules {
    pending: Option<Pending>,
    cache: Option<Arc<Cache>>,
    prepared: Option<(Arc<Scan>, Vec<Inferred>)>,
    attempted: Option<Arc<Scan>>,
    pub generation: u64,
    pub offer: bool,
    #[cfg(test)]
    pub reads: Vec<PathBuf>,
}

impl FileRules {
    pub fn for_order(&self, current: Option<&Scan>, order: &[u32]) -> Vec<Inferred> {
        let (Some(current), Some((scan, rules))) = (current, &self.prepared) else {
            return Vec::new();
        };
        if scan.config != current.config
            || scan.version != current.version
            || scan.game_assemblies != current.game_assemblies
        {
            return Vec::new();
        }
        let positions: HashMap<_, _> = order
            .iter()
            .enumerate()
            .map(|(at, &uid)| (uid, at))
            .collect();
        let positions: Vec<_> = scan
            .active
            .iter()
            .map(|m| {
                let at = current
                    .active
                    .binary_search_by_key(&m.uid, |m| m.uid)
                    .ok()?;
                (current.active[at] == *m).then(|| positions[&m.uid])
            })
            .collect();
        rules
            .iter()
            .filter_map(|rule| {
                Some(Inferred {
                    first: positions[rule.first]?,
                    then: positions[rule.then]?,
                    why: rule.why.clone(),
                    code: rule.code,
                })
            })
            .collect()
    }

    pub fn detected(&self, stamp: u64, active: &[u32]) -> Option<(Vec<u32>, &[Inferred])> {
        let (scan, rules) = self.prepared.as_ref()?;
        let uids = scan.uids();
        (scan.stamp == stamp
            && uids.len() == active.len()
            && active.iter().all(|uid| uids.binary_search(uid).is_ok()))
        .then_some((uids, rules))
    }

    pub fn checking(&self) -> bool {
        self.pending.is_some()
    }

    pub fn start(
        &mut self,
        scan: Scan,
        path: Option<PathBuf>,
        waker: Option<rune::Waker>,
        requested: bool,
    ) -> Result<(), String> {
        if self.pending.is_some() || (!requested && self.attempted.as_deref() == Some(&scan)) {
            return Ok(());
        }
        let scan = Arc::new(scan);
        let input = Arc::clone(&scan);
        let kept = self.cache.clone();
        let (send, result) = mpsc::channel();
        thread::Builder::new()
            .name("sort-file-scan".into())
            .spawn(move || {
                let fresh = std::panic::catch_unwind(|| {
                    let known = kept
                        .as_deref()
                        .cloned()
                        .or_else(|| path.as_deref().map(Cache::read))
                        .unwrap_or_default();
                    let mut fresh = input.refresh(known);
                    if fresh.dirty {
                        fresh.cache.bound(&input);
                        if let Some(path) = path {
                            let _ =
                                rimstack_core::base::atomic_file::write_json(&path, &fresh.cache);
                        }
                    }
                    fresh
                });
                if let Ok(fresh) = fresh {
                    let _ = send.send(fresh);
                }
                drop(send);
                if let Some(wake) = waker {
                    wake();
                }
            })
            .map_err(|_| tr("Could not start checking mod files").to_owned())?;
        self.attempted = Some(Arc::clone(&scan));
        self.pending = Some(Pending { scan, result });
        Ok(())
    }

    pub fn poll(
        &mut self,
        current: impl FnOnce() -> Option<Scan>,
        order: &[u32],
    ) -> Option<ScanResult> {
        let received = self.pending.as_ref()?.result.try_recv();
        if matches!(received, Err(mpsc::TryRecvError::Empty)) {
            return None;
        }
        let pending = self.pending.take().expect("pending sort scan");
        let Ok(fresh) = received else {
            return Some(ScanResult::Failed);
        };
        self.cache = Some(Arc::new(fresh.cache));
        #[cfg(test)]
        {
            self.reads = fresh.reads;
        }
        let current = current();
        if current.as_ref() != Some(&*pending.scan) {
            self.attempted = None;
            return Some(ScanResult::Superseded);
        }
        let before = self.for_order(current.as_ref(), order);
        self.prepared = Some((pending.scan, fresh.rules));
        let after = self.for_order(current.as_ref(), order);
        self.generation = self.generation.wrapping_add(1);
        Some(ScanResult::Current { before, after })
    }
}

pub enum ScanResult {
    Current {
        before: Vec<Inferred>,
        after: Vec<Inferred>,
    },
    Superseded,
    Failed,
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

    use crate::app::{Action, App};
    use std::fs;
    use std::time::{Duration, Instant};

    fn fixture(root: &Path, specs: &[(&str, &str, Category)]) -> App {
        let demo = App::demo();
        let template = demo.mods.get(demo.mods.list(Side::Active)[0]).unwrap();
        let mut mods: Vec<_> = specs
            .iter()
            .map(|&(id, name, category)| {
                let mut m = template.clone();
                m.id = id.into();
                m.name = name.into();
                m.category = category;
                m.filed = category;
                m
            })
            .collect();
        let mut library = stand_in(&mut mods, "1.6");
        for installed in &mut library.installed {
            installed.path = root.join(installed.key().unwrap());
        }
        let mut app = App::with(Mods::new(mods, Vec::new()), "fixture");
        app.game = Some(Game::at(root.join("ModsConfig.xml"), library));
        app
    }

    fn write(root: &Path, path: &str, xml: &str) {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, xml).unwrap();
    }

    fn finish(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.sort_files.pending.is_some() {
            assert!(Instant::now() < deadline, "file rules did not land");
            app.poll();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn fresh_file_rules_offer_a_second_sort_and_the_cache_only_rereads_a_changed_mod() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut app = fixture(
            root,
            &[
                ("test.patch", "Patch", Category::Content),
                ("test.owner", "Owner", Category::Content),
            ],
        );
        app.history.path = Some(root.join(crate::brand::FOLDER).join("history.json"));
        write(
            root,
            "test.owner/Defs/Owner.xml",
            "<Defs><ThingDef><defName>TestDef</defName></ThingDef></Defs>",
        );
        write(root, "test.patch/About/About.xml", "<ModMetaData/>");
        write(
            root,
            "test.patch/LoadFolders.xml",
            r#"<loadFolders><v1.6><li IfModActive="test.owner">Compat</li></v1.6></loadFolders>"#,
        );
        let patch = "test.patch/Compat/Patches/Patch.xml";
        write(root, patch, "<Patch/>");
        app.apply(&Action::Sort).unwrap();
        finish(&mut app);
        assert_eq!(app.sort_files.reads.len(), 2);
        assert!(!app.sort_files.offer);

        write(
            root,
            patch,
            "<Patch><Operation><xpath>Defs/ThingDef[defName='TestDef']</xpath></Operation></Patch>",
        );
        app.apply(&Action::Sort).unwrap();
        assert_eq!(app.mods.list(Side::Active), [0, 1]);
        finish(&mut app);
        assert_eq!(app.sort_files.reads, [root.join("test.patch")]);
        assert!(app.sort_files.offer);
        assert_eq!(
            app.mods.list(Side::Active),
            [0, 1],
            "refresh must leave the order for the player"
        );

        let scan = Scan::of(&app.mods, app.game.as_ref().unwrap()).unwrap();
        let saved = root
            .join(crate::brand::FOLDER)
            .join("sort-file-rules-v1.json");
        let restarted = scan.refresh(Cache::read(&saved));
        assert!(
            restarted.reads.is_empty(),
            "the on-disk entries survive a restart"
        );
        assert_eq!((restarted.rules[0].first, restarted.rules[0].then), (1, 0));

        app.apply(&Action::Sort).unwrap();
        assert_eq!(
            app.mods.list(Side::Active),
            [1, 0],
            "Sort applies the cached rule immediately"
        );
        assert!(!app.sort_files.offer);
        finish(&mut app);
        assert!(
            app.sort_files.reads.is_empty(),
            "sorting again must not reread mod files"
        );
        app.apply(&Action::Undo).unwrap();
        assert_eq!(app.mods.list(Side::Active), [0, 1]);

        let about = fs::OpenOptions::new()
            .write(true)
            .open(root.join("test.patch/About/About.xml"))
            .unwrap();
        let modified = about.metadata().unwrap().modified().unwrap();
        about
            .set_modified(modified + Duration::from_secs(60))
            .unwrap();
        app.apply(&Action::Sort).unwrap();
        finish(&mut app);
        assert_eq!(app.sort_files.reads, [root.join("test.patch")]);
        assert!(!app.sort_files.offer, "unchanged rules need no second sort");
    }

    #[test]
    fn patches_follow_the_dlc_they_target_and_dlc_position_is_never_a_blocker() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut app = fixture(
            root,
            &[
                ("test.patch", "Patches", Category::Patches),
                (
                    "ludeon.rimworld.biotech",
                    "Fixture Expansion",
                    Category::Game,
                ),
                ("ludeon.rimworld", "Fixture Game", Category::Game),
                ("test.loader", "Fixture Loader", Category::Loaders),
            ],
        );
        let game = app.game.as_mut().unwrap();
        game.library.installed[1].source = Source::Official;
        game.library.installed[2].source = Source::Official;
        game.library.installed[3]
            .about
            .as_mut()
            .unwrap()
            .load_before
            .base = vec!["ludeon.rimworld".into()];
        write(
            root,
            "ludeon.rimworld.biotech/Defs/Fixture.xml",
            "<Defs><ThingDef><defName>FixtureDef</defName></ThingDef></Defs>",
        );
        write(
            root,
            "ludeon.rimworld.biotech/Patches/Fixture.xml",
            "<Patch><Operation><mods><li>Patches</li></mods></Operation></Patch>",
        );
        write(
            root,
            "test.patch/LoadFolders.xml",
            "<loadFolders><v1.6><li>1.5</li></v1.6></loadFolders>",
        );
        write(
            root,
            "test.patch/1.5/Patches/Fixture.xml",
            r#"<Patch><Operation Class="PatchOperationFindMod" MayRequire="ludeon.rimworld.biotech">
                <mods><li>Fixture Expansion</li></mods>
                <xpath>Defs/ThingDef[defName='FixtureDef']</xpath>
            </Operation></Patch>"#,
        );

        assert!(
            app.mods
                .problems()
                .iter()
                .all(|p| p.uid != 1 || p.kind != "order")
        );
        let game = app.game.as_ref().unwrap();
        let scan = Scan::of(&app.mods, game).unwrap();
        let rules = scan.read();
        assert_eq!(
            rules.iter().map(|r| (r.first, r.then)).collect::<Vec<_>>(),
            [(1, 0)]
        );

        // RimStack's load-order workspace builds its inference inputs from cached Facts.
        let keys: HashSet<_> = scan
            .active
            .iter()
            .filter_map(|m| m.key.as_deref())
            .collect();
        let facts: Vec<_> = scan
            .active
            .iter()
            .map(|m| {
                let folders = loadfolders::folders(&m.root, &scan.version, &|id| keys.contains(id));
                rimstack_core::mods::facts::Facts::read(folders, &scan.game_assemblies)
            })
            .collect();
        let from_facts = infer::infer(
            &facts.iter().map(|f| &f.scanned).collect::<Vec<_>>(),
            &scan
                .active
                .iter()
                .map(|m| m.name.clone())
                .collect::<Vec<_>>(),
            &scan.active.iter().map(|m| m.official).collect::<Vec<_>>(),
            &scan
                .active
                .iter()
                .map(|m| m.root.clone())
                .collect::<Vec<_>>(),
        );
        assert_eq!(from_facts, rules);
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
        assert_eq!(reference.order, [3, 2, 1, 0]);
        app.apply(&Action::Sort).unwrap();
        assert_eq!(app.mods.list(Side::Active), [3, 2, 1, 0]);
        assert!(app.issues().0.is_empty());
        finish(&mut app);
        assert!(!app.sort_files.offer);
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
