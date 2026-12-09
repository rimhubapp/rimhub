//! Several mods selected at once, as RimStack's Mods screen has it: a click selects one,
//! Ctrl+click adds or drops one, Shift+click selects the run of shown rows from the first one
//! selected, Ctrl+A every mod the list shows, Escape goes back to one.
//!
//! `App::selected` stays the one mod everything else follows (Details, the dependency lens, the
//! arrows); `App::selection` holds every mod selected alongside it, all in its list. A selection
//! that no longer holds `selected` (anything that picks another mod) counts as just `selected`,
//! so code that only ever sets `selected` keeps working, and `tidy` drops what's gone after
//! every action. Mods the filter hides stay selected, as RimStack keeps them; the selection bar
//! says how many aren't in view.
//!
//! The bulk actions (`ActivateMods`, `DeactivateMods`, `MoveModsBefore`) change the load order in
//! one undo step, whatever the number of mods.

use crate::language::tr;
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::model::{Row, Side};

/// How `SelectMods` changes the selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Just these mods, the first one leading (a click).
    #[default]
    Only,
    /// These mods as well (in the same list as the selection; else just these).
    Add,
    /// Each mod in or out, the one leading excepted (Ctrl+click).
    Toggle,
    /// The shown rows from the leading mod to the first one named (Shift+click).
    Range,
}

/// Every selected mod, the leading one first.
pub fn chosen(s: &App) -> Vec<u32> {
    let Some(first) = s.selected else {
        return Vec::new();
    };
    if s.selection.len() > 1 && s.selection.contains(&first) {
        let mut all = vec![first];
        all.extend(
            s.selection
                .iter()
                .copied()
                .filter(|&u| u != first && live(s, u)),
        );
        all
    } else {
        vec![first]
    }
}

/// `chosen` as a set, for the rows to look up.
pub fn chosen_set(s: &App) -> HashSet<u32> {
    chosen(s).into_iter().collect()
}

/// Whether more than one mod is selected.
pub fn is_many(s: &App) -> bool {
    chosen(s).len() > 1
}

/// The list the selection is in.
pub fn side(s: &App) -> Option<Side> {
    s.selected
        .and_then(|u| s.mods.place(u))
        .map(|(side, _)| side)
}

/// A mod that's still installed and not on its way out.
fn live(s: &App, uid: u32) -> bool {
    s.mods.get(uid).is_some() && !s.mods.is_pending(uid)
}

fn side_of(s: &App, uid: u32) -> Option<Side> {
    s.mods.place(uid).map(|(side, _)| side)
}

/// The mods `side` shows, in order.
pub fn shown(s: &App, side: Side) -> Vec<u32> {
    s.mods
        .rows(side)
        .iter()
        .filter_map(|r| match r {
            Row::Mod(u) => Some(*u),
            _ => None,
        })
        .collect()
}

/// Selects `uid` alone: a plain click (view state, as selecting has always been).
pub fn select_only(s: &mut App, uid: u32) {
    s.selected = Some(uid);
    s.selection.clear();
}

/// Drops mods that are gone, hidden as leaving, or in the other list from the selection, and
/// a leading mod that's leaving. Runs after every action and every rescan.
pub fn tidy(s: &mut App) {
    if let Some(first) = s.selected
        && !live(s, first)
    {
        let next = chosen(s).into_iter().find(|&u| u != first && live(s, u));
        s.selected = next.or_else(|| {
            s.mods
                .list(Side::Active)
                .iter()
                .copied()
                .find(|&u| live(s, u))
        });
    }
    let Some(first) = s.selected else {
        s.selection.clear();
        return;
    };
    if !s.selection.contains(&first) {
        s.selection.clear();
        return;
    }
    let on = side_of(s, first);
    let keep: Vec<u32> = s
        .selection
        .iter()
        .copied()
        .filter(|&u| live(s, u) && side_of(s, u) == on)
        .collect();
    s.selection = if keep.len() > 1 { keep } else { Vec::new() };
}

/// Mods named for a bulk action, by uid, each once, in the order named.
fn named_all(s: &App, names: &[String]) -> Result<Vec<u32>, String> {
    if names.is_empty() {
        return Err(tr("Name at least one mod").into());
    }
    let mut seen = HashSet::new();
    let mut uids = Vec::new();
    for name in names {
        let uid = s
            .find(name)
            .ok_or_else(|| crate::tr!("no mod is named {}", format!("{:?}", name)))?;
        if seen.insert(uid) {
            uids.push(uid);
        }
    }
    Ok(uids)
}

