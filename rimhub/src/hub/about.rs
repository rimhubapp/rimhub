//! About.xml changes, found locally: after each library scan every installed mod is compared with
//! a small fingerprint kept from the scan before, and a difference becomes one item written as
//! sentences. No network; works for a mod from any origin. The first scan only records
//! fingerprints, and a mod seen for the first time makes no item.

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

/// What the hub remembers of one mod's About.xml between scans.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
    /// The paragraphs themselves: not kept, only used while diffing.
    #[serde(skip)]
    pub text: Vec<String>,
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

impl Fingerprint {
    pub fn of(folder: &str, about: &About) -> Fingerprint {
        let text: Vec<String> = about
            .description
            .as_deref()
            .unwrap_or_default()
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|l| !l.is_empty())
            .take(MOST_PARAGRAPHS)
            .collect();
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
            text,
        }
    }

    /// Of the whole fingerprint: an item's id ends with it.
    fn hash(&self) -> u64 {
        fnv(&serde_json::to_vec(self).unwrap_or_default())
    }
}

/// One thing that differs.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Version(String, String),
    Supports(String),
    Drops(String),
    Requires(String),
    After(String),
    Before(String),
    Incompatible(String),
    Description,
    Renamed(String),
    NewId(String),
}

impl Change {
    /// One sentence; `name` shows a package id as the mod's name where it's known.
    pub fn said(&self, name: &dyn Fn(&str) -> String) -> String {
        match self {
            Change::Version(old, new) if old.is_empty() => tr!("Version {}", new),
            Change::Version(old, new) if new.is_empty() => tr!("Version {} removed", old),
            Change::Version(old, new) => tr!("Version {} → {}", old, new),
            Change::Supports(v) => tr!("Now supports {}", v),
            Change::Drops(v) => tr!("No longer lists {}", v),
            Change::Requires(id) => tr!("Now requires {}", name(id)),
            Change::After(id) => tr!("Now loads after {}", name(id)),
            Change::Before(id) => tr!("Now loads before {}", name(id)),
            Change::Incompatible(id) => tr!("Now incompatible with {}", name(id)),
            Change::Description => tr("Description changed").to_string(),
            Change::Renamed(old) => tr!("Renamed from {}", old),
            Change::NewId(old) => tr!("New package id (was {})", old),
        }
    }

    /// Worth a "Show in list": it changes how the mod sorts or what it needs.
    pub fn matters(&self) -> bool {
        !matches!(
            self,
            Change::Version(..) | Change::Description | Change::Renamed(_)
        )
    }
}

fn added(old: &[String], new: &[String]) -> Vec<String> {
    new.iter().filter(|n| !old.contains(n)).cloned().collect()
}

/// What changed between two scans of one mod, in a steady order.
pub fn diff(old: &Fingerprint, new: &Fingerprint) -> Vec<Change> {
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
    changes.extend(
        added(&old.requires, &new.requires)
            .into_iter()
            .map(Change::Requires),
    );
    changes.extend(added(&old.after, &new.after).into_iter().map(Change::After));
    changes.extend(
        added(&old.before, &new.before)
            .into_iter()
            .map(Change::Before),
    );
    changes.extend(
        added(&old.incompatible, &new.incompatible)
            .into_iter()
            .map(Change::Incompatible),
    );
    if old.desc != new.desc {
        changes.push(Change::Description);
    }
    changes
}

/// The paragraphs of the new description that weren't in the old one, cut to the bound.
fn changed_paragraphs(old: &Fingerprint, new: &Fingerprint) -> String {
    let mut out = String::new();
    for (hash, text) in new.paragraphs.iter().zip(&new.text) {
        if old.paragraphs.contains(hash) {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(text);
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
/// the folder of one that is gone: its package id changed.
pub fn scan(
    old: &BTreeMap<String, Fingerprint>,
    mods: &[(String, &About)],
    now: u64,
) -> (BTreeMap<String, Fingerprint>, Vec<Item>) {
    let mut mods: Vec<&(String, &About)> = mods.iter().collect();
    // Twins keep the same one from scan to scan.
    mods.sort_by(|a, b| a.0.cmp(&b.0));
    let mut fresh: BTreeMap<String, Fingerprint> = BTreeMap::new();
    for (folder, about) in mods {
        let key = fold(&about.package_id);
        if !key.is_empty() {
            fresh
                .entry(key)
                .or_insert_with(|| Fingerprint::of(folder, about));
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
        let mut changes = Vec::new();
        let mut before = None;
        if let Some(was) = old.get(key) {
            before = Some(was);
        } else if let Some((was_key, was)) = old
            .iter()
            .find(|(k, f)| f.folder == new.folder && !fresh.contains_key(*k))
        {
            changes.push(Change::NewId(was_key.clone()));
            before = Some(was);
        }
        let Some(was) = before else { continue };
        changes.extend(diff(was, new));
        if changes.is_empty() {
            continue;
        }
        let sentences: Vec<String> = changes.iter().map(|c| c.said(&name)).collect();
        let mut body: Vec<String> = sentences[1..].to_vec();
        if changes.contains(&Change::Description) {
            let text = changed_paragraphs(was, new);
            if !text.is_empty() {
                body.push(text);
            }
        }
        let mut acts = vec![Act::ShowDetails];
        if changes.iter().any(Change::matters) {
            acts.insert(0, Act::ShowInList);
        }
        items.push(Item {
            id: format!("about:{key}:{:016x}", new.hash()),
            source: Source::About,
            mod_key: Some(key.clone()),
            time: now,
            title: sentences[0].clone(),
            body: body.join("\n"),
            link: None,
            state: State::Installed,
            acts,
        });
    }
    (fresh, items)
}
