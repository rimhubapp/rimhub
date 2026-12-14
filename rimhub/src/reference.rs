//! Lists as a reference: compare a kept list with another or with the load order (what's only in
//! one, what's in both, what loads in another place), and pick a list whose mods the Inactive
//! list marks, so a load order can be built again from an old one.
//!
//! The comparison is core's, the one the Saves screen uses (`saves::compare`, by package ID,
//! case and `_steam` ignored), worked out again only when the lists or the load order change.
//! Nothing here is written anywhere: the reference and the comparison last for the run.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use rimstack_core::rimworld::id;
use rimstack_core::rimworld::saves;
use serde::Serialize;

use crate::app::{Action, App};
use crate::language::tr;
use crate::model::Side;
use crate::{tr, tr_count};

#[derive(Default)]
pub struct Reference {
    /// The list whose mods Inactive marks ("was active in …").
    pub list: Option<String>,
    /// The list compared, and what with (`None`: the load order).
    pub compare: Option<(String, Option<String>)>,
    /// Every line of each section, not the first `LISTED`.
    pub show_all: bool,
    cache: RefCell<Option<(u64, Compared)>>,
}

/// Lines each section shows until asked for all.
pub const LISTED: usize = 12;

/// One mod in a comparison: its name (installed, or the Workshop's, else its package ID).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub name: String,
    pub installed: bool,
}

/// A mod both name, in another place: its 1-based place in each.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Moved {
    pub name: String,
    pub from: usize,
    pub to: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Compared {
    /// What each side is called: a list's name or "The load order".
    pub left: String,
    pub right: String,
    pub only_left: Vec<Line>,
    pub only_right: Vec<Line>,
    pub both: usize,
    /// Mods both share that load somewhere else: those outside the longest run kept in order.
    pub moved: Vec<Moved>,
}

pub const LOAD_ORDER: &str = "The load order";

fn load_order_ids(app: &App) -> Vec<String> {
    app.mods
        .list(Side::Active)
        .iter()
        .filter_map(|&u| app.mods.get(u))
        .map(crate::lists::id_of)
        .collect()
}

/// List entries resolved to package IDs: a `steam:<id>` entry whose Workshop item is installed
/// becomes that mod's package ID, so it compares equal to the load order.
fn resolved_ids(app: &App, ids: &[String]) -> Vec<String> {
    ids.iter()
        .map(|id| match crate::lists::steam_id(id) {
            Some(wid) => crate::lists::installed_by_workshop(app, wid)
                .and_then(|uid| app.mods.get(uid).map(crate::lists::id_of))
                .unwrap_or_else(|| id.clone()),
            None => id.clone(),
        })
        .collect()
}

/// The two sides' names and IDs, or why they can't be had.
fn sides(app: &App, name: &str, with: Option<&str>) -> Result<[(String, Vec<String>); 2], String> {
    let list = |name: &str| {
        app.lists
            .find(name)
            .map(|k| (k.name.clone(), resolved_ids(app, &k.ids)))
            .ok_or_else(|| tr!("No list is named {}", format!("{name:?}")))
    };
    let right = match with {
        Some(other) => list(other)?,
        None => (LOAD_ORDER.to_string(), load_order_ids(app)),
    };
    Ok([list(name)?, right])
}

fn names(app: &App) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for side in [Side::Active, Side::Inactive] {
        for &uid in app.mods.list(side) {
            if let Some(m) = app.mods.get(uid) {
                let key = id::split_steam(&crate::lists::id_of(m)).0;
                found.entry(key).or_insert_with(|| m.name.clone());
            }
        }
    }
    found
}

fn work_out(app: &App, left: (String, Vec<String>), right: (String, Vec<String>)) -> Compared {
    let difference = saves::compare(&left.1, &right.1);
    let names = names(app);
    let line = |given: &str| {
        let key = id::split_steam(given).0;
        match names.get(&key) {
            Some(name) => Line {
                name: name.clone(),
                installed: true,
            },
            None => Line {
                name: match crate::lists::steam_id(given) {
                    Some(_) => crate::lists::missing_name(app, given),
                    None => app
                        .mods
                        .workshop_name(given)
                        .map(|item| item.name.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or(key),
                },
                installed: false,
            },
        }
    };
    let only_left: Vec<Line> = difference
        .missing
        .iter()
        .map(|&i| line(&left.1[i]))
        .collect();
    let only_right: Vec<Line> = difference
        .added
        .iter()
        .map(|&i| line(&right.1[i]))
        .collect();
    let key = |s: &String| id::split_steam(s).0;
    let right_at: HashMap<String, usize> = right
        .1
        .iter()
        .enumerate()
        .map(|(i, s)| (key(s), i))
        .rev()
        .collect();
    let shared: Vec<(usize, usize, &String)> = left
        .1
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((i, *right_at.get(&key(s))?, s)))
        .collect();
    let mut seen = HashSet::new();
    let shared: Vec<_> = shared
        .into_iter()
        .filter(|(_, r, _)| seen.insert(*r))
        .collect();
    let stayed = rising(&shared.iter().map(|(_, r, _)| *r).collect::<Vec<_>>());
    let moved = shared
        .iter()
        .enumerate()
        .filter(|(at, _)| !stayed.contains(at))
        .map(|(_, (l, r, given))| Moved {
            name: line(given).name,
            from: l + 1,
            to: r + 1,
        })
        .collect();
    Compared {
        left: left.0,
        right: right.0,
        both: left.1.len() - only_left.len(),
        only_left,
        only_right,
        moved,
    }
}

