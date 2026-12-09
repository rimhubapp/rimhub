//! Mod hunt: finding the mod that breaks the game, by halves. Each round switches about half of
//! the suspects off in the load order (only in RimHub's list: the game gets it on Save), the
//! player plays and says whether the game still breaks, and the half that holds the culprit
//! stays suspected. A mod goes off together with every mod that needs it, and the game and its
//! expansions are never suspected. The search itself is `rimstack-core`'s `Bisect`, as RimStack
//! uses it; this module only keeps it beside the load order it began with.
//!
//! **Where it lives.** A hunt under way is kept in `bisect.json` in `<data>/RimHub`
//! (`brand::FOLDER`): RimStack's `Bisect` as RimStack writes it to `<data>/RimStack/bisect.json`,
//! plus the rounds answered and the save copied, so closing RimHub mid-hunt loses nothing. It's
//! RimHub's own file: RimStack's isn't read, because a hunt RimStack is still running isn't one
//! to take over. Before a hunt begins, the game's newest save is copied to
//! `<data>/RimHub/save-before-search` (the newest three copies kept), as RimStack copies it to
//! its own folder of that name, because a colony saved during a round with half the mods off can
//! be spoiled. Only an installed game in a real window keeps either; headless runs and made-up
//! mods keep the hunt for the run only, and tests point `Keeper::at` at a temp dir.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rimstack_core::mods::bisect::{self, Bisect};
use rimstack_core::mods::list::{Category, Mod};
use rune_kit::shell::DockEdge;

use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::layout::{Panel, Screen};
use crate::model::Side;
use crate::workbench::Inspector;

/// The list kept when a hunt starts, so the load order it began with survives RimHub closing.
pub const KEPT_AS: &str = "Before the mod hunt";

/// The folder under `<data>/RimHub` the newest save is copied to, RimStack's name for it.
pub const BACKUPS: &str = "save-before-search";
/// Copies of saves kept there, as RimStack keeps.
const BACKUPS_KEPT: usize = 3;

/// What became of the newest save when the hunt began.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "is")]
pub enum Backup {
    /// Nothing to copy: made-up mods, or a game with no saves.
    #[default]
    None,
    /// Being copied off the window's thread.
    Copying,
    /// Copied: the save's file name and where the copy is.
    Copied { save: String, copy: PathBuf },
    /// The copy failed, in words.
    Failed { why: String },
}

pub struct Hunt {
    search: Bisect,
    /// The load order the hunt began with, by uid; `search` names mods by their place in it.
    pub order: Vec<u32>,
    /// Rounds answered so far.
    pub answered: u32,
    pub backup: Backup,
}

/// `bisect.json`: RimStack's `Bisect` fields, which RimStack reads too, and RimHub's beside them.
#[derive(Serialize, Deserialize)]
struct Kept {
    #[serde(flatten)]
    search: Bisect,
    #[serde(default)]
    answered: u32,
    #[serde(default)]
    backup: Backup,
}

enum Job {
    Keep(String),
    Forget,
    BackUp { saves: PathBuf, into: PathBuf },
}

enum Heard {
    Problem(String),
    BackedUp(Backup),
}

/// Where a hunt is kept and the newest save copied, and the thread that does both.
#[derive(Default)]
pub struct Keeper {
    /// `<data>/RimHub/bisect.json`; `None` keeps the hunt for this run only.
    pub file: Option<PathBuf>,
    /// The game's `Saves` folder and `<data>/RimHub/save-before-search`; `None` copies nothing.
    pub saves: Option<(PathBuf, PathBuf)>,
    /// Jobs in order off the window's thread; `None` does them in place (tests).
    writer: Option<(Sender<Job>, Receiver<Heard>)>,
}

impl Keeper {
    /// RimHub's hunt file and save-copy folder, for the installed game's `saves` folder.
    pub fn installed(saves: PathBuf) -> Keeper {
        let data = crate::lists::default_dirs()
            .0
            .and_then(|lists| Some(lists.parent()?.to_path_buf()));
        match data {
            Some(data) => Keeper::at(&data, Some(saves)),
            None => Keeper::default(),
        }
    }

