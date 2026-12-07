//! Sort, shown before it is kept: the order `rimstack-core` works out from the mods' own rules
//! (requirements, load-after and load-before) and their categories, with the reason for each move.

use rimstack_core::mods::library::Library;
use rimstack_core::mods::list::Category;
use rimstack_core::mods::ordering::{self, Sources};
use rimstack_core::mods::sort_reasons;
use rimstack_core::mods::userrules::UserRules;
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

pub fn preview(mods: &Mods, library: &Library) -> Preview {
    let uids = mods.list(Side::Active).to_vec();
    let before: Vec<_> = uids.iter().filter_map(|&u| mods.get(u).cloned()).collect();
    let yours = UserRules::default();
    let sources = Sources {
        yours: &yours,
        community: None,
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
