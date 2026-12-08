//! Mod hunt: finding the mod that breaks the game, by halves. Each round switches about half of
//! the suspects off in the load order (only in RimHub's list: the game gets it on Save), the
//! player plays and says whether the game still breaks, and the half that holds the culprit
//! stays suspected. A mod goes off together with every mod that needs it, and the game and its
//! expansions are never suspected. The search itself is `rimstack-core`'s `Bisect`, as RimStack
//! uses it; this module only keeps it beside the load order it began with.

use std::collections::HashMap;

use rimstack_core::mods::bisect::{self, Bisect};
use rimstack_core::mods::list::{Category, Mod};
use rune_kit::shell::DockEdge;

use crate::app::{Action, App};
use crate::layout::{Panel, Screen};
use crate::model::Side;
use crate::ui::plural;
use crate::workbench::Inspector;

/// The list kept when a hunt starts, so the load order it began with survives RimHub closing.
pub const KEPT_AS: &str = "Before the mod hunt";

pub struct Hunt {
    search: Bisect,
    /// The load order the hunt began with, by uid; `search` names mods by their place in it.
    pub order: Vec<u32>,
    /// Rounds answered so far.
    pub answered: u32,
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
        return format!("Found it: {} breaks the game", name(s, found));
    }
    if h.stuck() {
        let n = h.search.suspects.len();
        return format!("The last {n} suspects need each other, so the hunt can't tell them apart");
    }
    let (off, left) = (h.off().len(), h.rounds_left());
    format!(
        "Round {}: {off} mod{} switched off, about {left} round{} left. Save, play, then say how it went",
        h.round(),
        plural(off),
        plural(left as usize)
    )
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::HuntStart => {
            if s.hunt.is_some() {
                return Err("A mod hunt is already under way".into());
            }
            if s.mods.list(Side::Active).is_empty() {
                return Err("The load order is empty, so there's no mod to hunt for".into());
            }
            let hunt = begin(s);
            if hunt.search.suspects.is_empty() {
                return Err(
                    "Only the game and its expansions are in the load order: there's no mod to suspect"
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
            let said = said(s, &hunt);
            s.hunt = Some(hunt);
            Ok(said)
        }
        Action::HuntAnswer { works } => {
            let hunt = s
                .hunt
                .as_mut()
                .ok_or("There's no mod hunt under way: start one from the load order's ⋯ menu")?;
            if !hunt.asking() {
                return Err(
                    "The hunt is over: keep your list without the mod, or as it was".into(),
                );
            }
            hunt.search.answer(!works);
            hunt.answered += 1;
            let (asking, on) = (hunt.asking(), hunt.on());
            if asking {
                drop_sort(s);
                s.mods.replace_active(on);
            }
            s.inspector = Inspector::Hunt;
            let h = s.hunt.as_ref().expect("the hunt answered above");
            Ok(said(s, h))
        }
        Action::HuntCancel => {
            let hunt = s.hunt.take().ok_or("There's no mod hunt under way")?;
            drop_sort(s);
            s.mods.replace_active(hunt.order);
            if s.inspector == Inspector::Hunt {
                s.inspector = Inspector::Details;
            }
            Ok("Mod hunt stopped: the load order is back as it began (Save writes it)".into())
        }
        Action::HuntDropFound => {
            let found = s
                .hunt
                .as_ref()
                .ok_or("There's no mod hunt under way")?
                .found()
                .ok_or("The hunt hasn't found the mod yet")?;
            let hunt = s.hunt.take().expect("checked above");
            drop_sort(s);
            let order = hunt.order.into_iter().filter(|&u| u != found).collect();
            s.mods.replace_active(order);
            s.selected = Some(found);
            s.palette.reveal = s.mods.reveal(found);
            s.inspector = Inspector::Details;
            Ok(format!(
                "Your load order without {} (Save writes it; undo takes it back)",
                name(s, found)
            ))
        }
        _ => Err("Not a mod hunt action".into()),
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
