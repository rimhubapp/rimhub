//! Copies: one mod installed more than once (a copy in the game's own Mods folder and its Workshop
//! subscription, say), and mods whose names say they may be the same mod (a "(Continued)" fork).
//!
//! The game loads one copy of a package ID: the one written in `ModsConfig.xml`, which is the
//! copy in RimHub's load order (`rimstack-core` resolves the local copy first, a Workshop one
//! when written with `_steam`). So "which copy is used" is "which copy is in the load order", and
//! choosing another is `copy_use`: one undo step that puts it where the other was, reaching the
//! game on Save. An inactive local duplicate can also be moved to the Recycle Bin.
//!
//! Copies share a `model::rule_key` (the package ID without `_steam`; a made-up mod's name).
//! The groups are worked out once per set of mods (`Mods::total`), not per frame.

use std::cell::RefCell;
use std::collections::HashMap;

use rimstack_core::base::versions::newer;
use rimstack_core::mods::list::Mod;

use crate::app::{Action, App};
use crate::model::{Side, rule_key};

#[derive(Default)]
pub struct Copies {
    cache: RefCell<Option<Groups>>,
}

#[derive(Default)]
struct Groups {
    /// `Mods::total` when worked out.
    total: usize,
    /// Each mod installed more than once, by `uid`: its group in `copies`.
    copy_of: HashMap<u32, usize>,
    copies: Vec<Vec<u32>>,
    /// Each mod whose name matches another package's, by `uid`: its group in `named`.
    name_of: HashMap<u32, usize>,
    named: Vec<Vec<u32>>,
}

/// A name as `rimstack-core` compares titles for possible duplicates: spaces collapsed, case
/// folded, and a "(Continued)" or "[Fork]" ending dropped.
fn title_key(title: &str) -> Option<String> {
    let name = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let base = [" (continued)", " [continued]", " (fork)", " [fork]"]
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(&name);
    (!base.is_empty()).then(|| base.to_owned())
}

impl Groups {
    fn of(s: &App) -> Groups {
        let installed_game = s.game.is_some();
        let mut by_key: HashMap<String, Vec<u32>> = HashMap::new();
        let mut by_title: HashMap<String, Vec<u32>> = HashMap::new();
        for side in Side::ALL {
            for &uid in s.mods.list(side) {
                let Some(m) = s.mods.get(uid) else { continue };
                // A mod in ModsConfig.xml that isn't installed is no copy of anything.
                if (installed_game && m.installed.is_none()) || m.leftover {
                    continue;
                }
                let key = rule_key(m);
                if key.is_empty() {
                    continue;
                }
                by_key.entry(key).or_default().push(uid);
                if let Some(title) = title_key(&m.name) {
                    by_title.entry(title).or_default().push(uid);
                }
            }
        }
        let mut g = Groups {
            total: s.mods.total(),
            ..Groups::default()
        };
        let mut copies: Vec<Vec<u32>> = by_key.into_values().filter(|v| v.len() > 1).collect();
        copies.iter_mut().for_each(|v| v.sort_unstable());
        copies.sort();
        for (at, group) in copies.iter().enumerate() {
            g.copy_of.extend(group.iter().map(|&u| (u, at)));
        }
        g.copies = copies;
        // Only names shared across package IDs: copies of one package are copies, not lookalikes.
        let mut named: Vec<Vec<u32>> = by_title
            .into_values()
            .filter(|v| {
                let first = s.mods.get(v[0]).map(rule_key);
                v.iter().any(|&u| s.mods.get(u).map(rule_key) != first)
            })
            .collect();
        named.iter_mut().for_each(|v| v.sort_unstable());
        named.sort();
        for (at, group) in named.iter().enumerate() {
            g.name_of.extend(group.iter().map(|&u| (u, at)));
        }
        g.named = named;
        g
    }
}

impl App {
    fn copy_groups<T>(&self, read: impl FnOnce(&Groups) -> T) -> T {
        let mut cache = self.copies.cache.borrow_mut();
        if cache.as_ref().is_none_or(|g| g.total != self.mods.total()) {
            *cache = Some(Groups::of(self));
        }
        read(cache.as_ref().expect("just worked out"))
    }

