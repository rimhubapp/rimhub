//! About.xml changes, found locally: after each library scan every installed mod is compared with
//! a small fingerprint kept from the scan before, and a difference becomes one item. The item
//! keeps the changes as data (`Change`), and they are written as sentences when shown. No
//! network; works for a mod from any origin. The first scan only records fingerprints, and a mod
//! seen for the first time makes no item.

use std::collections::{BTreeMap, BTreeSet};

use rimstack_core::rimworld::about::{About, Versioned};
use rimstack_core::rimworld::id::fold;
use serde::{Deserialize, Serialize};

use super::{Act, Item, Source, State};
use crate::language::tr;
use crate::tr;

/// The most of a changed description an item carries.
pub const DESCRIPTION_BYTES: usize = 2048;
/// Paragraph hashes kept per mod, so a very long description can't make the file large.
const MOST_PARAGRAPHS: usize = 64;

/// What the hub remembers of one mod's About.xml between scans. Never holds the description
/// itself, only hashes of it, so the file stays small and nothing large stays in memory.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    /// Its folder's name: how a changed package id is told from a new mod.
    pub folder: String,
    pub name: String,
    pub version: String,
    pub supported: Vec<String>,
    pub requires: Vec<String>,
    pub after: Vec<String>,
    pub before: Vec<String>,
    pub incompatible: Vec<String>,
    /// Of the whole description, and of each of its paragraphs (to find the ones that changed).
    pub desc: u64,
    pub paragraphs: Vec<u32>,
}

/// FNV-1a: written out here because the hashes are kept on disk and must not change with the
/// standard library.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn flat(lists: &[&Versioned], plain: &[&Vec<String>]) -> Vec<String> {
    let mut all = BTreeSet::new();
    for versioned in lists {
        for id in versioned
            .base
            .iter()
            .chain(versioned.by_version.values().flatten())
        {
            all.insert(fold(id));
        }
    }
    for list in plain {
        all.extend(list.iter().map(|id| fold(id)));
    }
    all.remove("");
    all.into_iter().collect()
}

/// The description's non-empty lines, whitespace collapsed.
fn paragraphs(about: &About) -> Vec<String> {
    about
        .description
        .as_deref()
        .unwrap_or_default()
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .take(MOST_PARAGRAPHS)
        .collect()
}

