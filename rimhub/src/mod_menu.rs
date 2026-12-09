//! The mod menu, the tag headings' menu and what they open: the entries each offers (built here,
//! from state, so a test can read them without a window), the actions behind the new ones, and
//! the Keyboard page's state. The window draws the entries as a pop-up (`ui::menus`).
//!
//! Where a gpui entry needs a capability RimHub doesn't have, it's left out: "Download again with
//! SteamCMD" replaces a Workshop mod's own folder, which RimHub's downloads never write (they
//! only put a copy in the game's Mods folder); the not-installed mods a list can name get no
//! menu because RimHub's lists show only what is installed.
//!
//! Nothing here reads a file on the window's thread: a Git checkout's repository page is read on
//! a thread and landed in `poll`, as the other slow work is.

use std::sync::mpsc::{Receiver, channel};

use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::info::Opening;
use crate::language::tr;
use crate::model::Side;
use crate::{tr, tr_n};

/// What a Copy entry puts on the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Copied {
    Name,
    PackageId,
    /// The mod's Steam Workshop page.
    Link,
}

/// A menu the window should open on its next turn (it has the `Tx` that can).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Mod(u32),
    Tag(Side, u32),
}

#[derive(Default)]
pub struct State {
    pub wanted: Option<Wanted>,
    /// The menu on show (view state): which one, and whether its Mod colour submenu is open.
    pub open: Option<Wanted>,
    pub colours_open: bool,
    /// The Keyboard page is open.
    pub keys_open: bool,
    /// Git repository pages being read: the mod's name and its page.
    reading: Vec<Receiver<(String, Option<String>)>>,
}

/// One line of a menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item(Item),
    Separator,
    /// A small muted name over the group that follows.
    Heading(String),
    /// Entries behind one line that opens them (the mod colours).
    Sub(String, Vec<Entry>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Unique across the whole menu, submenus included; the pop-up keys it as `…-item-<id>`.
    pub id: String,
    pub title: String,
    pub action: Action,
    pub enabled: bool,
    pub checked: bool,
    /// Destructive: drawn in the error colour.
    pub danger: bool,
}

fn item(id: &str, title: impl Into<String>, action: Action) -> Entry {
    Entry::Item(Item {
        id: id.into(),
        title: title.into(),
        action,
        enabled: true,
        checked: false,
        danger: false,
    })
}

fn danger(entry: Entry) -> Entry {
    match entry {
        Entry::Item(i) => Entry::Item(Item { danger: true, ..i }),
        other => other,
    }
}

fn only_if(entry: Entry, enabled: bool) -> Entry {
    match entry {
        Entry::Item(i) => Entry::Item(Item { enabled, ..i }),
        other => other,
    }
}

/// Groups joined by separators; empty groups are dropped.
fn joined(groups: Vec<Vec<Entry>>) -> Vec<Entry> {
    let mut out = Vec::new();
    for group in groups.into_iter().filter(|g| !g.is_empty()) {
        if !out.is_empty() {
            out.push(Entry::Separator);
        }
        out.extend(group);
    }
    out
}

