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
//!
//! **Broken rules.** A rule of yours whose two mods are both active but the wrong way round is
//! an Issue (`your_order`, on the mod that should load later), fixed one at a time by
//! `user_rule_fix` or all at once by Sort, as RimStack lists a broken rule under "In the wrong
//! order" with Sort as its fix.
//!
//! **RimSort's rules.** RimSort keeps a player's own rules in `<data>/RimSort/dbs/userRules.json`,
//! in the community rules' format. `user_rules_import` adds them to yours, as RimStack's
//! Settings does; the file is read off the window's thread.

use crate::language::tr;
use crate::{tr, tr_n};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rimstack_core::mods::userrules::UserRules;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::model::{Mods, Problem, Side, rule_key};

/// RimSort's rules as `(first, then)` pairs, or why they couldn't be read.
type Imported = Result<Vec<(String, String)>, String>;

/// Where RimSort's own rules come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RimSortRules {
    /// RimSort's `userRules.json`, found when RimHub started.
    File(PathBuf),
    /// Made-up rules about the made-up mods, in the file's format: no disk.
    MadeUp(String),
}

/// RimSort's rules file, beside RimHub's data folder (where RimStack finds it beside its own).
pub fn rimsort_file() -> Option<PathBuf> {
    let (own, _) = crate::lists::default_dirs();
    let data = own?.parent()?.parent()?.to_path_buf();
    Some(data.join("RimSort").join("dbs").join("userRules.json"))
}

/// Made-up RimSort rules for the made-up mods: one the load order already keeps, and one it
/// breaks.
pub fn made_up_rimsort(mods: &Mods) -> String {
    let active = mods.list(Side::Active);
    let key = |at: usize| {
        active
            .get(at)
            .and_then(|&u| mods.get(u))
            .map(rule_key)
            .unwrap_or_default()
    };
    // `a` loads after `b`: kept for (1, 0), broken for (11, 12).
    let after = |a: usize, b: usize| (key(a), serde_json::json!({ "loadAfter": { key(b): {} } }));
    let rules: serde_json::Map<String, serde_json::Value> =
        [after(1, 0), after(11, 12)].into_iter().collect();
    serde_json::json!({ "timestamp": 1_760_000_000, "rules": rules }).to_string()
}

/// Reads RimSort's rules as `(first, then)` pairs. Blocks on the disk for a file.
fn read_rimsort(from: &RimSortRules) -> Imported {
    let text = match from {
        RimSortRules::File(path) => std::fs::read_to_string(path)
            .map_err(|why| tr!("RimSort's rules couldn't be read ({})", why))?,
        RimSortRules::MadeUp(text) => text.clone(),
    };
    let rules = rimstack_core::mods::community::parse(&text)
        .map_err(|why| tr!("RimSort's rules couldn't be read ({})", why))?;
    Ok(rules.pairs())
}

/// A rule of yours the load order breaks: `then` should load after `first`, but is above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken {
    pub first: u32,
    pub then: u32,
}

/// Your rules whose mods are both active and the wrong way round, in the order you made them.
pub fn broken(s: &App) -> Vec<Broken> {
    if s.yours.rules.is_empty() {
        return Vec::new();
    }
    let mut at: HashMap<String, (usize, u32)> = HashMap::new();
    for (place, &uid) in s.mods.list(Side::Active).iter().enumerate() {
        if let Some(m) = s.mods.get(uid) {
            at.entry(rule_key(m)).or_insert((place, uid));
        }
    }
    s.yours
        .rules
        .pairs()
        .iter()
        .filter_map(|(first, then)| {
            let (&(a, first), &(b, then)) = (at.get(first)?, at.get(then)?);
            (a > b).then_some(Broken { first, then })
        })
        .collect()
}