    /// Keeps the hunt in `data` (RimHub's folder) and copies the newest of `saves` there.
    pub fn at(data: &Path, saves: Option<PathBuf>) -> Keeper {
        Keeper {
            file: Some(data.join("bisect.json")),
            saves: saves.map(|saves| (saves, data.join(BACKUPS))),
            writer: None,
        }
    }

    /// Does the writing and copying, in order, on a thread of its own that wakes the window.
    pub fn run_in_background(&mut self, waker: rune::Waker) {
        if self.file.is_none() && self.saves.is_none() {
            return;
        }
        let (tx, rx) = channel::<Job>();
        let (said, heard) = channel();
        let file = self.file.clone();
        let locale = crate::language::current_locale();
        std::thread::spawn(move || {
            crate::language::install(Some(locale));
            while let Ok(job) = rx.recv() {
                if let Some(heard) = work(file.as_deref(), job) {
                    let _ = said.send(heard);
                    waker();
                }
            }
        });
        self.writer = Some((tx, heard));
    }

    /// Hands a job to the thread, or does it now; what came of it when done now.
    fn send(&self, job: Job) -> Option<Heard> {
        match &self.writer {
            Some((tx, _)) => {
                let _ = tx.send(job);
                None
            }
            None => work(self.file.as_deref(), job),
        }
    }

    fn keep(&self, hunt: &Hunt) -> Option<Heard> {
        self.file.as_ref()?;
        let kept = Kept {
            search: hunt.search.clone(),
            answered: hunt.answered,
            backup: hunt.backup.clone(),
        };
        let json = serde_json::to_string(&kept).ok()?;
        self.send(Job::Keep(json))
    }

    fn forget(&self) -> Option<Heard> {
        self.file.as_ref()?;
        self.send(Job::Forget)
    }

    /// The hunt kept last time, if there is one. Small, and read once before the window opens.
    fn read(&self) -> Option<Kept> {
        let text = std::fs::read_to_string(self.file.as_ref()?).ok()?;
        serde_json::from_str(&text).ok()
    }
}

/// One job, on whichever thread; what the window should hear of it.
fn work(file: Option<&Path>, job: Job) -> Option<Heard> {
    let problem = |why: String| {
        Some(Heard::Problem(crate::tr!(
            "The mod hunt wasn't kept: {}",
            why
        )))
    };
    match job {
        Job::Keep(json) => {
            let file = file?;
            rimstack_core::base::atomic_file::write(file, json)
                .err()
                .and_then(|e| problem(e.to_string()))
        }
        Job::Forget => match std::fs::remove_file(file?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => problem(e.to_string()),
            _ => None,
        },
        Job::BackUp { saves, into } => Some(Heard::BackedUp(back_up(&saves, &into))),
    }
}

/// Copies the newest save in `saves` into `into`, keeping the newest few copies.
fn back_up(saves: &Path, into: &Path) -> Backup {
    use rimstack_core::rimworld::saves as game_saves;
    let Some(newest) = game_saves::list(saves).into_iter().next() else {
        return Backup::None;
    };
    let save = newest
        .path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    match game_saves::back_up(&newest.path, into, crate::saves::now(), BACKUPS_KEPT) {
        Ok(copy) => Backup::Copied { save, copy },
        Err(why) => Backup::Failed {
            why: crate::tr!("{} couldn't be copied: {}", save, why),
        },
    }
}

/// The installed game's hunt file and save copies, and a hunt kept last time picked up again.
/// Only a real window with an installed game keeps them.
pub fn attach(s: &mut App, headless: bool) {
    if headless {
        return;
    }
    let Some(game) = &s.game else {
        return;
    };
    s.hunt_keeper = Keeper::installed(game.settings_dir().join("Saves"));
    resume(s);
}

/// Picks up the hunt `bisect.json` holds; its round goes on the load order unless it's there.
pub fn resume(s: &mut App) -> Option<String> {
    let kept = s.hunt_keeper.read()?;
    let said = match order_of(s, &kept.search.original) {
        Ok(order) => {
            let hunt = Hunt {
                search: kept.search,
                order,
                answered: kept.answered,
                backup: match kept.backup {
                    // A copy cut short by closing RimHub isn't one to offer back.
                    Backup::Copying => Backup::None,
                    other => other,
                },
            };
            if hunt.asking() && s.mods.list(Side::Active) != hunt.on().as_slice() {
                s.mods.replace_active(hunt.on());
            }
            s.inspector = Inspector::Hunt;
            let said = crate::tr!("Picked up the mod hunt from last time. {}", said(s, &hunt));
            s.hunt = Some(hunt);
            said
        }
        Err(why) => {
            s.hunt_keeper.forget();
            s.hunt = None;
            crate::tr!("The mod hunt from last time couldn't be picked up: {}", why)
        }
    };
    s.notice = said.clone();
    Some(said)
}