/// A link only a browser should be given: anything else an About.xml names is left alone.
fn web_link(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// The mods a menu on `uid` acts on: the whole selection when `uid` is one of several selected.
pub fn targets(s: &App, uid: u32) -> Vec<u32> {
    let chosen = crate::selection::chosen(s);
    if chosen.contains(&uid) {
        chosen
    } else {
        vec![uid]
    }
}

/// The mod menu for a right-click on `uid`.
pub fn mod_entries(s: &App, uid: u32) -> Vec<Entry> {
    let Some((side, _)) = s.mods.place(uid) else {
        return Vec::new();
    };
    let Some(m) = s.mods.get(uid) else {
        return Vec::new();
    };
    let targets = targets(s, uid);
    let many = targets.len() > 1;
    let name = format!("#{uid}");
    let named = crate::selection::names(&targets);
    let info = s.info(uid).unwrap_or_default();

    let moving = match (many, side) {
        (true, Side::Active) => item(
            "toggle-off",
            tr_n!(targets.len(), "Deactivate {} mod", "Deactivate {} mods"),
            Action::DeactivateMods {
                mods: named.clone(),
            },
        ),
        (true, Side::Inactive) => item(
            "toggle-on",
            tr_n!(targets.len(), "Activate {} mod", "Activate {} mods"),
            Action::ActivateMods {
                mods: named.clone(),
            },
        ),
        (false, Side::Active) => item(
            "toggle-off",
            tr("Deactivate this one"),
            Action::Toggle { name: name.clone() },
        ),
        (false, Side::Inactive) => item(
            "toggle-on",
            tr("Activate"),
            Action::Toggle { name: name.clone() },
        ),
    };

    let mut opening = Vec::new();
    if info.folder.is_some() {
        opening.push(item(
            "open-folder",
            tr("Open folder"),
            Action::OpenFolder { name: name.clone() },
        ));
    }
    if info.url.as_deref().is_some_and(web_link) {
        opening.push(item(
            "open-page",
            tr("Mod's own page"),
            Action::ModOpenPage { name: name.clone() },
        ));
    }
    opening.push(item(
        "copy-name",
        tr("Copy name"),
        Action::ModCopy {
            name: name.clone(),
            what: Copied::Name,
        },
    ));
    if !m.id.is_empty() {
        opening.push(item(
            "copy-id",
            tr("Copy package id"),
            Action::ModCopy {
                name: name.clone(),
                what: Copied::PackageId,
            },
        ));
    }

    let mut about = Vec::new();
    if crate::community::replacement(s, uid).is_some() {
        about.push(item(
            "replacement",
            tr("Use this instead"),
            Action::ReplacementOpen { name: name.clone() },
        ));
    }
    if s.has_ignored_warnings(uid) {
        about.push(item(
            "warn-again",
            tr("Warn again"),
            Action::WarnAgain { name: name.clone() },
        ));
    }
    about.push(item(
        "textures",
        tr("Texture conflicts"),
        Action::ModTextureConflicts { name: name.clone() },
    ));

    let mut workshop = Vec::new();
    let item_id = crate::unsubscribe::workshop_id(s, uid);
    if item_id.is_some() {
        // A made-up Workshop mod has no page to open.
        let real = info.workshop.is_some();
        let mut inside = vec![
            Entry::Heading(tr("Steam Workshop").to_string()),
            only_if(
                item(
                    "page-steam",
                    tr("Page in Steam"),
                    Action::ModWorkshopPage {
                        name: name.clone(),
                        steam: true,
                    },
                ),
                real,
            ),
            only_if(
                item(
                    "page-browser",
                    tr("Page in the browser"),
                    Action::ModWorkshopPage {
                        name: name.clone(),
                        steam: false,
                    },
                ),
                real,
            ),
            only_if(
                item(
                    "copy-link",
                    tr("Copy link"),
                    Action::ModCopy {
                        name: name.clone(),
                        what: Copied::Link,
                    },
                ),
                real,
            ),
        ];
        if crate::local_copy::available(s, uid) {
            inside.push(item(
                "copy-local",
                tr("Copy to Local…"),
                Action::CopyToLocal { name: name.clone() },
            ));
        }
        let ships: Vec<u32> = targets
            .iter()
            .copied()
            .filter(|&u| crate::unsubscribe::available(s, u))
            .collect();
        if !ships.is_empty() {
            inside.push(danger(item(
                "unsubscribe",
                if many {
                    tr_n!(
                        ships.len(),
                        "Unsubscribe from {} mod…",
                        "Unsubscribe from {} mods…"
                    )
                } else {
                    tr("Unsubscribe…").to_string()
                },
                Action::Unsubscribe {
                    mods: crate::selection::names(&ships),
                },
            )));
        }
        workshop.extend(inside);
    } else if let Some(id) = s
        .mods
        .workshop_name(&m.id)
        .map(|w| w.workshop_id.clone())
        .or_else(|| info.workshop.clone())
        .filter(|id| crate::downloads::can_subscribe(s, id))
    {
        workshop.push(item(
            "subscribe",
            tr("Subscribe in Steam"),
            Action::DownloadsSubscribe { id },
        ));
    }

    let mut git = Vec::new();
    if m.git {
        git.extend([
            Entry::Heading(tr("Git").to_string()),
            item(
                "git-page",
                tr("Repository"),
                Action::ModGitPage { name: name.clone() },
            ),
            only_if(
                item(
                    "git-update",
                    tr("Update"),
                    Action::ModGitUpdate { name: name.clone() },
                ),
                info.folder.is_some(),
            ),
        ]);
    }

    let mut filing = Vec::new();
    let own_tag = m.sub.clone();
    let mut tags: Vec<String> = s.mods.tags_in(m.category);
    tags.retain(|t| *t != own_tag);
    let mut inside: Vec<Entry> = vec![Entry::Heading(tr("Group under a tag").to_string())];
    // Several chosen: the tag of the one clicked leads, as it names who stays together.
    if many && !own_tag.is_empty() {
        tags.insert(0, own_tag.clone());
    }
    for (n, tag) in tags.iter().enumerate() {
        inside.push(item(
            &format!("group-{n}"),
            tr!("Group under {}", tag),
            Action::ModGroup {
                mods: named.clone(),
                tag: tag.clone(),
            },
        ));
    }
    inside.push(item(
        "group-new",
        tr("A new tag…"),
        Action::ModGroupAsk {
            mods: named.clone(),
        },
    ));
    if !own_tag.is_empty() {
        let tagged: Vec<u32> = targets
            .iter()
            .copied()
            .filter(|&u| s.mods.get(u).is_some_and(|o| o.sub == own_tag))
            .collect();
        inside.push(item(
            "group-remove",
            tr!("Remove the tag {}", own_tag),
            Action::ModUntag {
                mods: crate::selection::names(&tagged),
                tag: own_tag.clone(),
            },
        ));
    }
    filing.extend(inside);
    let chosen = s.mods.get(uid).and_then(|m| s.mod_colour(m));
    let mut colours = vec![item(
        "colour-auto",
        tr("Automatic"),
        Action::ModColour {
            name: name.clone(),
            colour: None,
        },
    )];
    for colour in rimstack_core::mods::list::Category::ALL {
        let Entry::Item(i) = item(
            &format!("colour-{}", colour.key()),
            tr(colour.label()),
            Action::ModColour {
                name: name.clone(),
                colour: Some(colour.key().to_owned()),
            },
        ) else {
            continue;
        };
        colours.push(Entry::Item(Item {
            checked: Some(colour) == chosen,
            ..i
        }));
    }
    filing.push(Entry::Sub(tr("Mod colour").to_string(), colours));

    let mut last = version_entries(s, uid, &targets);
    let binned = crate::copy_removal::movable(s, &targets);
    if binned > 0 {
        last.push(danger(item(
            "bin",
            if many {
                tr_n!(
                    binned,
                    "Move {} mod to the bin…",
                    "Move {} mods to the bin…"
                )
            } else {
                tr("Move to the bin…").to_string()
            },
            Action::RecycleAsk {
                mods: named.clone(),
            },
        )));
    }
    joined(vec![
        vec![moving],
        opening,
        about,
        workshop,
        git,
        filing,
        last,
    ])
}

/// "Ignore the game version mismatch" and its undoing, for one mod or for each chosen one it
/// applies to (with the count in the label).
fn version_entries(s: &App, uid: u32, targets: &[u32]) -> Vec<Entry> {
    let many = targets.len() > 1;
    let warned: Vec<u32> = targets
        .iter()
        .copied()
        .filter(|&u| s.mods.get(u).is_some_and(|m| s.mods.is_advisory(m)))
        .collect();
    let set_aside: Vec<u32> = targets
        .iter()
        .copied()
        .filter(|&u| s.version_ok(u))
        .collect();
    let one = |on| Action::ModVersionIgnore {
        mods: vec![format!("#{uid}")],
        on,
    };
    let all = |of: &[u32], on| Action::ModVersionIgnore {
        mods: crate::selection::names(of),
        on,
    };
    if many && !warned.is_empty() {
        vec![item(
            "version-ignore",
            tr_n!(
                warned.len(),
                "Ignore the game version mismatch of {} mod",
                "Ignore the game version mismatch of {} mods"
            ),
            all(&warned, true),
        )]
    } else if many && !set_aside.is_empty() {
        vec![item(
            "version-warn",
            tr_n!(
                set_aside.len(),
                "Warn about the game version of {} mod again",
                "Warn about the game version of {} mods again"
            ),
            all(&set_aside, false),
        )]
    } else if s.version_ok(uid) {
        vec![item(
            "version-warn",
            tr("Warn about its game version again"),
            one(false),
        )]
    } else if warned.contains(&uid) {
        vec![item(
            "version-ignore",
            tr("Ignore the game version mismatch"),
            one(true),
        )]
    } else {
        Vec::new()
    }
}

/// The menu of a tag's heading in `side`'s list, over the mod `first`.
pub fn tag_entries(s: &App, side: Side, first: u32) -> Vec<Entry> {
    let Some(shown) = s.mods.rows(side).iter().find_map(|r| match r {
        crate::model::Row::Sub {
            first: f,
            collapsed,
            ..
        } if *f == first => Some(*collapsed),
        _ => None,
    }) else {
        return Vec::new();
    };
    let name = format!("#{first}");
    vec![
        item(
            "tag-fold",
            if shown {
                tr("Show its mods")
            } else {
                tr("Hide its mods")
            },
            Action::TagFold {
                side,
                name: name.clone(),
            },
        ),
        item(
            "tag-off",
            tr("Take this tag off these mods"),
            Action::TagTakeOff { side, name },
        ),
    ]
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    let uid_of = |s: &App, name: &str| {
        s.find(name)
            .ok_or_else(|| tr!("No mod is named {}", format!("{name:?}")))
    };
    match action {
        Action::ModMenu { name } => {
            let uid = uid_of(s, name)?;
            // The menu of one of several chosen mods acts on all of them: they stay chosen.
            if !crate::selection::chosen(s).contains(&uid) {
                crate::palette::go_to(s, uid)?;
            }
            s.mod_menu.wanted = Some(Wanted::Mod(uid));
            Ok(tr!("Opened the menu of {}", name_of(s, uid)))
        }
        Action::TagMenu { side, name } => {
            let uid = uid_of(s, name)?;
            if tag_entries(s, *side, uid).is_empty() {
                return Err(tr("No tag heading starts there").into());
            }
            s.mod_menu.wanted = Some(Wanted::Tag(*side, uid));
            Ok(tr("Opened the tag's menu").into())
        }
        Action::TagFold { side, name } => {
            let uid = uid_of(s, name)?;
            let tag = s.mods.get(uid).map(|m| m.sub.clone()).unwrap_or_default();
            if tag.is_empty() {
                return Err(tr!("{} isn't under a tag", name_of(s, uid)));
            }
            s.mods.toggle_sub(*side, uid);
            let shown = s
                .mods
                .rows(*side)
                .iter()
                .any(|r| matches!(r, crate::model::Row::Mod(u) if *u == uid));
            Ok(if shown {
                tr!("Showing the mods under {}", tag)
            } else {
                tr!("Hid the mods under {}", tag)
            })
        }
        Action::ModOpenPage { name } => {
            let uid = uid_of(s, name)?;
            let shown = name_of(s, uid);
            let url = s
                .info(uid)
                .and_then(|i| i.url)
                .filter(|u| web_link(u))
                .ok_or_else(|| tr!("{} doesn't give a page of its own", shown))?;
            s.opening.push(Opening::Page(url.trim().to_owned()));
            Ok(tr!("Opened {}'s own page", shown))
        }
        Action::ModWorkshopPage { name, steam } => {
            let uid = uid_of(s, name)?;
            let shown = name_of(s, uid);
            let item = workshop_item(s, uid)?;
            let url = match steam {
                true => format!("steam://url/CommunityFilePage/{item}"),
                false => crate::info::workshop_page(&item),
            };
            s.opening.push(Opening::Page(url));
            Ok(tr!("Opened {}'s Workshop page", shown))
        }
        Action::ModCopy { name, what } => {
            let uid = uid_of(s, name)?;
            let m = s.mods.get(uid).ok_or_else(|| tr("That mod is gone"))?;
            let shown = m.name.clone();
            let (text, said) = match what {
                Copied::Name => (shown.clone(), tr!("Copied the name of {}", shown)),
                Copied::PackageId if m.id.is_empty() => {
                    return Err(tr!("{} has no package ID to copy", shown));
                }
                Copied::PackageId => (m.id.clone(), tr!("Copied the package ID of {}", shown)),
                Copied::Link => (
                    crate::info::workshop_page(&workshop_item(s, uid)?),
                    tr!("Copied the Workshop link of {}", shown),
                ),
            };
            s.clipboard = Some(text);
            Ok(said)
        }
        Action::ModGitPage { name } => {
            let uid = uid_of(s, name)?;
            let shown = name_of(s, uid);
            let folder = checkout(s, uid)?;
            let ask = |folder: std::path::PathBuf| rimstack_core::sources::git::page(&folder);
            match &s.waker {
                Some(waker) => {
                    let (tx, rx) = channel();
                    let waker = waker.clone();
                    let who = shown.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send((who, ask(folder)));
                        waker();
                    });
                    s.mod_menu.reading.push(rx);
                    Ok(tr!("Looking for {}'s repository page", shown))
                }
                None => land_page(s, shown, ask(folder)),
            }
        }
        Action::ModGitUpdate { name } => {
            let uid = uid_of(s, name)?;
            let shown = name_of(s, uid);
            let folder = checkout(s, uid)?;
            let fresh = s.downloads.queue_update(
                crate::downloads::Kind::Git,
                &folder.to_string_lossy(),
                &shown,
                false,
            );
            if !fresh {
                return Err(tr!("{} is queued already", shown));
            }
            crate::downloads::start_queue(s)?;
            Ok(tr!("Updating {}", shown))
        }
        Action::ShortcutsOpen => {
            s.mod_menu.keys_open = true;
            Ok(tr("Keyboard shortcuts").into())
        }
        Action::ShortcutsClose => {
            s.mod_menu.keys_open = false;
            Ok(tr("Closed the keyboard shortcuts").into())
        }
        Action::ModColumnMove { column, by } => {
            let order = &mut s.settings.prefs.column_order;
            let mut now = crate::prefs::ModColumn::ordered(order);
            let at = now
                .iter()
                .position(|c| c == column)
                .ok_or_else(|| tr("That column isn't there"))?;
            let to = (at as i32 + by).clamp(0, now.len() as i32 - 1) as usize;
            if to == at {
                return Ok(tr("That column is at the end already").into());
            }
            let moved = now.remove(at);
            now.insert(to, moved);
            *order = now;
            s.settings.changed();
            Ok(tr!("Moved the {} column", tr(column.label())))
        }
        _ => unreachable!("only the mod menu's actions reach here"),
    }
}

