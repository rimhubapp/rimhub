//! Sort, shown before it is kept: the order `rimstack-core` works out from the mods' own rules
//! (requirements, load-after and load-before) and their categories, with the reason for each move.

use rimstack_core::mods::community::Community;
use rimstack_core::mods::library::{Installed, Library};
use rimstack_core::mods::list::Category;
use rimstack_core::mods::list::Mod;
use rimstack_core::mods::ordering::{self, Sources};
use rimstack_core::mods::sort_reasons;
use rimstack_core::mods::userrules::UserRules;
use rimstack_core::rimworld::about::About;
use rimstack_core::rimworld::paths::Source;
use serde::Serialize;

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
}

pub fn preview(mods: &Mods, library: &Library, extra: Extra) -> Preview {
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
        from_files: &[],
        hints: false,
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
            },
        );
        let ruled = preview(
            &app.mods,
            &library,
            Extra {
                yours: &yours,
                community: None,
            },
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