    /// The other installed copies of `uid` (empty when it's installed once).
    pub fn copies_of(&self, uid: u32) -> Vec<u32> {
        self.copy_groups(|g| match g.copy_of.get(&uid) {
            Some(&at) => g.copies[at].iter().copied().filter(|&u| u != uid).collect(),
            None => Vec::new(),
        })
    }

    /// Mods of other package IDs whose names say they may be `uid` (a fork, a re-upload).
    pub fn lookalikes_of(&self, uid: u32) -> Vec<u32> {
        let Some(key) = self.mods.get(uid).map(rule_key) else {
            return Vec::new();
        };
        self.copy_groups(|g| match g.name_of.get(&uid) {
            Some(&at) => g.named[at]
                .iter()
                .copied()
                .filter(|&u| self.mods.get(u).map(rule_key).as_deref() != Some(key.as_str()))
                .collect(),
            None => Vec::new(),
        })
    }

    /// Every group of copies (`uid`s), for `--describe`.
    pub fn copy_groups_all(&self) -> Vec<Vec<u32>> {
        self.copy_groups(|g| g.copies.clone())
    }

    /// Where a copy is: "Workshop", "Mods folder", or for a made-up one what it pretends.
    pub fn copy_place(&self, uid: u32) -> &'static str {
        let Some(m) = self.mods.get(uid) else {
            return "";
        };
        let installed = m
            .installed
            .zip(self.game.as_ref())
            .and_then(|(at, g)| g.library.get(at));
        match installed {
            Some(i) => match i.source {
                rimstack_core::rimworld::paths::Source::Workshop => "Workshop",
                rimstack_core::rimworld::paths::Source::Local => "Mods folder",
                rimstack_core::rimworld::paths::Source::Official => "the game",
            },
            None if m.workshop => "Workshop",
            // A made-up mod stands in for the copy in the game's own Mods folder.
            None => "Mods folder",
        }
    }

    /// Whether copy `a` is newer than copy `b`: by the mod's own version when both say one and
    /// they differ, else by the newest game version each lists, as RimStack judges it.
    pub fn copy_newer(&self, a: u32, b: u32) -> bool {
        let (Some(a), Some(b)) = (self.mods.get(a), self.mods.get(b)) else {
            return false;
        };
        let version = |m: &Mod| {
            let installed = m.installed.zip(self.game.as_ref());
            match installed.and_then(|(at, g)| g.library.get(at)?.about.as_ref().ok()) {
                Some(about) => about.mod_version.clone().unwrap_or_default(),
                None => m.version.clone(),
            }
        };
        let (va, vb) = (version(a), version(b));
        if !va.is_empty() && !vb.is_empty() && (newer(&va, &vb) || newer(&vb, &va)) {
            return newer(&vb, &va);
        }
        !a.latest_game.is_empty() && newer(&b.latest_game, &a.latest_game)
    }
}

/// The sentence Details says about a mod's copies: which one the game uses.
pub fn verdict(s: &App, uid: u32) -> Option<String> {
    let others = s.copies_of(uid);
    if others.is_empty() {
        return None;
    }
    let active = |u: u32| {
        s.mods
            .place(u)
            .is_some_and(|(side, _)| side == Side::Active)
    };
    let used: Vec<u32> = std::iter::once(uid)
        .chain(others.iter().copied())
        .filter(|&u| active(u))
        .collect();
    let n = others.len() + 1;
    let newest_other = others.iter().copied().find(|&o| s.copy_newer(o, uid));
    Some(match used.as_slice() {
        [] => crate::tr!(
            "Installed {} times. None is in the load order; pick the copy the game should use.",
            n
        ),
        [one] if *one == uid => match newest_other {
            Some(o) => crate::tr!(
                "Installed {} times. The game uses this copy ({}), but the one from the {} is newer.",
                n,
                s.copy_place(uid),
                s.copy_place(o)
            ),
            None => crate::tr!(
                "Installed {} times. The game uses this copy ({}).",
                n,
                s.copy_place(uid)
            ),
        },
        [one] => {
            let newer = s.copy_newer(uid, *one);
            crate::tr!(
                "Installed {} times. The game uses the copy from the {}{}, not this one.",
                n,
                s.copy_place(*one),
                if newer { ", which is older" } else { "" }
            )
        }
        _ => crate::tr!(
            "Installed {} times, and {} copies are in the load order: the game loads only one. Pick one.",
            n,
            used.len()
        ),
    })
}

