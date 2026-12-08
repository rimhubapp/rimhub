//! Your own load rules: "load A before B", which outrank the community's rules and the mods' own
//! (`rimstack_core::mods::userrules`). Sort follows them, and the Details view's Load order tab
//! lists, adds and removes them.
//!
//! **Where they live.** `rules.json` in `<data>/RimHub` (`brand::FOLDER`), the same file and
//! format RimStack keeps in `<data>/RimStack/rules.json`. Until RimHub has its own, RimStack's is
//! read, so a RimStack player's rules come along; the first change writes RimHub's copy, and
//! RimStack's file is never written. Headless runs and made-up mods keep rules for the run only.
//!
//! Rules name mods by `model::rule_key`: the package ID, or a made-up mod's name.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rimstack_core::mods::userrules::UserRules;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::model::rule_key;

/// Which way the mod being picked for loads, relative to the selected one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    /// The selected mod loads after the one clicked next.
    After,
    /// The selected mod loads before the one clicked next.
    Before,
}

#[derive(Default)]
pub struct Yours {
    pub rules: UserRules,
    /// RimHub's `rules.json`; `None` keeps the rules for this run only.
    pub path: Option<PathBuf>,
    /// Read from RimStack's file, and not yet changed here.
    pub from_rimstack: bool,
    /// Waiting for the other mod of a new rule: the mod the rule is for, and which way.
    pub picking: Option<(u32, Pick)>,
    /// Writes off the window's thread, newest wins; `None` writes in place (tests).
    writer: Option<(Sender<UserRules>, Receiver<String>)>,
}

/// RimHub's rules file and RimStack's, under the system's data folder.
pub fn default_files() -> (Option<PathBuf>, Option<PathBuf>) {
    let (own, rimstack) = crate::lists::default_dirs();
    let file = |lists: Option<PathBuf>| Some(lists?.parent()?.join("rules.json"));
    (file(own), file(rimstack))
}

impl Yours {
    /// Reads RimHub's file, or RimStack's when RimHub has none yet. Small, and read once before
    /// the window opens, as `settings.json` is.
    pub fn load(own: PathBuf, rimstack: Option<&Path>) -> Yours {
        let (rules, from_rimstack) = match (own.is_file(), rimstack) {
            (false, Some(theirs)) if theirs.is_file() => (UserRules::read(theirs), true),
            _ => (UserRules::read(&own), false),
        };
        Yours {
            rules,
            path: Some(own),
            from_rimstack,
            ..Yours::default()
        }
    }

    /// Keeps the rules on a thread of their own, so the window never waits on the disk.
    pub fn write_in_background(&mut self) {
        let (tx, rx) = channel::<UserRules>();
        let (said, heard) = channel();
        let Some(path) = self.path.clone() else {
            return;
        };
        std::thread::spawn(move || {
            while let Ok(mut rules) = rx.recv() {
                // Only the newest of a burst is worth writing.
                while let Ok(newer) = rx.try_recv() {
                    rules = newer;
                }
                if let Err(why) = rules.write(&path) {
                    let _ = said.send(format!("Your load rules weren't kept: {why}"));
                }
            }
        });
        self.writer = Some((tx, heard));
    }

    fn changed(&mut self) -> Result<(), String> {
        self.from_rimstack = false;
        let Some(path) = &self.path else {
            return Ok(());
        };
        match &self.writer {
            Some((tx, _)) => {
                let _ = tx.send(self.rules.clone());
                Ok(())
            }
            None => self
                .rules
                .write(path)
                .map_err(|why| format!("Your load rules weren't kept: {why}")),
        }
    }

    /// A failed background write, said once.
    pub fn poll(&mut self) -> Option<String> {
        let (_, heard) = self.writer.as_ref()?;
        heard.try_recv().ok()
    }

