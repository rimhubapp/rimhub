//! Unsubscribing from Steam Workshop mods, one (Details' Unsubscribe) or many (a selection),
//! as RimStack does it: `Action::Unsubscribe { mods }` keeps the Workshop mods among those
//! named and says why it leaves out the rest, asks first (the shared confirmation, which a
//! player can tell not to ask again), then hides the mods from both lists at once, takes any
//! active ones out of the load order as one undo step, and queues the unsubscription on
//! Downloads (`downloads::unsubscribing`), where Steam is asked off the window's thread.
//!
//! Steam often leaves an unsubscribed item's folder until it next tidies up, and the library
//! would read the mod back meanwhile. So after a few seconds' grace, the folders of the items
//! Steam *confirmed* are moved to the Recycle Bin by [`tidy`] (never deleted outright), and only
//! a real folder directly inside the game's Workshop content folder, named by that item's id.

use crate::language::tr;
use rimstack_core::base::translate::named;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rimstack_core::rimworld::paths::Source;

use crate::app::{Action, App};
use crate::model::Side;

/// What moves a folder to the bin: the system's Recycle Bin, or a stand-in in tests.
pub type Bin = fn(&Path) -> Result<(), trash::Error>;

/// The confirmation's setting: in `Prefs::dont_ask` when the player said not to ask again.
pub const SETTING: &str = "unsubscribe";

/// A Workshop mod to unsubscribe from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub uid: u32,
    pub name: String,
    pub workshop: String,
}

/// The mods the confirmation is asking about.
#[derive(Default)]
pub struct Unsubscribe {
    asked: Vec<Target>,
}

impl Unsubscribe {
    pub fn asked(&self) -> &[Target] {
        &self.asked
    }
}

/// A made-up Workshop mod's made-up item id: the same every run.
pub fn made_up_id(uid: u32) -> String {
    (2_100_000_000u64 + u64::from(uid)).to_string()
}

/// The Workshop item `uid` is installed from: an installed mod's Workshop folder name (Steam
/// names it by the item's id), or a made-up Workshop mod's made-up id. `None` for any other mod.
pub fn workshop_id(s: &App, uid: u32) -> Option<String> {
    let m = s.mods.get(uid)?;
    match &s.game {
        Some(game) => {
            let installed = game.library.get(m.installed?)?;
            let id = &installed.folder;
            (installed.source == Source::Workshop
                && !id.is_empty()
                && id.bytes().all(|b| b.is_ascii_digit()))
            .then(|| id.clone())
        }
        None => m.workshop.then(|| made_up_id(uid)),
    }
}

/// The mod installed from Workshop item `workshop`, if it's still in the lists.
pub fn installed_from(s: &App, workshop: &str) -> Option<u32> {
    Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter().copied())
        .find(|&uid| workshop_id(s, uid).as_deref() == Some(workshop))
}

/// Whether Details offers Unsubscribe for `uid`.
pub fn available(s: &App, uid: u32) -> bool {
    !s.mods.is_hidden(uid)
        && workshop_id(s, uid).is_some_and(|id| !crate::downloads::is_unsubscribing(s, &id))
}

/// Unsubscribing reaches Steam: only a person at the window does it for an installed game.
fn reachable(s: &App) -> Result<(), String> {
    if s.game.is_some() && (s.waker.is_none() || rune::is_headless()) {
        return Err(
            tr("Unsubscribing runs only in the window: headless runs never reach Steam").into(),
        );
    }
    Ok(())
}