/// The uids of the mods a kept hunt names: `#uid` for made-up mods, package IDs for installed
/// ones (the active copy first, when a mod is installed twice).
fn order_of(s: &App, names: &[String]) -> Result<Vec<u32>, String> {
    let mut by_id: HashMap<String, u32> = HashMap::new();
    for uid in (0..s.mods.total() as u32).rev() {
        if let Some(m) = s.mods.get(uid) {
            by_id.insert(m.id.to_lowercase(), uid);
        }
    }
    for &uid in s.mods.list(Side::Active) {
        if let Some(m) = s.mods.get(uid) {
            by_id.insert(m.id.to_lowercase(), uid);
        }
    }
    names
        .iter()
        .map(|name| {
            let made_up = name
                .strip_prefix('#')
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|&u| s.mods.get(u).is_some());
            made_up
                .or_else(|| by_id.get(&name.to_lowercase()).copied())
                .ok_or_else(|| crate::tr!("{} isn't installed any more", name))
        })
        .collect()
}

/// Lands what the keeper's thread did; true when something changed on screen.
pub fn poll(s: &mut App) -> bool {
    let Some((_, heard)) = &s.hunt_keeper.writer else {
        return false;
    };
    let heard: Vec<Heard> = heard.try_iter().collect();
    let changed = !heard.is_empty();
    for one in heard {
        hear(s, one);
    }
    changed
}

fn hear(s: &mut App, heard: Heard) {
    match heard {
        Heard::Problem(why) => s.notice = why,
        Heard::BackedUp(backup) => {
            if let Backup::Failed { why } = &backup {
                s.notice = crate::tr!("Your newest save wasn't copied before the hunt: {}", why);
            }
            if let Some(h) = &mut s.hunt
                && h.backup == Backup::Copying
            {
                h.backup = backup;
                kept(s);
            }
        }
    }
}

/// Keeps the hunt on show in `bisect.json`, or forgets it once there's none.
fn kept(s: &mut App) {
    let heard = match &s.hunt {
        Some(h) => s.hunt_keeper.keep(h),
        None => s.hunt_keeper.forget(),
    };
    if let Some(heard) = heard {
        hear(s, heard);
    }
}

impl Hunt {
    /// The round being asked about (or, once found, the rounds it took).
    pub fn round(&self) -> u32 {
        self.answered + 1
    }

    pub fn rounds_left(&self) -> u32 {
        self.search.rounds_left()
    }

    /// Mods still suspected, in load order.
    pub fn suspects(&self) -> Vec<u32> {
        self.search
            .suspects
            .iter()
            .map(|&at| self.order[at])
            .collect()
    }

    /// This round's load order: the one the hunt began with, less the half switched off.
    pub fn on(&self) -> Vec<u32> {
        self.order
            .iter()
            .zip(self.search.off())
            .filter(|(_, off)| !off)
            .map(|(&uid, _)| uid)
            .collect()
    }

    /// The mods this round switches off (suspects, and mods that need them).
    pub fn off(&self) -> Vec<u32> {
        self.order
            .iter()
            .zip(self.search.off())
            .filter(|(_, off)| *off)
            .map(|(&uid, _)| uid)
            .collect()
    }

    /// The mod that breaks the game, once one suspect is left.
    pub fn found(&self) -> Option<u32> {
        self.search.found()?;
        self.suspects().first().copied()
    }

    /// The suspects need each other, so no round can switch some off and keep the rest.
    pub fn stuck(&self) -> bool {
        self.search.is_stuck()
    }

    /// A round is waiting for "works" or "still broken".
    pub fn asking(&self) -> bool {
        self.found().is_none() && !self.stuck()
    }
}