/// A made-up copy of a made-up mod in the load order, newer and "from the Workshop", so the
/// copies can be seen and tested without a game. Returns the copy's `uid`.
pub fn made_up(s: &mut App) -> Option<u32> {
    let original = *s.mods.list(Side::Active).get(7)?;
    let mut copy = s.mods.get(original)?.clone();
    copy.workshop = true;
    copy.local = false;
    copy.version = format!("{}.1", copy.version);
    copy.latest_game = s.mods.current_game();
    let uid = s.mods.add_installed(copy);
    // And a fork of another one under a "(Continued)" name, by someone else.
    if let Some(&forked) = s.mods.list(Side::Active).get(9)
        && let Some(m) = s.mods.get(forked)
    {
        let mut fork = m.clone();
        fork.name = format!("{} (Continued)", m.name);
        fork.author = "Mlie".into();
        fork.latest_game = s.mods.current_game();
        s.mods.add_installed(fork);
    }
    Some(uid)
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    let Action::CopyUse { name } = action else {
        unreachable!("only copy_use reaches here")
    };
    let uid = s
        .find(name)
        .ok_or_else(|| crate::tr!("no mod is named {}", format!("{:?}", name)))?;
    let shown = s.mods.get(uid).map_or(String::new(), |m| m.name.clone());
    let others = s.copies_of(uid);
    if others.is_empty() {
        return Err(crate::tr!("{} is installed only once", shown));
    }
    let active = |s: &App, u: u32| {
        s.mods
            .place(u)
            .is_some_and(|(side, _)| side == Side::Active)
    };
    let mut in_order: Vec<u32> = others.iter().copied().filter(|&o| active(s, o)).collect();
    in_order.sort_by_key(|&o| s.mods.place(o).map(|(_, at)| at));
    if active(s, uid) && in_order.is_empty() {
        return Ok(crate::tr!(
            "The game already uses this copy of {} ({})",
            shown,
            s.copy_place(uid)
        ));
    }
    s.sort = None;
    s.dep_prompt = None;
    let prior = s.mods.undo_len();
    if !active(s, uid) {
        s.mods.move_to(uid, Side::Active, in_order.first().copied());
    }
    for o in in_order {
        s.mods.move_to(o, Side::Inactive, None);
    }
    s.mods.squash_undo_since(prior);
    s.selected = Some(uid);
    Ok(crate::tr!(
        "The load order now uses the copy of {} from the {} (Save writes it; undo takes it back)",
        shown,
        s.copy_place(uid)
    ))
}

/// The palette's entries for the selected mod's note, set-aside textures and copies.
pub fn palette(s: &App) -> Vec<crate::palette::Entry> {
    let Some((uid, m)) = s.selected.and_then(|u| s.mods.get(u).map(|m| (u, m))) else {
        return Vec::new();
    };
    let entry = crate::palette::selected_command;
    let name = format!("#{uid}");
    let mut out = Vec::new();
    let label = match s.note_of(uid) {
        Some(_) => rimstack_core::say!("Edit your note on {}", m.name),
        None => rimstack_core::say!("Write a note on {}", m.name),
    };
    out.push(entry(label, Action::NoteEdit { name: name.clone() }));
    let aside = s.set_aside(uid).len();
    if aside > 0 {
        out.push(entry(
            rimstack_core::say_n!(
                aside,
                "Put back {} set-aside texture of {}",
                "Put back {} set-aside textures of {}",
                m.name
            ),
            Action::UnhideAll { name: name.clone() },
        ));
    }
    let active = |u: u32| {
        s.mods
            .place(u)
            .is_some_and(|(side, _)| side == Side::Active)
    };
    let mut picks: Vec<u32> = s
        .copies_of(uid)
        .into_iter()
        .map(|other| match active(uid) && !active(other) {
            // The game uses this one: offer the other.
            true => other,
            // Otherwise offer this one: into the load order, or the only copy kept there.
            false => uid,
        })
        .collect();
    picks.dedup();
    for pick in picks {
        out.push(entry(
            rimstack_core::say!(
                "Use the copy of {} from the {}",
                m.name,
                rimstack_core::base::sentence::Sentence::named(s.copy_place(pick)).inside()
            ),
            Action::CopyUse {
                name: format!("#{pick}"),
            },
        ));
    }
    out
}