/// The Workshop mods among `mods`, and a sentence for each one left out.
fn resolve(s: &App, mods: &[String]) -> (Vec<Target>, Vec<String>) {
    let mut targets = Vec::new();
    let mut refused = Vec::new();
    let mut seen = HashSet::new();
    for name in mods {
        let Some(uid) = s.find(name) else {
            refused.push(crate::tr!("No mod is named {}.", format!("{:?}", name)));
            continue;
        };
        if !seen.insert(uid) {
            continue;
        }
        let shown = s.mods.get(uid).map_or(name.as_str(), |m| m.name.as_str());
        let Some(workshop) = workshop_id(s, uid) else {
            refused.push(crate::tr!(
                "{} isn't from the Steam Workshop, so there's nothing to unsubscribe from.",
                shown
            ));
            continue;
        };
        if s.mods.is_hidden(uid) || crate::downloads::is_unsubscribing(s, &workshop) {
            refused.push(crate::tr!("{} is already being unsubscribed.", shown));
            continue;
        }
        targets.push(Target {
            uid,
            name: shown.to_owned(),
            workshop,
        });
    }
    (targets, refused)
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::Unsubscribe { mods } => ask(s, mods),
        Action::UnsubscribeConfirm => {
            let targets = std::mem::take(&mut s.unsubscribe.asked);
            if targets.is_empty() {
                return Err(tr("Choose the Workshop mods to unsubscribe from first.").into());
            }
            // Asked before something changed: only those still there and not yet going.
            let names: Vec<String> = targets.iter().map(|t| format!("#{}", t.uid)).collect();
            let (now, _) = resolve(s, &names);
            let targets: Vec<Target> = targets.into_iter().filter(|t| now.contains(t)).collect();
            if targets.is_empty() {
                return Err(tr("Those mods are no longer there to unsubscribe from.").into());
            }
            start(s, targets)
        }
        Action::UnsubscribeCancel => {
            s.unsubscribe.asked.clear();
            Ok(tr("Kept your Workshop subscriptions.").into())
        }
        _ => unreachable!("only unsubscribe actions reach here"),
    }
}

fn ask(s: &mut App, mods: &[String]) -> Result<String, String> {
    if mods.is_empty() {
        return Err(tr("Choose the Workshop mods to unsubscribe from.").into());
    }
    reachable(s)?;
    let (targets, refused) = resolve(s, mods);
    if targets.is_empty() {
        return Err(refused.join(" "));
    }
    let left_out = match refused.is_empty() {
        true => String::new(),
        false => format!(" {}", refused.join(" ")),
    };
    if crate::confirm::skipped(s, SETTING) {
        return Ok(format!("{}{left_out}", start(s, targets)?));
    }
    let active = targets
        .iter()
        .filter(|t| {
            s.mods
                .place(t.uid)
                .is_some_and(|(side, _)| side == Side::Active)
        })
        .count();
    let title = match targets.as_slice() {
        [one] => crate::tr!("Unsubscribe from {}", one.name),
        many => crate::tr!("Unsubscribe from {} mods", many.len()),
    };
    let mut lines = vec![
        tr(
            "Steam must be running. It unsubscribes, and any folder Steam leaves behind is \
             moved to the Recycle Bin.",
        )
        .to_owned(),
    ];
    if active > 0 {
        lines.push(crate::tr_n!(
            active,
            "{} of them is in the load order and leaves it (Undo puts it back).",
            "{} of them are in the load order and leave it (Undo puts them back)."
        ));
    }
    let shown: Vec<&str> = targets.iter().take(8).map(|t| t.name.as_str()).collect();
    let more = targets.len().saturating_sub(shown.len());
    lines.push(match more {
        0 => shown.join(", "),
        n => format!("{} {}", shown.join(", "), crate::tr!("and {} more", n)),
    });
    let n = targets.len();
    s.unsubscribe.asked = targets;
    s.confirm = Some(crate::confirm::Ask {
        setting: Some(SETTING),
        title,
        lines,
        go_label: named("Unsubscribe"),
        danger: true,
        go: Action::UnsubscribeConfirm,
        cancel: Action::UnsubscribeCancel,
        dont_ask: false,
    });
    Ok(crate::tr_n!(
        n,
        "Confirm unsubscribing from {} mod.{}",
        "Confirm unsubscribing from {} mods.{}",
        left_out
    ))
}