/// A hunt over the load order as it is now: an installed game's through core's `bisect::start`
/// (its expansions fixed, About.xml's dependencies kept together); made-up mods' with the
/// made-up requirements and the Game category standing in for the expansions.
fn begin(s: &App) -> Hunt {
    let order = s.mods.list(Side::Active).to_vec();
    let mods: Vec<&Mod> = order.iter().filter_map(|&u| s.mods.get(u)).collect();
    let search = match &s.game {
        Some(game) => {
            let mods: Vec<Mod> = mods.into_iter().cloned().collect();
            bisect::start(&game.library, &mods)
        }
        None => {
            let at: HashMap<u32, usize> = order.iter().enumerate().map(|(i, &u)| (u, i)).collect();
            let deps = s.deps();
            let requires = order
                .iter()
                .map(|&u| {
                    let d = deps.of(u);
                    d.requires
                        .iter()
                        .filter_map(|r| at.get(&r.uid?).copied())
                        .collect()
                })
                .collect();
            let fixed: Vec<bool> = mods.iter().map(|m| m.category == Category::Game).collect();
            let names = order.iter().map(|u| format!("#{u}")).collect();
            Bisect::new(names, &fixed, requires)
        }
    };
    Hunt {
        search,
        order,
        answered: 0,
        backup: Backup::None,
    }
}

fn name(s: &App, uid: u32) -> String {
    s.mods.get(uid).map_or_else(String::new, |m| m.name.clone())
}

/// A sort on show was worked out from the list as it was: a round replaces the list, so it goes.
fn drop_sort(s: &mut App) {
    if s.sort.take().is_some() && s.layout.contains(&Panel::Sort) {
        s.layout.remove(&Panel::Sort);
    }
}