    /// Your rules that name `key`: `(first, then)` pairs, `then` loading after `first`.
    pub fn naming<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a (String, String)> + 'a {
        self.rules
            .pairs()
            .iter()
            .filter(move |(first, then)| first == key || then == key)
    }
}

/// A click on a mod row while a rule waits for its other mod: makes the rule. False when nothing
/// was waiting, so the click selects as usual.
pub fn picked(s: &mut App, uid: u32) -> bool {
    let Some((owner, how)) = s.yours.picking else {
        return false;
    };
    if uid == owner {
        return true;
    }
    let (owner, other) = (format!("#{owner}"), format!("#{uid}"));
    let (first, then) = match how {
        Pick::After => (other, owner),
        Pick::Before => (owner, other),
    };
    crate::ui::act(s, Action::UserRuleAdd { first, then });
    true
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::UserRuleAdd { first, then } | Action::UserRuleRemove { first, then } => {
            let adding = matches!(action, Action::UserRuleAdd { .. });
            // A mod by name, package ID or `#uid`: its key and name. Removing also takes a key
            // as written, since a rule kept from RimStack can name a mod no longer installed.
            let resolve = |given: &str| match s.find(given).and_then(|u| s.mods.get(u)) {
                Some(m) => Ok((rule_key(m), m.name.clone())),
                None if !adding && !given.trim().is_empty() => {
                    let key = rimstack_core::rimworld::id::fold(given);
                    Ok((key.clone(), key))
                }
                None => Err(format!("no mod is named {given:?}")),
            };
            let ((a, a_name), (b, b_name)) = (resolve(first)?, resolve(then)?);
            s.yours.picking = None;
            if adding {
                if a == b {
                    return Err("A mod can't load before itself".into());
                }
                if !s.yours.rules.add(&a, &b) {
                    return Err(format!("You already have {a_name} load before {b_name}"));
                }
            } else if !s.yours.rules.remove(&a, &b) {
                return Err(format!(
                    "There's no rule of yours loading {a_name} before {b_name}"
                ));
            }
            s.yours.changed()?;
            Ok(match adding {
                true => format!("Your rule: {a_name} loads before {b_name}. Sort follows it"),
                false => format!("Removed your rule: {a_name} before {b_name}"),
            })
        }
        Action::UserRulePick { how } => {
            let Some(how) = how else {
                return match s.yours.picking.take() {
                    Some(_) => Ok("No new rule".into()),
                    None => Err("No rule is waiting for a mod".into()),
                };
            };
            let uid = s.selected.ok_or("Select a mod first")?;
            s.yours.picking = Some((uid, *how));
            let name = s.mods.get(uid).map_or("", |m| m.name.as_str());
            Ok(match how {
                Pick::After => format!("Click the mod {name} should load after (Escape cancels)"),
                Pick::Before => format!("Click the mod {name} should load before (Escape cancels)"),
            })
        }
        _ => unreachable!("only your rules' actions reach here"),
    }
}