fn name_of(s: &App, uid: u32) -> String {
    s.mods.get(uid).map(|m| m.name.clone()).unwrap_or_default()
}

/// The Workshop item `uid` came from, when it's one a page can be opened for.
fn workshop_item(s: &App, uid: u32) -> Result<String, String> {
    let shown = name_of(s, uid);
    match s
        .info(uid)
        .and_then(|i| i.workshop)
        .filter(|w| !w.is_empty())
    {
        Some(item) => Ok(item),
        None if crate::unsubscribe::workshop_id(s, uid).is_some() => {
            Err(tr!("{} is made up: it has no Workshop page", shown))
        }
        None => Err(tr!("{} isn't from the Steam Workshop", shown)),
    }
}

/// The folder of a Git mod, from the installed library (no disk is read).
fn checkout(s: &App, uid: u32) -> Result<std::path::PathBuf, String> {
    let shown = name_of(s, uid);
    if !s.mods.get(uid).is_some_and(|m| m.git) {
        return Err(tr!("{} isn't a Git checkout", shown));
    }
    s.info(uid)
        .and_then(|i| i.folder)
        .ok_or_else(|| tr!("{} is made up: it has no folder", shown))
}

fn land_page(s: &mut App, shown: String, page: Option<String>) -> Result<String, String> {
    match page {
        Some(url) => {
            s.opening.push(Opening::Page(url));
            Ok(tr!("Opened {}'s repository page", shown))
        }
        None => Err(tr!("{} has no repository page to open", shown)),
    }
}

/// Lands a repository page a thread read; true when something changed on screen.
pub fn poll(s: &mut App) -> bool {
    let mut landed = Vec::new();
    s.mod_menu.reading.retain(|rx| match rx.try_recv() {
        Ok(found) => {
            landed.push(found);
            false
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => true,
        Err(_) => false,
    });
    let any = !landed.is_empty();
    for (shown, page) in landed {
        s.notice = match land_page(s, shown, page) {
            Ok(said) | Err(said) => said,
        };
    }
    any
}