/// Copies in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let groups: Vec<_> = s
        .copy_groups_all()
        .into_iter()
        .take(20)
        .map(|group| {
            let copies: Vec<_> = group
                .iter()
                .map(|&u| {
                    let m = s.mods.get(u);
                    serde_json::json!({
                        "uid": u,
                        "name": m.map(|m| m.name.as_str()),
                        "from": s.copy_place(u),
                        "version": m.map(|m| m.version.as_str()),
                        "in_load_order": s.mods.place(u).is_some_and(|(side, _)| side == Side::Active),
                    })
                })
                .collect();
            serde_json::json!(copies)
        })
        .collect();
    serde_json::json!({ "groups": groups })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_made_up_copy_is_found_and_the_other_copy_can_be_chosen_as_one_undo_step() {
        let mut s = App::demo();
        let original = s.mods.list(Side::Active)[7];
        let place = s.mods.place(original).unwrap().1;
        let copy = made_up(&mut s).unwrap();
        assert_eq!(s.copies_of(original), [copy]);
        assert_eq!(s.copies_of(copy), [original]);
        assert!(s.copy_newer(copy, original));
        assert!(verdict(&s, original).unwrap().contains("Workshop is newer"));
        assert!(verdict(&s, copy).unwrap().contains("not this one"));
        let undo = s.mods.undo_len();

        s.apply(&Action::CopyUse {
            name: format!("#{copy}"),
        })
        .unwrap();
        assert!(s.notice.contains("Workshop"), "{}", s.notice);
        assert_eq!(
            s.mods.place(copy),
            Some((Side::Active, place)),
            "in its place"
        );
        assert_eq!(s.mods.place(original).unwrap().0, Side::Inactive);
        assert_eq!(s.mods.undo_len(), undo + 1, "one undo step");
        s.apply(&Action::CopyUse {
            name: format!("#{copy}"),
        })
        .unwrap();
        assert!(s.notice.contains("already uses"), "{}", s.notice);
        assert_eq!(
            s.mods.undo_len(),
            undo + 1,
            "choosing it again changes nothing"
        );
        s.apply(&Action::Undo).unwrap();
        assert_eq!(s.mods.place(original), Some((Side::Active, place)));
        assert_eq!(s.mods.place(copy).unwrap().0, Side::Inactive);
    }

    #[test]
    fn two_copies_in_the_load_order_are_an_issue_and_choosing_one_drops_the_other() {
        let mut s = App::demo();
        let original = s.mods.list(Side::Active)[7];
        let copy = made_up(&mut s).unwrap();
        s.apply(&Action::Activate {
            name: format!("#{copy}"),
        })
        .unwrap();
        assert!(s.mods.problems().iter().any(|p| p.kind == "duplicate"));
        assert!(
            verdict(&s, copy)
                .unwrap()
                .contains("2 copies are in the load order")
        );
        s.apply(&Action::CopyUse {
            name: format!("#{original}"),
        })
        .unwrap();
        assert!(!s.mods.problems().iter().any(|p| p.kind == "duplicate"));
        assert_eq!(s.mods.place(original).unwrap().0, Side::Active);
        assert_eq!(s.mods.place(copy).unwrap().0, Side::Inactive);
    }

    #[test]
    fn a_fork_is_a_lookalike_not_a_copy_and_a_lone_mod_has_neither() {
        let mut s = App::demo();
        let forked = s.mods.list(Side::Active)[9];
        made_up(&mut s);
        let fork = s.mods.total() as u32 - 1;
        assert!(s.mods.get(fork).unwrap().name.ends_with("(Continued)"));
        assert_eq!(s.lookalikes_of(forked), [fork]);
        assert!(s.copies_of(forked).is_empty());
        let lone = s.mods.list(Side::Active)[3];
        assert!(s.copies_of(lone).is_empty() && s.lookalikes_of(lone).is_empty());
        assert!(
            s.apply(&Action::CopyUse {
                name: format!("#{lone}")
            })
            .is_err()
        );
    }
}