/// Your rules in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let rules: Vec<_> = s
        .yours
        .rules
        .pairs()
        .iter()
        .map(|(first, then)| serde_json::json!({ "first": first, "then": then }))
        .collect();
    serde_json::json!({
        "rules": rules,
        "from_rimstack": s.yours.from_rimstack,
        "kept_in": s.yours.path,
        "picking": s.yours.picking.map(|(uid, how)| serde_json::json!({ "uid": uid, "how": how })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Side;

    fn two(s: &App) -> (String, String, u32, u32) {
        let active = s.mods.list(Side::Active);
        let (a, b) = (active[3], active[4]);
        (format!("#{a}"), format!("#{b}"), a, b)
    }

    #[test]
    fn a_rule_is_added_once_removed_and_refused_for_one_mod() {
        let mut s = App::demo();
        let (a, b, ua, _) = two(&s);
        s.apply(&Action::UserRuleAdd {
            first: b.clone(),
            then: a.clone(),
        })
        .unwrap();
        assert!(s.notice.starts_with("Your rule"), "{}", s.notice);
        assert_eq!(s.yours.rules.len(), 1);
        let again = s.apply(&Action::UserRuleAdd {
            first: b.clone(),
            then: a.clone(),
        });
        assert!(again.unwrap_err().contains("already"));
        // The opposite replaces it.
        s.apply(&Action::UserRuleAdd {
            first: a.clone(),
            then: b.clone(),
        })
        .unwrap();
        assert_eq!(s.yours.rules.len(), 1);
        let key = rule_key(s.mods.get(ua).unwrap());
        assert_eq!(s.yours.rules.pairs()[0].0, key);
        assert!(
            s.apply(&Action::UserRuleAdd {
                first: a.clone(),
                then: a.clone()
            })
            .is_err()
        );
        s.apply(&Action::UserRuleRemove {
            first: a.clone(),
            then: b.clone(),
        })
        .unwrap();
        assert!(s.yours.rules.is_empty());
        assert!(
            s.apply(&Action::UserRuleRemove { first: a, then: b })
                .is_err()
        );
    }

    #[test]
    fn sort_follows_your_rule() {
        let mut s = App::demo();
        let (a, b, ua, ub) = two(&s);
        s.apply(&Action::UserRuleAdd { first: b, then: a }).unwrap();
        s.apply(&Action::Sort).unwrap();
        s.apply(&Action::SortApply).unwrap();
        let at = |u| s.mods.place(u).unwrap().1;
        assert!(at(ub) < at(ua));
    }

    #[test]
    fn picking_makes_the_rule_from_the_next_click_and_escape_cancels() {
        let mut s = App::demo();
        let (_, _, ua, ub) = two(&s);
        assert!(s.apply(&Action::UserRulePick { how: None }).is_err());
        s.selected = Some(ua);
        s.apply(&Action::UserRulePick {
            how: Some(Pick::After),
        })
        .unwrap();
        assert!(picked(&mut s, ua), "a click on itself waits on");
        assert!(s.yours.picking.is_some());
        assert!(picked(&mut s, ub));
        assert!(s.yours.picking.is_none());
        let key = |u: u32| rule_key(s.mods.get(u).unwrap());
        assert_eq!(s.yours.rules.pairs(), [(key(ub), key(ua))]);
        assert!(!picked(&mut s, ub), "nothing waits: the click selects");

        s.apply(&Action::UserRulePick {
            how: Some(Pick::Before),
        })
        .unwrap();
        s.apply(&Action::UserRulePick { how: None }).unwrap();
        assert!(s.yours.picking.is_none());
    }

    #[test]
    fn rules_are_kept_in_rimhub_s_file_starting_from_rimstack_s() {
        let tmp = tempfile::tempdir().unwrap();
        let (own, theirs) = (
            tmp.path().join("RimHub/rules.json"),
            tmp.path().join("RimStack/rules.json"),
        );
        let mut kept = UserRules::default();
        kept.add("gone.mod", "other.mod");
        kept.write(&theirs).unwrap();

        let mut s = App::demo();
        s.yours = Yours::load(own.clone(), Some(&theirs));
        assert!(s.yours.from_rimstack);
        assert_eq!(s.yours.rules.len(), 1);
        // A rule naming mods that aren't installed is removed by its keys.
        s.apply(&Action::UserRuleRemove {
            first: "gone.mod".into(),
            then: "other.mod".into(),
        })
        .unwrap();
        let (a, b, _, _) = two(&s);
        s.apply(&Action::UserRuleAdd { first: a, then: b }).unwrap();
        assert!(!s.yours.from_rimstack);
        assert_eq!(UserRules::read(&own), s.yours.rules);
        assert_eq!(
            UserRules::read(&theirs),
            kept,
            "RimStack's file is never written"
        );
        let back = Yours::load(own, Some(&theirs));
        assert!(!back.from_rimstack);
        assert_eq!(back.rules.len(), 1);
    }
}