fn name_of(s: &App, uid: u32) -> String {
    s.mods.get(uid).map(|m| m.name.clone()).unwrap_or_default()
}

/// How a bulk change is said: the mod's name for one, the count for more.
fn said(s: &App, uids: &[u32]) -> String {
    match uids {
        [one] => name_of(s, *one),
        many => crate::tr_n!(many.len(), "{} mod", "{} mods"),
    }
}

/// Sets the selection to `uids` (all in `uids[0]`'s list), `first` leading.
fn set(s: &mut App, first: u32, uids: Vec<u32>) {
    let on = side_of(s, first);
    let mut seen = HashSet::new();
    let all: Vec<u32> = std::iter::once(first)
        .chain(uids)
        .filter(|&u| side_of(s, u) == on && seen.insert(u))
        .collect();
    if s.selected != Some(first) {
        s.deps_dependents_expanded = false;
        s.dep_prompt = None;
    }
    s.selected = Some(first);
    s.selection = if all.len() > 1 { all } else { Vec::new() };
}

fn count_said(s: &App) -> String {
    match chosen(s).as_slice() {
        [] => tr("Nothing selected").into(),
        [one] => crate::tr!("Selected {}", name_of(s, *one)),
        many => crate::tr_n!(many.len(), "{} mod selected", "{} mods selected"),
    }
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::SelectMods { mods, how } => {
            let uids = named_all(s, mods)?;
            let now = chosen(s);
            let same_list = |s: &App, u: u32| s.selected.is_some() && side_of(s, u) == side(s);
            match how {
                How::Only => set(s, uids[0], uids.clone()),
                How::Add if same_list(s, uids[0]) => {
                    let first = now[0];
                    set(s, first, now.into_iter().chain(uids).collect());
                }
                How::Toggle if same_list(s, uids[0]) => {
                    let first = now[0];
                    let mut all = now;
                    for u in uids {
                        if u == first {
                            continue;
                        }
                        match all.iter().position(|&x| x == u) {
                            Some(at) => drop(all.remove(at)),
                            None => all.push(u),
                        }
                    }
                    set(s, first, all);
                }
                How::Range if same_list(s, uids[0]) => {
                    let first = now[0];
                    let on = side(s).unwrap_or(Side::Inactive);
                    let rows = shown(s, on);
                    let ends = (
                        rows.iter().position(|&u| u == first),
                        rows.iter().position(|&u| u == uids[0]),
                    );
                    match ends {
                        (Some(a), Some(b)) => {
                            let run = rows[a.min(b)..=a.max(b)].to_vec();
                            set(s, first, run);
                        }
                        // The leading mod isn't shown (filtered, folded): start again from here.
                        _ => set(s, uids[0], Vec::new()),
                    }
                }
                _ => set(s, uids[0], uids.clone()),
            }
            if let Some(first) = s.selected {
                s.palette.reveal = s.mods.reveal(first);
            }
            Ok(count_said(s))
        }
        Action::SelectAll { side } => {
            let all = shown(s, *side);
            if all.is_empty() {
                return Err(match side {
                    Side::Active => tr("No active mods are shown").into(),
                    Side::Inactive => tr("No inactive mods are shown").into(),
                });
            }
            let first = s.selected.filter(|u| all.contains(u)).unwrap_or(all[0]);
            set(s, first, all);
            Ok(count_said(s))
        }
        Action::SelectInvert { side } => {
            let all = shown(s, *side);
            let now: HashSet<u32> = chosen(s)
                .into_iter()
                .filter(|&u| side_of(s, u) == Some(*side))
                .collect();
            let left: Vec<u32> = all.into_iter().filter(|u| !now.contains(u)).collect();
            let Some(&first) = left.first() else {
                return Err(tr("Every mod shown is selected already").into());
            };
            set(s, first, left);
            Ok(count_said(s))
        }
        Action::SelectClear => {
            if !is_many(s) {
                return Ok(tr("Only one mod is selected").into());
            }
            s.selection.clear();
            Ok(count_said(s))
        }
        Action::ActivateMods { mods } => {
            let uids: Vec<u32> = named_all(s, mods)?
                .into_iter()
                .filter(|&u| side_of(s, u) == Some(Side::Inactive))
                .collect();
            if uids.is_empty() {
                return Ok(tr("They're already in the load order").into());
            }
            s.mods.activate_many_before(&uids, None, false, false);
            s.dep_prompt = None;
            let needed = s.deps().all_needed_inactive(&s.mods).len();
            let mut said = crate::tr!("Added {} to the load order", said(s, &uids));
            if needed > 0 {
                said += &crate::tr_n!(
                    needed,
                    "; {} mod the load order needs is still inactive",
                    "; {} mods the load order needs are still inactive"
                );
            }
            Ok(said)
        }
        Action::DeactivateMods { mods } => {
            let uids: Vec<u32> = named_all(s, mods)?
                .into_iter()
                .filter(|&u| side_of(s, u) == Some(Side::Active))
                .collect();
            if uids.is_empty() {
                return Ok(tr("They're already inactive").into());
            }
            let leaving: HashSet<u32> = uids.iter().copied().collect();
            let mut need = HashSet::new();
            {
                let g = s.deps();
                for &u in &uids {
                    need.extend(
                        g.breaking_active_dependents(&s.mods, u)
                            .into_iter()
                            .filter(|d| !leaving.contains(d)),
                    );
                }
            }
            s.mods.deactivate_many(&uids);
            s.dep_prompt = None;
            let mut said = crate::tr!("Removed {} from the load order", said(s, &uids));
            if !need.is_empty() {
                let n = need.len();
                said += &crate::tr_n!(
                    n,
                    "; {} active mod still needs them",
                    "; {} active mods still need them"
                );
            }
            Ok(said)
        }
        Action::MoveModsBefore { mods, before } => {
            let uids = named_all(s, mods)?;
            let target = s
                .find(before)
                .ok_or_else(|| crate::tr!("no mod is named {}", format!("{:?}", before)))?;
            if s.mods.place(target).map(|(side, _)| side) != Some(Side::Active) {
                return Err(crate::tr!("{} isn't in the load order", before));
            }
            if !s.mods.move_many_before(&uids, Some(target)) {
                return Err(crate::tr!("They're already just before {}", before));
            }
            s.dep_prompt = None;
            Ok(crate::tr!("Moved {} before {}", said(s, &uids), before))
        }
        _ => unreachable!("only selection actions reach here"),
    }
}