/// Hides the mods at once, takes the active ones out of the load order as one undo step, and
/// queues them on Downloads.
fn start(s: &mut App, targets: Vec<Target>) -> Result<String, String> {
    reachable(s)?;
    let uids: Vec<u32> = targets.iter().map(|t| t.uid).collect();
    if s.mods.deactivate_many(&uids) {
        s.sort = None;
        s.dep_prompt = None;
    }
    s.mods.hide(&uids);
    crate::selection::tidy(s);
    if s.selected.is_some_and(|u| s.mods.is_hidden(u)) {
        s.selected = s.mods.list(Side::Active).first().copied();
    }
    let items: Vec<(u32, String, String, String)> = targets
        .iter()
        .map(|t| {
            let package = s.mods.get(t.uid).map(|m| m.id.clone()).unwrap_or_default();
            (t.uid, t.workshop.clone(), t.name.clone(), package)
        })
        .collect();
    let n = items.len();
    crate::downloads::queue_unsubscribe(s, &items);
    // Headless, made-up mods are unsubscribed in place: say how it ended.
    if !s.downloads.is_busy() && !s.notice.is_empty() && s.waker.is_none() {
        return Ok(std::mem::take(&mut s.notice));
    }
    Ok(crate::tr_n!(
        n,
        "Unsubscribing from {} mod: see Downloads",
        "Unsubscribing from {} mods: see Downloads"
    ))
}

/// Gives Steam `grace` to remove the folders of the items it confirmed (`ids`), then moves
/// what's left of each to the bin. Blocks: call it off the window's thread. Says, per id, how
/// its folder went, or why it's still there.
pub fn tidy(
    workshop: &Path,
    ids: &[String],
    grace: Duration,
    bin: Bin,
) -> Vec<(String, Result<String, String>)> {
    let there = |id: &String| std::fs::symlink_metadata(workshop.join(id)).is_ok();
    let deadline = Instant::now() + grace;
    while ids.iter().any(there) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250).min(grace));
    }
    ids.iter()
        .map(|id| {
            if !there(id) {
                return (
                    id.clone(),
                    Ok(tr("Unsubscribed; Steam removed its folder").into()),
                );
            }
            let said = match leftover(workshop, id) {
                None => Err(
                    "Unsubscribed, but its folder was kept: it isn't a plain folder in the \
                     Workshop folder"
                        .into(),
                ),
                Some(path) => match bin(&path) {
                    Ok(()) => {
                        Ok(tr("Unsubscribed; the folder Steam left is in the Recycle Bin").into())
                    }
                    Err(e) => Err(format!(
                        "Unsubscribed, but the folder Steam left couldn't be moved to the \
                         Recycle Bin: {e}"
                    )),
                },
            };
            (id.clone(), said)
        })
        .collect()
}

/// The folder Steam left for item `id`, canonical, when it's a real folder (no link or
/// junction) directly inside the Workshop content folder and named by the id.
fn leftover(workshop: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) || !workshop.is_absolute() {
        return None;
    }
    let path = workshop.join(id);
    if !crate::copy_removal::plain_dir(&path) {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    let root = workshop.canonicalize().ok()?;
    (canonical.parent() == Some(root.as_path())
        && canonical.file_name().is_some_and(|name| name == id))
    .then_some(canonical)
}

/// The `unsubscribe-queue` scene: made-up Workshop mods unsubscribed, one refused by Steam, and
/// two rows held mid-way, as a snapshot catches them.
pub fn scene(s: &mut App) {
    let workshop: Vec<u32> = s
        .mods
        .list(Side::Inactive)
        .iter()
        .copied()
        .filter(|&u| workshop_id(s, u).is_some())
        .collect();
    // Item ids ending in 13 are the ones the made-up Steam refuses.
    let refused = workshop
        .iter()
        .copied()
        .find(|&u| made_up_id(u).ends_with("13"));
    let mut names: Vec<String> = workshop
        .iter()
        .filter(|&&u| Some(u) != refused)
        .take(4)
        .map(|u| format!("#{u}"))
        .collect();
    names.extend(refused.map(|u| format!("#{u}")));
    s.settings.prefs.dont_ask.insert(SETTING.into());
    let _ = s.apply(&Action::Unsubscribe { mods: names });
    s.settings.prefs.dont_ask.remove(SETTING);
    let _ = s.apply(&Action::Screen {
        screen: crate::layout::Screen::Downloads,
    });
    crate::downloads::hold_unsubscribing(s);
}

#[cfg(test)]
mod tests;