/// The positions of one longest strictly rising run in `values`.
fn rising(values: &[usize]) -> HashSet<usize> {
    let mut tails: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; values.len()];
    for (i, &v) in values.iter().enumerate() {
        let at = tails.partition_point(|&t| values[t] < v);
        before[i] = at.checked_sub(1).map(|p| tails[p]);
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut out = HashSet::new();
    let mut at = tails.last().copied();
    while let Some(i) = at {
        out.insert(i);
        at = before[i];
    }
    out
}

/// The comparison asked for, worked out again only when its inputs change.
pub fn compared(app: &App) -> Option<Compared> {
    let (name, with) = app.reference.compare.clone()?;
    let [left, right] = sides(app, &name, with.as_deref()).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (
        &left,
        &right,
        app.mods.workshop_names_len(),
        app.mods.revision(),
    )
        .hash(&mut hasher);
    let key = hasher.finish();
    if let Some((k, c)) = &*app.reference.cache.borrow()
        && *k == key
    {
        return Some(c.clone());
    }
    let c = work_out(app, left, right);
    *app.reference.cache.borrow_mut() = Some((key, c.clone()));
    Some(c)
}

/// Handles the reference and comparison actions for `App::run`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::ListCompare { name, with } => {
            let [left, right] = sides(app, name, with.as_deref())?;
            if with
                .as_deref()
                .is_some_and(|w| w.trim().eq_ignore_ascii_case(name.trim()))
            {
                return Err(tr("Pick another list to compare it with").into());
            }
            app.reference.compare = Some((left.0.clone(), with.as_ref().map(|_| right.0.clone())));
            app.reference.show_all = false;
            let c = compared(app).ok_or(tr("Nothing to compare"))?;
            let lower = |n: &str| match n {
                LOAD_ORDER => tr("the load order").to_string(),
                n => n.to_string(),
            };
            Ok(tr!(
                "{} against {}: {} only in {}, {} only in {}, {} in both{}",
                c.left,
                lower(&c.right),
                c.only_left.len(),
                c.left,
                c.only_right.len(),
                lower(&c.right),
                c.both,
                match c.moved.len() {
                    0 => String::new(),
                    n => tr!(", {} in another place", n),
                }
            ))
        }
        Action::ListCompareClose => match app.reference.compare.take() {
            Some(_) => Ok(tr("Comparison closed").into()),
            None => Err(tr("No lists are being compared").into()),
        },
        Action::ListCompareShowAll { on } => {
            app.reference.show_all = *on;
            Ok(if *on {
                tr("Showing every mod").into()
            } else {
                tr!("Showing the first {}", LISTED)
            })
        }
        Action::ListReference { name } => {
            let Some(name) = name else {
                app.reference.list = None;
                crate::inactive::sync(app);
                return Ok(tr("No reference list: Inactive marks nothing").into());
            };
            let list = app
                .lists
                .find(name)
                .ok_or_else(|| tr!("No list is named {}", format!("{name:?}")))?;
            let shown = list.name.clone();
            app.reference.list = Some(shown.clone());
            crate::inactive::sync(app);
            let n = app.mods.marked_count(crate::inactive::REFERENCE);
            let inactive = app
                .mods
                .list(Side::Inactive)
                .iter()
                .filter(|&&u| app.mods.is_marked(crate::inactive::REFERENCE, u))
                .count();
            Ok(tr_count!(
                n,
                "Reference: {}. {} of its {} installed mod inactive, marked in Inactive",
                "Reference: {}. {} of its {} installed mods inactive, marked in Inactive",
                shown,
                inactive,
                n
            ))
        }
        _ => Err(tr("Not a reference action").into()),
    }
}