/// Your broken rules as Issues, each on the mod that should load later.
pub fn problems(s: &App) -> Vec<Problem> {
    let name = |u: u32| s.mods.get(u).map_or("", |m| m.name.as_str());
    let official = |uid| s.mods.get(uid).is_some_and(crate::model::is_official);
    broken(s)
        .into_iter()
        .filter(|b| !official(b.first) && !official(b.then))
        .map(|b| Problem {
            kind: "your_order",
            uid: b.then,
            text: crate::tr!(
                "{} should load after {} (your rule)",
                name(b.then),
                name(b.first)
            ),
        })
        .collect()
}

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
    /// RimSort's own rules, when there are some to import.
    pub rimsort: Option<RimSortRules>,
    /// RimSort's rules being read.
    importing: Option<Receiver<Imported>>,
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
                    let _ = said.send(why.to_string());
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
                .map_err(|why| tr!("Your load rules weren't kept: {}", why)),
        }
    }

    /// A failed background write, said once.
    pub fn poll(&mut self) -> Option<String> {
        let (_, heard) = self.writer.as_ref()?;
        heard
            .try_recv()
            .ok()
            .map(|why| tr!("Your load rules weren't kept: {}", why))
    }

    pub fn is_importing(&self) -> bool {
        self.importing.is_some()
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
                None => Err(tr!("no mod is named {}", format!("{given:?}"))),
            };
            let ((a, a_name), (b, b_name)) = (resolve(first)?, resolve(then)?);
            s.yours.picking = None;
            if adding {
                if a == b {
                    return Err(tr("A mod can't load before itself").into());
                }
                if !s.yours.rules.add(&a, &b) {
                    return Err(tr!("You already have {} load before {}", a_name, b_name));
                }
            } else if !s.yours.rules.remove(&a, &b) {
                return Err(tr!(
                    "There's no rule of yours loading {} before {}",
                    a_name,
                    b_name
                ));
            }
            s.yours.changed()?;
            Ok(match adding {
                true => tr!(
                    "Your rule: {} loads before {}. Sort follows it",
                    a_name,
                    b_name
                ),
                false => tr!("Removed your rule: {} before {}", a_name, b_name),
            })
        }
        Action::UserRulePick { how } => {
            let Some(how) = how else {
                return match s.yours.picking.take() {
                    Some(_) => Ok(tr("No new rule").into()),
                    None => Err(tr("No rule is waiting for a mod").into()),
                };
            };
            let uid = s.selected.ok_or_else(|| tr("Select a mod first"))?;
            s.yours.picking = Some((uid, *how));
            let name = s.mods.get(uid).map_or("", |m| m.name.as_str());
            Ok(match how {
                Pick::After => tr!("Click the mod {} should load after (Escape cancels)", name),
                Pick::Before => tr!("Click the mod {} should load before (Escape cancels)", name),
            })
        }
        Action::UserRuleFix { name } => {
            let uid = s
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
            let place = |u: u32| s.mods.place(u).map_or(0, |(_, at)| at);
            // The lowest of the mods it should follow: below that, every such rule holds.
            let after = broken(s)
                .into_iter()
                .filter(|b| b.then == uid)
                .map(|b| b.first)
                .max_by_key(|&u| place(u));
            let me = s.mods.get(uid).map_or("", |m| m.name.as_str()).to_owned();
            let Some(after) = after else {
                return Err(tr!("{} keeps all your rules already", me));
            };
            let other = s.mods.get(after).map_or("", |m| m.name.as_str()).to_owned();
            s.mods.move_after(uid, after);
            s.selected = Some(uid);
            s.palette.reveal = s.mods.reveal(uid);
            Ok(tr!("Moved {} below {}, as your rule says", me, other))
        }
        Action::UserRulesImport => {
            if s.yours.importing.is_some() {
                return Err(tr("Already importing RimSort's rules").into());
            }
            let from = s.yours.rimsort.clone().ok_or_else(|| tr("RimSort's rules weren't found: RimSort keeps them in its dbs folder as userRules.json"))?;
            match &s.waker {
                Some(waker) => {
                    let (tx, rx) = channel();
                    let waker = waker.clone();
                    let locale = s.settings.prefs.language.clone();
                    std::thread::spawn(move || {
                        crate::language::install(locale.as_deref());
                        let _ = tx.send(read_rimsort(&from));
                        waker();
                    });
                    s.yours.importing = Some(rx);
                    Ok(tr("Reading RimSort's rules…").into())
                }
                None => imported(s, read_rimsort(&from)),
            }
        }
        _ => unreachable!("only your rules' actions reach here"),
    }
}

/// RimSort's rules read: the new ones become yours.
fn imported(s: &mut App, read: Imported) -> Result<String, String> {
    let pairs = read?;
    if pairs.is_empty() {
        return Ok(tr("RimSort has no rules of your own").into());
    }
    let added = s.yours.rules.import(&pairs);
    if added > 0 {
        s.yours.changed()?;
        // A sort on show was worked out without them.
        s.sort = None;
    }
    let n = pairs.len();
    Ok(tr_n!(
        n,
        "RimSort's {} rule: {} new, now yours here",
        "RimSort's {} rules: {} new, now yours here",
        added
    ))
}