/// The selection for `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let all = chosen(s);
    let hidden = side(s).map_or(0, |side| {
        let shown: HashSet<u32> = shown(s, side).into_iter().collect();
        all.iter().filter(|u| !shown.contains(u)).count()
    });
    serde_json::json!({
        "count": all.len(),
        "side": side(s),
        "mods": all.iter().take(50).map(|&u| name_of(s, u)).collect::<Vec<_>>(),
        "not_in_view": hidden,
    })
}

/// The selection's mods as actions name them.
pub fn names(uids: &[u32]) -> Vec<String> {
    uids.iter().map(|u| format!("#{u}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Mods;
    use rimstack_core::mods::demo;

    /// 20 active and 40 inactive made-up mods.
    fn app() -> App {
        let (mut active, mut inactive) = (Vec::new(), Vec::new());
        for (i, m) in demo::generate(60).into_iter().enumerate() {
            if i % 3 == 0 {
                active.push(m)
            } else {
                inactive.push(m)
            }
        }
        App::with(Mods::new(active, inactive), "test")
    }

    fn pick(a: &mut App, uids: &[u32], how: How) {
        a.apply(&Action::SelectMods {
            mods: names(uids),
            how,
        })
        .unwrap();
    }

    #[test]
    fn ctrl_click_toggles_and_the_leading_mod_stays() {
        let mut a = app();
        let rows = shown(&a, Side::Inactive);
        pick(&mut a, &[rows[0]], How::Only);
        pick(&mut a, &[rows[3]], How::Toggle);
        pick(&mut a, &[rows[5]], How::Toggle);
        assert_eq!(chosen(&a), vec![rows[0], rows[3], rows[5]]);
        pick(&mut a, &[rows[3]], How::Toggle);
        assert_eq!(chosen(&a), vec![rows[0], rows[5]]);
        // The leading mod can't be toggled off; Details keeps following it.
        pick(&mut a, &[rows[0]], How::Toggle);
        assert_eq!(chosen(&a), vec![rows[0], rows[5]]);
        assert_eq!(a.selected, Some(rows[0]));
        // Ctrl+click in the other list starts again there.
        let active = shown(&a, Side::Active)[2];
        pick(&mut a, &[active], How::Toggle);
        assert_eq!(chosen(&a), vec![active]);
    }

    #[test]
    fn shift_click_selects_the_shown_rows_between() {
        let mut a = app();
        let rows = shown(&a, Side::Inactive);
        pick(&mut a, &[rows[6]], How::Only);
        pick(&mut a, &[rows[2]], How::Range);
        assert_eq!(chosen_set(&a), rows[2..=6].iter().copied().collect());
        assert_eq!(a.selected, Some(rows[6]), "the anchor leads");
        // With a filter on, only the rows it shows are in the run.
        let name = a.mods.get(rows[6]).unwrap().name.clone();
        let word = name.split_whitespace().next().unwrap().to_string();
        a.apply(&Action::Filter { text: word }).unwrap();
        let filtered = shown(&a, Side::Inactive);
        let (lo, hi) = (filtered[0], *filtered.last().unwrap());
        pick(&mut a, &[lo], How::Only);
        pick(&mut a, &[hi], How::Range);
        assert_eq!(chosen(&a).len(), filtered.len());
        assert!(chosen(&a).iter().all(|u| filtered.contains(u)));
    }

    #[test]
    fn select_all_takes_what_the_list_shows_and_escape_goes_back_to_one() {
        let mut a = app();
        a.apply(&Action::Filter { text: "a".into() }).unwrap();
        a.apply(&Action::SelectAll {
            side: Side::Inactive,
        })
        .unwrap();
        assert_eq!(chosen(&a).len(), shown(&a, Side::Inactive).len());
        assert!(chosen(&a).len() > 1);
        a.apply(&Action::SelectClear).unwrap();
        assert_eq!(chosen(&a).len(), 1);
        // Picking one mod any other way ends the selection too.
        a.apply(&Action::SelectAll {
            side: Side::Inactive,
        })
        .unwrap();
        let other = shown(&a, Side::Active)[0];
        a.selected = Some(other);
        assert_eq!(chosen(&a), vec![other]);
    }

    #[test]
    fn mods_that_leave_drop_out_of_the_selection() {
        let mut a = app();
        let rows = shown(&a, Side::Inactive);
        pick(&mut a, &rows[..4], How::Only);
        assert_eq!(chosen(&a).len(), 4);
        // One of them moves to the load order alone: it leaves the selection's list.
        a.apply(&Action::Activate {
            name: format!("#{}", rows[2]),
        })
        .unwrap();
        // `Activate` led with that mod, which ends the multi-selection; select again.
        pick(&mut a, &[rows[0], rows[1], rows[3]], How::Only);
        a.mods.set_pending("recycle", [rows[1]].into());
        a.apply(&Action::Filter {
            text: String::new(),
        })
        .unwrap();
        assert_eq!(chosen(&a), vec![rows[0], rows[3]]);
        // The leading mod leaving hands the lead on.
        a.mods.set_pending("recycle", [rows[0], rows[1]].into());
        a.apply(&Action::Filter {
            text: String::new(),
        })
        .unwrap();
        assert_eq!(a.selected, Some(rows[3]));
        assert!(
            a.find(&format!("#{}", rows[0])).is_none(),
            "hidden from names"
        );
    }

    #[test]
    fn bulk_add_and_remove_are_one_undo_step_each() {
        let mut a = app();
        let rows = shown(&a, Side::Inactive);
        let three = names(&rows[..3]);
        a.apply(&Action::ActivateMods {
            mods: three.clone(),
        })
        .unwrap();
        assert!(
            rows[..3]
                .iter()
                .all(|&u| a.mods.place(u).unwrap().0 == Side::Active)
        );
        assert_eq!(a.mods.undo_len(), 1);
        a.apply(&Action::DeactivateMods { mods: three }).unwrap();
        assert_eq!(a.mods.undo_len(), 2);
        a.apply(&Action::Undo).unwrap();
        assert!(
            rows[..3]
                .iter()
                .all(|&u| a.mods.place(u).unwrap().0 == Side::Active)
        );
        a.apply(&Action::Undo).unwrap();
        assert!(
            rows[..3]
                .iter()
                .all(|&u| a.mods.place(u).unwrap().0 == Side::Inactive)
        );
        assert!(a.apply(&Action::Undo).is_err(), "nothing more to undo");
    }

    #[test]
    fn a_dragged_selection_lands_together_before_the_target_in_one_step() {
        let mut a = app();
        let active = a.mods.list(Side::Active).to_vec();
        let inactive = shown(&a, Side::Inactive)[0];
        let target = active[2];
        a.apply(&Action::MoveModsBefore {
            mods: names(&[active[9], inactive, active[5]]),
            before: format!("#{target}"),
        })
        .unwrap();
        let now = a.mods.list(Side::Active);
        let at = now.iter().position(|&u| u == target).unwrap();
        assert_eq!(&now[at - 3..at], &[active[5], active[9], inactive]);
        assert_eq!(a.mods.undo_len(), 1);
        a.apply(&Action::Undo).unwrap();
        assert_eq!(a.mods.list(Side::Active), active.as_slice());
    }
}