/// The reference and comparison in `--describe`.
pub fn describe(app: &App) -> serde_json::Value {
    serde_json::json!({
        "reference": app.reference.list,
        "marked_in_inactive": app.mods.list(Side::Inactive).iter()
            .filter(|&&u| app.mods.is_marked(crate::inactive::REFERENCE, u)).count(),
        "compared": compared(app),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Mods;
    use rimstack_core::mods::demo;

    fn app() -> App {
        let mut all = demo::generate(30);
        for (i, m) in all.iter_mut().enumerate() {
            m.id = format!("Test.Mod{i}");
            m.name = format!("Mod {i}");
        }
        let inactive = all.split_off(10);
        App::with(Mods::new(all, inactive), "test")
    }

    fn ids(n: &[usize]) -> Vec<String> {
        n.iter().map(|i| format!("test.mod{i}")).collect()
    }

    #[test]
    fn two_lists_compare_by_what_each_has_and_where() {
        let mut a = app();
        a.lists.keep("Old", ids(&[0, 1, 2, 3, 20]), None).unwrap();
        a.lists.keep("New", ids(&[3, 0, 1, 2, 25]), None).unwrap();
        a.apply(&Action::ListCompare {
            name: "Old".into(),
            with: Some("new".into()),
        })
        .unwrap();
        let c = compared(&a).unwrap();
        assert_eq!(c.right, "New");
        assert_eq!(c.only_left[0].name, "Mod 20");
        assert_eq!(c.only_right[0].name, "Mod 25");
        assert_eq!(c.both, 4);
        assert_eq!(
            c.moved,
            [Moved {
                name: "Mod 3".into(),
                from: 4,
                to: 1
            }],
            "one mod moved, not every mod it shifted"
        );
        assert!(
            a.apply(&Action::ListCompare {
                name: "Old".into(),
                with: Some("Old".into())
            })
            .is_err()
        );
    }

    #[test]
    fn a_steam_entry_compares_as_its_installed_mod() {
        let mut all = demo::generate(5);
        for (i, m) in all.iter_mut().enumerate() {
            m.id = format!("Test.Mod{i}");
            m.name = format!("Mod {i}");
        }
        all[1].workshop = true;
        let inactive = all.split_off(3);
        let mut a = App::with(Mods::new(all, inactive), "test");
        let wid = crate::unsubscribe::made_up_id(1);
        a.lists
            .keep("From Steam", vec![format!("steam:{wid}")], None)
            .unwrap();
        a.apply(&Action::ListCompare {
            name: "From Steam".into(),
            with: None,
        })
        .unwrap();
        let c = compared(&a).unwrap();
        assert_eq!(c.both, 1);
        assert!(
            c.only_left.is_empty(),
            "not shown missing: {:?}",
            c.only_left
        );
    }

    #[test]
    fn a_list_against_the_load_order_follows_the_load_order() {
        let mut a = app();
        a.lists.keep("Base", ids(&[0, 1, 2]), None).unwrap();
        a.apply(&Action::ListCompare {
            name: "Base".into(),
            with: None,
        })
        .unwrap();
        let c = compared(&a).unwrap();
        assert_eq!((c.both, c.only_right.len()), (3, 7));
        a.apply(&Action::Deactivate {
            name: "Mod 1".into(),
        })
        .unwrap();
        let c = compared(&a).unwrap();
        assert_eq!(c.only_left[0].name, "Mod 1");
        a.apply(&Action::ListCompareClose).unwrap();
        assert!(compared(&a).is_none());
    }

    #[test]
    fn a_reference_list_marks_its_inactive_mods_and_its_filter_word_finds_them() {
        let mut a = app();
        a.lists
            .keep("Medieval run", ids(&[0, 12, 15, 99]), None)
            .unwrap();
        a.apply(&Action::ListReference {
            name: Some("medieval run".into()),
        })
        .unwrap();
        assert!(a.notice.contains("2 of its 3"), "{}", a.notice);
        let m12 = a.find("Mod 12").unwrap();
        assert!(a.mods.is_marked(crate::inactive::REFERENCE, m12));
        a.apply(&Action::Filter {
            text: "in:list:medieval-run".into(),
        })
        .unwrap();
        assert_eq!(a.mods.matched(Side::Inactive), 2);
        assert_eq!(a.mods.matched(Side::Active), 1);
        a.apply(&Action::ListReference { name: None }).unwrap();
        assert!(!a.mods.is_marked(crate::inactive::REFERENCE, m12));
        assert!(
            a.apply(&Action::ListReference {
                name: Some("nope".into())
            })
            .is_err()
        );
    }
}