/// Lands RimSort's rules once read; the sentence for the status bar.
pub fn poll_import(s: &mut App) -> Option<String> {
    let read = s.yours.importing.as_ref()?.try_recv().ok()?;
    s.yours.importing = None;
    Some(imported(s, read).unwrap_or_else(|why| why))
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
        "broken": broken(s).iter().map(|b| serde_json::json!({ "first": b.first, "then": b.then })).collect::<Vec<_>>(),
        "rimsort_rules": match &s.yours.rimsort {
            Some(RimSortRules::File(path)) => serde_json::json!(path),
            Some(RimSortRules::MadeUp(_)) => serde_json::json!("made up"),
            None => serde_json::Value::Null,
        },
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
        s.apply(&Action::SortPreview).unwrap();
        s.apply(&Action::SortApply).unwrap();
        let at = |u| s.mods.place(u).unwrap().1;
        assert!(at(ub) < at(ua));
    }

    fn your_issues(s: &App) -> Vec<Problem> {
        s.issues()
            .0
            .into_iter()
            .filter(|p| p.kind == "your_order")
            .collect()
    }

    #[test]
    fn a_broken_rule_of_yours_is_an_issue_that_move_fixes_and_undo_brings_back() {
        let mut s = App::demo();
        let (a, b, ua, ub) = two(&s);
        assert!(your_issues(&s).is_empty());
        // `a` is above `b`: a rule that `b` loads first is broken; the opposite one isn't.
        s.apply(&Action::UserRuleAdd {
            first: a.clone(),
            then: b.clone(),
        })
        .unwrap();
        assert!(your_issues(&s).is_empty(), "a kept rule is no issue");
        s.apply(&Action::UserRuleAdd {
            first: b.clone(),
            then: a.clone(),
        })
        .unwrap();
        let found = your_issues(&s);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].uid, ua, "on the mod that should load later");
        assert!(found[0].text.contains("your rule"), "{}", found[0].text);
        assert_eq!(
            broken(&s),
            [Broken {
                first: ub,
                then: ua
            }]
        );

        // Nothing to fix on the other mod.
        assert!(s.apply(&Action::UserRuleFix { name: b.clone() }).is_err());
        s.apply(&Action::UserRuleFix { name: a.clone() }).unwrap();
        let at = |s: &App, u| s.mods.place(u).unwrap().1;
        assert_eq!(at(&s, ua), at(&s, ub) + 1, "right below the mod it follows");
        assert!(your_issues(&s).is_empty());
        assert_eq!(s.selected, Some(ua));
        s.apply(&Action::Undo).unwrap();
        assert_eq!(your_issues(&s).len(), 1);
        // Sort fixes it too.
        s.apply(&Action::SortPreview).unwrap();
        s.apply(&Action::SortApply).unwrap();
        assert!(your_issues(&s).is_empty());
    }

    #[test]
    fn a_rule_naming_an_inactive_mod_is_no_issue() {
        let mut s = App::demo();
        let (a, _, _, _) = two(&s);
        let inactive = format!("#{}", s.mods.list(Side::Inactive)[0]);
        s.apply(&Action::UserRuleAdd {
            first: inactive,
            then: a,
        })
        .unwrap();
        assert!(your_issues(&s).is_empty());
    }

    #[test]
    fn rimsort_s_rules_are_imported_once_and_their_broken_one_shows() {
        let mut s = App::demo();
        s.apply(&Action::UserRulesImport).unwrap();
        assert!(s.notice.contains("2 rules: 2 new"), "{}", s.notice);
        assert_eq!(s.yours.rules.len(), 2);
        let active = s.mods.list(Side::Active).to_vec();
        assert_eq!(
            broken(&s),
            [Broken {
                first: active[12],
                then: active[11]
            }]
        );
        s.apply(&Action::UserRulesImport).unwrap();
        assert!(s.notice.contains("0 new"), "{}", s.notice);
        assert_eq!(s.yours.rules.len(), 2);

        // Without RimSort's file there's nothing to import.
        s.yours.rimsort = None;
        assert!(s.apply(&Action::UserRulesImport).is_err());
    }

    #[test]
    fn rimsort_s_file_is_read_and_a_broken_one_says_why() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("userRules.json");
        std::fs::write(
            &file,
            r#"{"timestamp": 1, "rules": {"b.mod": {"loadAfter": {"A.Mod": {}}, "loadBefore": {"c.mod": {}}}}}"#,
        )
        .unwrap();
        let own = tmp.path().join("RimHub/rules.json");
        let mut s = App::demo();
        s.yours = Yours::load(own.clone(), None);
        s.yours.rimsort = Some(RimSortRules::File(file.clone()));
        s.apply(&Action::UserRulesImport).unwrap();
        assert_eq!(
            s.yours.rules.pairs(),
            [
                ("a.mod".to_string(), "b.mod".to_string()),
                ("b.mod".to_string(), "c.mod".to_string())
            ]
        );
        assert_eq!(
            UserRules::read(&own),
            s.yours.rules,
            "kept in RimHub's file"
        );

        std::fs::write(&file, "not json").unwrap();
        let why = s.apply(&Action::UserRulesImport).unwrap_err();
        assert!(why.contains("RimSort's rules couldn't be read"), "{why}");
        s.yours.rimsort = Some(RimSortRules::File(tmp.path().join("gone.json")));
        assert!(s.apply(&Action::UserRulesImport).is_err());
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