impl Fingerprint {
    pub fn of(folder: &str, about: &About) -> Fingerprint {
        let text = paragraphs(about);
        let supported: BTreeSet<String> = about
            .supported_versions
            .iter()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect();
        Fingerprint {
            folder: folder.to_string(),
            name: about.name.clone().unwrap_or_default().trim().to_string(),
            version: about
                .mod_version
                .clone()
                .unwrap_or_default()
                .trim()
                .to_string(),
            supported: supported.into_iter().collect(),
            requires: flat(&[&about.dependencies], &[]),
            after: flat(&[&about.load_after], &[&about.force_load_after]),
            before: flat(&[&about.load_before], &[&about.force_load_before]),
            incompatible: flat(&[&about.incompatible_with], &[]),
            desc: fnv(text.join("\n").as_bytes()),
            paragraphs: text.iter().map(|p| fnv(p.as_bytes()) as u32).collect(),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

/// One thing that differs. Kept as data, not as a sentence, so an item reads in whatever
/// language is on screen when it is shown. A mod named in a change carries its id and the name
/// it had when the change was found (the same as the id when the mod wasn't known).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Version(String, String),
    Supports(String),
    Drops(String),
    Requires(String, String),
    After(String, String),
    Before(String, String),
    Incompatible(String, String),
    Description,
    Renamed(String),
    NewId(String),
    /// "You updated <mod>": the player's own update, said when shown.
    YouUpdated(String),
}

impl Change {
    /// One sentence, in the language on screen.
    pub fn said(&self) -> String {
        match self {
            Change::Version(old, new) if old.is_empty() => tr!("Version {}", new),
            Change::Version(old, new) if new.is_empty() => tr!("Version {} removed", old),
            Change::Version(old, new) => tr!("Version {} → {}", old, new),
            Change::Supports(v) => tr!("Now supports {}", v),
            Change::Drops(v) => tr!("No longer lists {}", v),
            Change::Requires(_, name) => tr!("Now requires {}", name),
            Change::After(_, name) => tr!("Now loads after {}", name),
            Change::Before(_, name) => tr!("Now loads before {}", name),
            Change::Incompatible(_, name) => tr!("Now incompatible with {}", name),
            Change::Description => tr("Description changed").to_string(),
            Change::Renamed(old) => tr!("Renamed from {}", old),
            Change::NewId(old) => tr!("New package id (was {})", old),
            Change::YouUpdated(name) => tr!("You updated {}", name),
        }
    }

    /// Worth a "Show in list": it changes how the mod sorts or what it needs.
    pub fn matters(&self) -> bool {
        !matches!(
            self,
            Change::Version(..) | Change::Description | Change::Renamed(_) | Change::YouUpdated(_)
        )
    }
}

fn added(old: &[String], new: &[String]) -> Vec<String> {
    new.iter().filter(|n| !old.contains(n)).cloned().collect()
}

/// What changed between two scans of one mod, in a steady order. `name` shows a package id as
/// the mod's name where it's known.
pub fn diff(old: &Fingerprint, new: &Fingerprint, name: &dyn Fn(&str) -> String) -> Vec<Change> {
    let named = |ids: Vec<String>, make: fn(String, String) -> Change| -> Vec<Change> {
        ids.into_iter()
            .map(|id| {
                let shown = name(&id);
                make(id, shown)
            })
            .collect()
    };
    let mut changes = Vec::new();
    if old.name != new.name && !old.name.is_empty() {
        changes.push(Change::Renamed(old.name.clone()));
    }
    if old.version != new.version {
        changes.push(Change::Version(old.version.clone(), new.version.clone()));
    }
    changes.extend(
        added(&old.supported, &new.supported)
            .into_iter()
            .map(Change::Supports),
    );
    changes.extend(
        added(&new.supported, &old.supported)
            .into_iter()
            .map(Change::Drops),
    );
    changes.extend(named(added(&old.requires, &new.requires), Change::Requires));
    changes.extend(named(added(&old.after, &new.after), Change::After));
    changes.extend(named(added(&old.before, &new.before), Change::Before));
    changes.extend(named(
        added(&old.incompatible, &new.incompatible),
        Change::Incompatible,
    ));
    if old.desc != new.desc {
        changes.push(Change::Description);
    }
    changes
}

/// The paragraphs of the new description that weren't in the old one, cut to the bound.
fn changed_paragraphs(old: &Fingerprint, about: &About) -> String {
    let mut out = String::new();
    for text in paragraphs(about) {
        if old.paragraphs.contains(&(fnv(text.as_bytes()) as u32)) {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&text);
        if out.len() > DESCRIPTION_BYTES {
            let mut end = DESCRIPTION_BYTES;
            while !out.is_char_boundary(end) {
                end -= 1;
            }
            out.truncate(end);
            out.push('…');
            break;
        }
    }
    out
}

/// The new fingerprints of `mods` (folder name and About), keyed by folded package id, and one
/// item for each mod that differs from `old`. A mod `old` doesn't know makes none, unless it's
/// the folder of one that is gone: its package id changed. A folder in `unreadable` (an
/// About.xml that wouldn't parse, say mid-update) keeps the fingerprint it had, so the update
/// shows up once it can be read.
pub fn scan(
    old: &BTreeMap<String, Fingerprint>,
    mods: &[(String, &About)],
    unreadable: &[String],
    now: u64,
) -> (BTreeMap<String, Fingerprint>, Vec<Item>) {
    let mut mods: Vec<&(String, &About)> = mods.iter().collect();
    // Twins keep the same one from scan to scan.
    mods.sort_by(|a, b| a.0.cmp(&b.0));
    let mut fresh: BTreeMap<String, Fingerprint> = BTreeMap::new();
    let mut abouts: BTreeMap<String, &About> = BTreeMap::new();
    for (folder, about) in mods {
        let key = fold(&about.package_id);
        if !key.is_empty() && !fresh.contains_key(&key) {
            fresh.insert(key.clone(), Fingerprint::of(folder, about));
            abouts.insert(key, about);
        }
    }
    let mut carried = BTreeSet::new();
    for (key, was) in old {
        if !fresh.contains_key(key) && unreadable.contains(&was.folder) {
            fresh.insert(key.clone(), was.clone());
            carried.insert(key.clone());
        }
    }
    let name = |id: &str| {
        fresh
            .get(id)
            .filter(|f| !f.name.is_empty())
            .map_or_else(|| id.to_string(), |f| f.name.clone())
    };
    let mut items = Vec::new();
    for (key, new) in &fresh {
        if carried.contains(key) {
            continue;
        }
        let mut changes = Vec::new();
        let before = if let Some(was) = old.get(key) {
            Some(was)
        } else if let Some((was_key, was)) = old
            .iter()
            .find(|(k, f)| f.folder == new.folder && !fresh.contains_key(*k))
        {
            changes.push(Change::NewId(was_key.clone()));
            Some(was)
        } else {
            None
        };
        let Some(was) = before else { continue };
        changes.extend(diff(was, new, &name));
        if changes.is_empty() {
            continue;
        }
        let body = if changes.contains(&Change::Description) {
            changed_paragraphs(was, abouts[key])
        } else {
            String::new()
        };
        let mut acts = vec![Act::ShowDetails];
        if changes.iter().any(Change::matters) {
            acts.insert(0, Act::ShowInList);
        }
        // Old, new and when: the same change seen again later (A to B to A to B) is its own item.
        let mut both = was.bytes();
        both.extend(new.bytes());
        both.extend(now.to_le_bytes());
        items.push(Item {
            id: format!("about:{key}:{:016x}", fnv(&both)),
            source: Source::About,
            mod_key: Some(key.clone()),
            time: now,
            added: now,
            title: String::new(),
            body,
            link: None,
            state: State::Installed,
            acts,
            changes,
            git: None,
        });
    }
    (fresh, items)
}