/// What the hunt says after a round is put on the load order or the search ends.
fn said(s: &App, h: &Hunt) -> String {
    if let Some(found) = h.found() {
        return crate::tr!("Found it: {} breaks the game", name(s, found));
    }
    if h.stuck() {
        let n = h.search.suspects.len();
        return crate::tr!(
            "The last {} suspects need each other, so the hunt can't tell them apart",
            n
        );
    }
    let (off, left) = (h.off().len(), h.rounds_left());
    crate::tr!(
        "Round {}: {}, {}. Save, play, then say how it went",
        h.round(),
        crate::tr_n!(off, "{} mod switched off", "{} mods switched off"),
        crate::tr_n!(left as usize, "about {} round left", "about {} rounds left")
    )
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::HuntStart => {
            if s.hunt.is_some() {
                return Err(crate::language::tr("A mod hunt is already under way").into());
            }
            if s.mods.list(Side::Active).is_empty() {
                return Err(crate::language::tr(
                    "The load order is empty, so there's no mod to hunt for",
                )
                .into());
            }
            s.play.open = false;
            let hunt = begin(s);
            if hunt.search.suspects.is_empty() {
                return Err(
                    crate::language::tr("Only the game and its expansions are in the load order: there's no mod to suspect")
                        .into(),
                );
            }
            s.show(Screen::Mods);
            drop_sort(s);
            // The list it began with is kept by name too, so closing RimHub mid-hunt loses
            // nothing: Lists can load it back. It isn't the list being edited, though.
            let chosen = s.lists.chosen.clone();
            let _ = crate::lists::run(
                s,
                &Action::ListSave {
                    name: KEPT_AS.into(),
                },
            );
            s.lists.chosen = chosen;
            if hunt.asking() {
                s.mods.replace_active(hunt.on());
            }
            s.dep_prompt = None;
            s.inspector = Inspector::Hunt;
            // The hunt lives in the inspector; a layout without one gets it beside the load order.
            if !s.layout.contains(&Panel::Details) {
                if s.layout.contains(&Panel::Active) {
                    s.layout
                        .dock_at_leaf(Panel::Details, &Panel::Active, DockEdge::Right, 0.42);
                } else {
                    s.layout.dock_at_root(Panel::Details, DockEdge::Right, 0.35);
                }
                s.layout_changed();
            }
            let mut hunt = hunt;
            let saves = s.hunt_keeper.saves.clone();
            if saves.is_some() {
                hunt.backup = Backup::Copying;
            }
            s.hunt = Some(hunt);
            kept(s);
            // Copied before the first round can be played, as RimStack copies it.
            if let Some((saves, into)) = saves
                && let Some(heard) = s.hunt_keeper.send(Job::BackUp { saves, into })
            {
                hear(s, heard);
            }
            let h = s.hunt.as_ref().expect("started above");
            Ok(said(s, h))
        }
        Action::HuntAnswer { works } => {
            let hunt = s.hunt.as_mut().ok_or(crate::language::tr(
                "There's no mod hunt under way: start one from the load order's ⋯ menu",
            ))?;
            if !hunt.asking() {
                return Err(crate::language::tr(
                    "The hunt is over: keep your list without the mod, or as it was",
                )
                .into());
            }
            hunt.search.answer(!works);
            hunt.answered += 1;
            let (asking, on) = (hunt.asking(), hunt.on());
            if asking {
                drop_sort(s);
                s.mods.replace_active(on);
            }
            s.inspector = Inspector::Hunt;
            kept(s);
            let h = s.hunt.as_ref().expect("the hunt answered above");
            Ok(said(s, h))
        }
        Action::HuntCancel => {
            let hunt = s
                .hunt
                .take()
                .ok_or(crate::language::tr("There's no mod hunt under way"))?;
            kept(s);
            drop_sort(s);
            s.mods.replace_active(hunt.order);
            if s.inspector == Inspector::Hunt {
                s.inspector = Inspector::Details;
            }
            Ok(crate::language::tr(
                "Mod hunt stopped: the load order is back as it began (Save writes it)",
            )
            .into())
        }
        Action::HuntDropFound => {
            let found = s
                .hunt
                .as_ref()
                .ok_or(crate::language::tr("There's no mod hunt under way"))?
                .found()
                .ok_or(crate::language::tr("The hunt hasn't found the mod yet"))?;
            let hunt = s.hunt.take().expect("checked above");
            kept(s);
            drop_sort(s);
            let order = hunt.order.into_iter().filter(|&u| u != found).collect();
            s.mods.replace_active(order);
            s.selected = Some(found);
            s.palette.reveal = s.mods.reveal(found);
            s.inspector = Inspector::Details;
            Ok(crate::tr!(
                "Your load order without {} (Save writes it; undo takes it back)",
                name(s, found)
            ))
        }
        Action::HuntOpenBackups => {
            let (_, folder) = s.hunt_keeper.saves.clone().ok_or(crate::language::tr(
                "Made-up mods have no saves, so none was copied",
            ))?;
            s.opening.push(crate::info::Opening::Folder(folder));
            Ok(crate::tr!("Opened RimHub's {} folder", BACKUPS))
        }
        _ => Err(crate::language::tr("Not a mod hunt action").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Mods;
    use crate::workbench::View;
    use rimstack_core::mods::demo;

    /// Hunts with `culprit` breaking the game whenever it's on; the rounds it took.
    fn hunt_for(a: &mut App, culprit: u32) -> u32 {
        let mut rounds = 0;
        while a.hunt.as_ref().is_some_and(Hunt::asking) {
            let on = a.mods.list(Side::Active).contains(&culprit);
            a.apply(&Action::HuntAnswer { works: !on }).unwrap();
            rounds += 1;
            assert!(rounds < 32, "the hunt doesn't end");
        }
        rounds
    }

    fn active(a: &App) -> Vec<u32> {
        a.mods.list(Side::Active).to_vec()
    }

    #[test]
    fn a_hunt_halves_the_load_order_and_finds_the_mod_that_breaks_the_game() {
        let mut a = App::demo();
        let before = active(&a);
        let culprit = before[before.len() * 2 / 3];
        a.apply(&Action::HuntStart).unwrap();
        assert_eq!(a.view(), View::Hunt, "the hunt takes the inspector");
        assert!(a.notice.starts_with("Round 1"), "{}", a.notice);
        let promised = a.hunt.as_ref().unwrap().rounds_left();
        let round = active(&a);
        assert!(round.len() < before.len() && round.len() > before.len() / 3);
        assert!(
            round.windows(2).all(|w| {
                let at = |u| before.iter().position(|x| *x == u);
                at(w[0]) < at(w[1])
            }),
            "a round keeps the load order's order"
        );
        assert!(a.apply(&Action::HuntStart).is_err(), "one hunt at a time");
        assert!(
            a.apply(&Action::HuntDropFound).is_err(),
            "nothing found yet"
        );

        let rounds = hunt_for(&mut a, culprit);
        assert!(rounds <= promised, "{rounds} rounds, {promised} promised");
        assert_eq!(a.hunt.as_ref().unwrap().found(), Some(culprit));
        assert!(a.notice.starts_with("Found it"), "{}", a.notice);
        assert!(a.apply(&Action::HuntAnswer { works: true }).is_err());

        a.apply(&Action::HuntDropFound).unwrap();
        assert!(a.hunt.is_none());
        let without: Vec<u32> = before.iter().copied().filter(|&u| u != culprit).collect();
        assert_eq!(active(&a), without);
        assert_eq!(a.selected, Some(culprit));
        assert_eq!(a.view(), View::Details);
        a.apply(&Action::Undo).unwrap();
        assert_ne!(active(&a), without, "one undo step takes it back");
    }

    #[test]
    fn cancelling_puts_the_load_order_back_as_it_began() {
        let mut a = App::demo();
        let before = active(&a);
        a.apply(&Action::HuntStart).unwrap();
        a.apply(&Action::HuntAnswer { works: false }).unwrap();
        a.apply(&Action::HuntAnswer { works: true }).unwrap();
        assert_ne!(active(&a), before);
        a.apply(&Action::HuntCancel).unwrap();
        assert_eq!(active(&a), before);
        assert!(a.hunt.is_none());
        assert_eq!(a.view(), View::Details);
        assert!(a.apply(&Action::HuntCancel).is_err());
        assert!(a.apply(&Action::HuntAnswer { works: true }).is_err());
    }

    #[test]
    fn the_game_is_never_switched_off_and_a_mod_goes_off_with_what_it_needs() {
        let mut a = App::demo();
        let game: Vec<u32> = active(&a)
            .into_iter()
            .filter(|&u| a.mods.get(u).unwrap().category == Category::Game)
            .collect();
        assert!(!game.is_empty(), "made-up mods have a Game category");
        a.apply(&Action::HuntStart).unwrap();
        for _ in 0..3 {
            let on = active(&a);
            assert!(game.iter().all(|u| on.contains(u)), "the game stays on");
            // Nothing on needs a mod that's off.
            let deps = a.deps();
            for &u in &on {
                for r in &deps.of(u).requires {
                    if let Some(needed) = r.uid
                        && a.hunt.as_ref().unwrap().order.contains(&needed)
                    {
                        assert!(on.contains(&needed), "{u} is on without {needed}");
                    }
                }
            }
            drop(deps);
            a.apply(&Action::HuntAnswer { works: true }).unwrap();
        }
    }

    #[test]
    fn every_mod_can_be_found_and_a_hunt_needs_a_suspect() {
        let mods = demo::generate(9);
        for culprit in 0..9u32 {
            let mut a = App::with(Mods::new(mods.clone(), Vec::new()), "test");
            a.apply(&Action::HuntStart).unwrap();
            hunt_for(&mut a, culprit);
            let h = a.hunt.as_ref().unwrap();
            // The made-up Game mod is never suspected, so it's never the one found.
            match a.mods.get(culprit).unwrap().category {
                Category::Game => assert_ne!(h.found(), Some(culprit)),
                _ => assert_eq!(h.found(), Some(culprit)),
            }
        }
        let mut empty = App::with(Mods::new(Vec::new(), mods), "test");
        assert!(empty.apply(&Action::HuntStart).is_err());
    }

    /// A made-up app keeping its hunt in `dir`, with a throwaway saves folder holding two saves.
    fn kept_in(dir: &Path) -> App {
        let saves = dir.join("Saves");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("Older.rws"), "<savegame/>").unwrap();
        // Written second, so it's the newest (and first by name when the clock can't tell).
        std::fs::write(saves.join("Iron Valley.rws"), "<savegame>newest</savegame>").unwrap();
        let mut a = App::demo();
        a.hunt_keeper = Keeper::at(&dir.join("RimHub"), Some(saves));
        a
    }

    #[test]
    fn a_hunt_survives_closing_and_the_newest_save_is_copied_first() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = kept_in(dir.path());
        let before = active(&a);
        a.apply(&Action::HuntStart).unwrap();
        let file = dir.path().join("RimHub/bisect.json");
        assert!(file.is_file(), "the hunt is kept as soon as it starts");
        let Backup::Copied { save, copy } = a.hunt.as_ref().unwrap().backup.clone() else {
            panic!("{:?}", a.hunt.as_ref().unwrap().backup);
        };
        assert_eq!(save, "Iron Valley.rws");
        assert!(copy.starts_with(dir.path().join("RimHub").join(BACKUPS)));
        assert_eq!(
            std::fs::read_to_string(&copy).unwrap(),
            "<savegame>newest</savegame>"
        );
        assert!(
            dir.path().join("Saves/Iron Valley.rws").is_file(),
            "the save itself stays where it was"
        );
        a.apply(&Action::HuntAnswer { works: false }).unwrap();
        let (suspects, round) = {
            let h = a.hunt.as_ref().unwrap();
            (h.suspects(), h.round())
        };
        a.apply(&Action::HuntOpenBackups).unwrap();
        assert!(matches!(
            a.opening.last(),
            Some(crate::info::Opening::Folder(f)) if f.ends_with(BACKUPS)
        ));
        // RimStack's own reader understands the file.
        assert!(Bisect::read(&file).is_some());

        // RimHub opens again on the load order it began with: the round is put back.
        let mut again = kept_in(dir.path());
        assert_eq!(active(&again), before);
        assert!(resume(&mut again).is_some());
        let h = again.hunt.as_ref().expect("the hunt is picked up");
        assert_eq!((h.suspects(), h.round()), (suspects.clone(), round));
        assert_eq!(h.backup, Backup::Copied { save, copy });
        assert_eq!(active(&again), h.on());
        assert_eq!(again.view(), View::Hunt);
        assert!(
            again.notice.starts_with("Picked up the mod hunt"),
            "{}",
            again.notice
        );

        again.apply(&Action::HuntCancel).unwrap();
        assert!(!file.exists(), "a hunt stopped is forgotten");
        let mut third = kept_in(dir.path());
        assert!(resume(&mut third).is_none());
        assert!(third.hunt.is_none());
    }

    #[test]
    fn a_kept_hunt_naming_a_mod_gone_is_dropped_and_made_up_mods_copy_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = kept_in(dir.path());
        a.apply(&Action::HuntStart).unwrap();
        let file = dir.path().join("RimHub/bisect.json");
        let text = std::fs::read_to_string(&file).unwrap();
        let first = a.hunt.as_ref().unwrap().order[0];
        std::fs::write(
            &file,
            text.replacen(&format!("\"#{first}\""), "\"gone.mod\"", 1),
        )
        .unwrap();
        let mut again = kept_in(dir.path());
        assert!(resume(&mut again).is_some());
        assert!(again.hunt.is_none());
        assert!(
            again.notice.contains("gone.mod isn't installed"),
            "{}",
            again.notice
        );
        assert!(!file.exists());

        let mut plain = App::demo();
        plain.apply(&Action::HuntStart).unwrap();
        assert_eq!(plain.hunt.as_ref().unwrap().backup, Backup::None);
        assert!(plain.apply(&Action::HuntOpenBackups).is_err());
    }

    #[test]
    fn an_installed_game_hunts_through_its_package_ids_and_keeps_the_list() {
        let mut active = demo::generate(6);
        for (i, m) in active.iter_mut().enumerate() {
            m.id = format!("test.mod{i}");
            m.category = Category::Content;
        }
        let mut library = rimstack_core::mods::library::Library::default();
        library.active = active.clone();
        let mut a = App::with(Mods::new(active, Vec::new()), "test");
        a.game = Some(crate::game::Game::at(
            std::path::PathBuf::from("ModsConfig.xml"),
            library,
        ));
        let before = self::active(&a);
        a.apply(&Action::HuntStart).unwrap();
        assert!(a.lists.kept.iter().any(|l| l.name == KEPT_AS));
        assert_eq!(self::active(&a).len(), 3, "half of six mods are on");
        hunt_for(&mut a, before[4]);
        assert_eq!(a.hunt.as_ref().unwrap().found(), Some(before[4]));
        a.apply(&Action::HuntCancel).unwrap();
        assert_eq!(self::active(&a), before);
    }
}
