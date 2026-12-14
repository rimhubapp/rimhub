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
    /// The path of the mod's folder (Details' Copy path).
    Folder,
    /// The mod's Steam Workshop page.
    Link,
}

/// A menu the window should open on its next turn (it has the `Tx` that can).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Mod(u32),
    Tag(Side, u32),
    /// A line of the log (0-based).
    LogLine(usize),
    /// The ⋯ of a Downloads row: a mod's replacement, a queue entry, a changed mod.
    Replacement(u32),
    Download(u32),
    Changed(u32),
    /// The ⋯ of a Hub row, by `ui::hub::hash_of` its item's id (places in `Hub::items` move).
    HubItem(u32),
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

/// A log line's menu.
pub fn line_entries(line: usize) -> Vec<Entry> {
    vec![item(
        "copy-line",
        tr("Copy line"),
        Action::LogsCopyLine {
            line: Some(line + 1),
        },
    )]
}

/// What a replacement's row keeps behind its ⋯: all but the button the row shows.
pub fn replacement_entries(s: &App, uid: u32) -> Vec<Entry> {
    let Some(new) = crate::community::replacement(s, uid) else {
        return Vec::new();
    };
    let have = s.downloads.installed.contains(&new.workshop_id);
    let name = format!("#{uid}");
    let mut pages = Vec::new();
    if !have {
        pages.push(item(
            "page-browser",
            tr("Workshop page"),
            Action::ReplacementOpen { name: name.clone() },
        ));
        // The row's own button is Show old mod once there's nothing to add.
        if !s.downloads.is_queued(&new.workshop_id) {
            pages.push(item(
                "show-old",
                tr("Show old mod"),
                Action::ReplacementShow { name: name.clone() },
            ));
        }
    }
    let mut rest = vec![item(
        "ignore",
        tr("Ignore"),
        Action::ReplacementIgnore {
            name: Some(name.clone()),
        },
    )];
    if crate::unsubscribe::available(s, uid) {
        rest.push(danger(item(
            "unsubscribe",
            tr("Unsubscribe…"),
            Action::Unsubscribe { mods: vec![name] },
        )));
    }
    joined(vec![pages, rest])
}

/// A finished download's other action, when its button is Activate.
pub fn download_entries(s: &App, id: u32) -> Vec<Entry> {
    let found = s.downloads.entry(id).and_then(|e| {
        (!e.package_id.is_empty())
            .then(|| s.find(&e.package_id))
            .flatten()
            .or_else(|| s.find(&e.title))
    });
    found
        .map(|uid| {
            let name = format!("#{uid}");
            vec![item("show", tr("Show"), Action::ModUpdatesShow { name })]
        })
        .unwrap_or_default()
}

pub fn changed_entries(uid: u32) -> Vec<Entry> {
    vec![item(
        "change-notes",
        tr("Change notes"),
        Action::ChangedOpenNotes { uid },
    )]
}

/// The item a Hub row's menu was opened for, which may have gone since.
pub fn hub_item(s: &App, hash: u32) -> Option<&crate::hub::Item> {
    s.hub
        .items
        .iter()
        .find(|i| crate::ui::hub::hash_of(&i.id) == hash)
}

/// What a Hub row keeps behind its ⋯: read or unread, showing its mod, its link, copying its
/// text, and muting its mod. One that has gone has no menu.
pub fn hub_entries(s: &App, hash: u32) -> Vec<Entry> {
    let Some(it) = hub_item(s, hash) else {
        return Vec::new();
    };
    let unread = s.hub.is_unread(it);
    let mut first = vec![item(
        "hub-read",
        if unread {
            tr("Mark read")
        } else {
            tr("Mark unread")
        },
        Action::HubRead {
            id: it.id.clone(),
            read: unread,
        },
    )];
    if let Some(uid) = it.mod_key.as_deref().and_then(|key| s.find(key)) {
        first.push(item(
            "hub-show",
            tr("Show in list"),
            Action::ModUpdatesShow {
                name: format!("#{uid}"),
            },
        ));
    }
    let has_link = it.link.is_some()
        || it
            .acts
            .iter()
            .any(|a| matches!(a, crate::hub::Act::Open(_)));
    if has_link {
        first.push(item(
            "hub-open",
            tr("Open link"),
            Action::HubOpen { id: it.id.clone() },
        ));
    }
    first.push(item(
        "hub-copy",
        tr("Copy text"),
        Action::HubCopy { id: it.id.clone() },
    ));
    let mute = it.mod_key.clone().map(|key| {
        item(
            "hub-mute",
            tr("Mute this mod"),
            Action::HubMute {
                name: key,
                muted: true,
            },
        )
    });
    joined(vec![first, mute.into_iter().collect()])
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
/// Follows a link a description or note gave. A Workshop item that's installed is shown in the
/// lists rather than left for the browser; anything else opens as the player prefers.
fn open_link(s: &mut App, url: &str) -> Result<String, String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    // Link text comes from mod authors, so of Steam's own scheme only the page-opening forms
    // are allowed: `steam://run/…`, `steam://install/…` and the like would act on the player's
    // Steam client from a click on a description.
    if !["https://", "http://", "steam://openurl/", "steam://url/"]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        return Err(tr("Only web and Steam links open from here").into());
    }
    if let Some(item) = workshop_link_item(&lower) {
        if let Some(uid) = crate::unsubscribe::installed_from(s, &item) {
            s.selected = Some(uid);
            s.deps_dependents_expanded = false;
            s.palette.reveal = s.mods.reveal(uid);
            return Ok(tr!("Showing {}", name_of(s, uid)));
        }
        let page = s.workshop_url(&item);
        s.opening.push(Opening::Page(page));
        return Ok(tr("Opened the page").into());
    }
    s.opening.push(Opening::Page(url.to_owned()));
    Ok(tr("Opened the link").into())
}

/// The item id in a Workshop item page's link (`.../filedetails/?id=N`, other query parts allowed).
fn workshop_link_item(lower: &str) -> Option<String> {
    let (host, query) = lower.split_once("/filedetails/")?;
    if !host.contains("steamcommunity.com/") {
        return None;
    }
    let query = query.trim_start_matches('?');
    let id = query
        .split(['&', '#'])
        .find_map(|part| part.strip_prefix("id="))?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_owned())
}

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
    if !crate::model::is_official(m) {
        let game = s.mods.current_game();
        let marking: Vec<u32> = targets
            .iter()
            .copied()
            .filter(|&u| crate::reports::markable(s, u))
            .collect();
        if !marking.is_empty() {
            let many_marking = marking.len() > 1;
            let all_worked = marking
                .iter()
                .all(|&u| matches!(crate::reports::mark_state(s, u), Some(st) if st.worked()));
            let all_didnt = marking
                .iter()
                .all(|&u| matches!(crate::reports::mark_state(s, u), Some(st) if !st.worked()));
            let worked = item(
                "answer-worked",
                if many_marking {
                    tr_n!(
                        marking.len(),
                        "{} mod marked worked on RimWorld {}",
                        "{} mods marked worked on RimWorld {}",
                        game
                    )
                } else {
                    tr!("Worked on RimWorld {}", game)
                },
                Action::ModAnswer {
                    mods: crate::selection::names(&marking),
                    answer: crate::session::Answer::Worked,
                },
            );
            about.push(match worked {
                Entry::Item(i) => Entry::Item(Item {
                    checked: all_worked,
                    ..i
                }),
                other => other,
            });
            let didnt = item(
                "answer-didnt",
                if many_marking {
                    tr_n!(
                        marking.len(),
                        "{} mod marked didn't work on RimWorld {}",
                        "{} mods marked didn't work on RimWorld {}",
                        game
                    )
                } else {
                    tr!("Didn't work on RimWorld {}", game)
                },
                Action::ModAnswer {
                    mods: crate::selection::names(&marking),
                    answer: crate::session::Answer::Didnt,
                },
            );
            about.push(match didnt {
                Entry::Item(i) => Entry::Item(Item {
                    checked: all_didnt,
                    ..i
                }),
                other => other,
            });
            let pending: Vec<u32> = marking
                .iter()
                .copied()
                .filter(|&u| {
                    matches!(
                        crate::reports::mark_state(s, u),
                        Some(crate::reports::MarkState::Pending { .. })
                    )
                })
                .collect();
            if !pending.is_empty() {
                let text = match pending.len() > 1 {
                    true => tr_n!(
                        pending.len(),
                        "Remove the mark from {} mod",
                        "Remove the mark from {} mods"
                    ),
                    false => tr("Remove the mark").to_owned(),
                };
                about.push(item(
                    "answer-remove",
                    text,
                    Action::ModAnswer {
                        mods: crate::selection::names(&pending),
                        answer: crate::session::Answer::Unknown,
                    },
                ));
            }
        }
    }
    about.push(item(
        "textures",
        tr("Texture conflicts"),
        Action::ModTextureConflicts { name: name.clone() },
    ));
    if !many {
        about.push(item(
            "ask-assistant",
            tr("Ask the assistant about this"),
            Action::AssistantAskAbout {
                about: crate::assistant::chat::About::Mod,
                name: name.clone(),
            },
        ));
    }

    let mut workshop = Vec::new();
    let item_id = crate::unsubscribe::workshop_id(s, uid);
    // A local copy of a Workshop mod (a SteamCMD download) has a page too.
    if item_id.is_some() || info.workshop.is_some() {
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
    }
    if item_id.is_none()
        && let Some(id) = s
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

    let (known, unknown) = crate::downloads::missing_requirements(s, uid);
    if !many && !known.is_empty() {
        workshop.push(item(
            "requirements",
            tr_n!(
                known.len(),
                "Add {} missing requirement to Downloads",
                "Add {} missing requirements to Downloads"
            ),
            Action::AddRequirements { name: name.clone() },
        ));
    } else if !many && let Some(package_id) = unknown.first() {
        workshop.push(item(
            "requirements",
            tr("Look for a missing requirement…"),
            Action::FindDependency {
                package_id: package_id.clone(),
            },
        ));
    }

    // An update the last check found, for a mod of any source (Steam, SteamCMD or Git). It waits
    // until the player presses it. A Git checkout has its own entry below, which doesn't need a
    // check first.
    let mut update = Vec::new();
    if !m.git && crate::mod_updates::remote::waiting_for(s, uid) {
        update.push(item(
            "update",
            tr("Update"),
            Action::ModUpdate { name: name.clone() },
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
    workshop.extend(update);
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
        Action::OpenLink { url } => open_link(s, url),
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
                Copied::Folder => {
                    let folder = s
                        .info(uid)
                        .and_then(|i| i.folder)
                        .ok_or_else(|| tr!("{} is made up: it has no folder to copy", shown))?;
                    (
                        folder.display().to_string(),
                        tr!("Copied the folder path of {}", shown),
                    )
                }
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
            let mut now = crate::prefs::ModColumn::ordered(&s.settings.prefs.column_order);
            let at = now
                .iter()
                .position(|c| c == column)
                .ok_or_else(|| tr("That column isn't there"))?;
            // `by` counts the columns on show, so a hidden one never swallows a step.
            let prefs = &s.settings.prefs;
            let steps: Vec<usize> = (0..now.len())
                .filter(|&i| i == at || prefs.shows_column(now[i]))
                .collect();
            let from = steps.iter().position(|&i| i == at).unwrap_or(0);
            let to = steps[(from as i32 + by).clamp(0, steps.len() as i32 - 1) as usize];
            if to == at {
                return Ok(tr("That column is at the end already").into());
            }
            let moved = now.remove(at);
            now.insert(to, moved);
            s.settings.prefs.column_order = now;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Row;

    fn titles(entries: &[Entry]) -> Vec<String> {
        let mut out = Vec::new();
        for e in entries {
            match e {
                Entry::Item(i) => out.push(i.title.clone()),
                Entry::Heading(h) => out.push(format!("# {h}")),
                Entry::Separator => out.push("-".into()),
                Entry::Sub(t, inside) => {
                    out.push(format!("> {t}"));
                    out.extend(titles(inside));
                }
            }
        }
        out
    }

    fn find<'a>(entries: &'a [Entry], title: &str) -> &'a Item {
        entries
            .iter()
            .find_map(|e| match e {
                Entry::Item(i) if i.title == title => Some(i),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {title:?} in {:?}", titles(entries)))
    }

    /// The made-up list's mods that are Workshop ones, active, in order.
    fn active_workshop(a: &App, n: usize) -> Vec<u32> {
        a.mods
            .list(Side::Active)
            .iter()
            .copied()
            .filter(|&u| crate::unsubscribe::workshop_id(a, u).is_some())
            .take(n)
            .collect()
    }

    fn choose(a: &mut App, uids: &[u32]) {
        a.apply(&Action::SelectMods {
            mods: crate::selection::names(uids),
            how: crate::selection::How::Only,
        })
        .unwrap();
    }

    #[test]
    fn a_workshop_mod_s_menu_has_its_groups_and_counts_nothing_for_one_mod() {
        let a = App::demo();
        let uid = active_workshop(&a, 1)[0];
        let entries = mod_entries(&a, uid);
        let shown = titles(&entries);
        assert_eq!(shown[0], "Deactivate this one");
        assert!(shown.contains(&"Copy name".to_string()));
        let at = shown.iter().position(|t| t == "# Steam Workshop").unwrap();
        assert!(shown[at + 1..].contains(&"Unsubscribe…".to_string()));
        assert!(find(&entries, "Unsubscribe…").danger);
        // A made-up mod has no Workshop page, so those lines are not offered (and don't work).
        assert!(!find(&entries, "Page in Steam").enabled);
        assert!(!find(&entries, "Copy link").enabled);
        assert!(shown.contains(&"# Group under a tag".to_string()));
        assert!(shown.contains(&"A new tag…".to_string()));
        assert!(shown.contains(&"> Mod colour".to_string()));
    }

    #[test]
    fn several_chosen_mods_say_how_many_each_entry_acts_on() {
        let mut a = App::demo();
        let some = active_workshop(&a, 4);
        choose(&mut a, &some);
        let entries = mod_entries(&a, some[0]);
        let moving = find(&entries, "Deactivate 4 mods");
        assert_eq!(
            moving.action,
            Action::DeactivateMods {
                mods: crate::selection::names(&some)
            }
        );
        let shown = titles(&entries);
        assert!(
            shown.contains(&"Unsubscribe from 4 mods…".to_string()),
            "{shown:?}"
        );
        let inactive: Vec<u32> = a
            .mods
            .list(Side::Inactive)
            .iter()
            .copied()
            .take(3)
            .collect();
        choose(&mut a, &inactive);
        let entries = mod_entries(&a, inactive[1]);
        assert_eq!(titles(&entries)[0], "Activate 3 mods");
    }

    #[test]
    fn the_version_warning_can_be_set_aside_for_one_or_for_each_chosen_mod_that_has_it() {
        let mut a = App::demo();
        let warned: Vec<u32> = a
            .mods
            .list(Side::Active)
            .iter()
            .copied()
            .filter(|&u| a.mods.get(u).is_some_and(|m| a.mods.is_advisory(m)))
            .take(3)
            .collect();
        let before = a.issues().1.len();
        let entries = mod_entries(&a, warned[0]);
        let item = find(&entries, "Ignore the game version mismatch");
        a.apply(&item.action.clone()).unwrap();
        assert_eq!(a.issues().1.len(), before - 1, "its advisory is gone");
        assert!(a.version_ok(warned[0]));
        let entries = mod_entries(&a, warned[0]);
        let back = find(&entries, "Warn about its game version again");
        assert!(
            !titles(&entries)
                .iter()
                .any(|t| t == "Ignore the game version mismatch")
        );
        a.apply(&back.action.clone()).unwrap();
        assert_eq!(a.issues().1.len(), before);
        choose(&mut a, &warned);
        let entries = mod_entries(&a, warned[0]);
        let all = find(&entries, "Ignore the game version mismatch of 3 mods");
        a.apply(&all.action.clone()).unwrap();
        assert_eq!(a.issues().1.len(), before - 3);
        let entries = mod_entries(&a, warned[0]);
        assert!(
            titles(&entries).contains(&"Warn about the game version of 3 mods again".to_string())
        );
    }

    #[test]
    fn a_git_mod_offers_its_repository_and_only_a_real_checkout_an_update() {
        let a = App::demo();
        let git = a
            .mods
            .list(Side::Active)
            .iter()
            .copied()
            .find(|&u| a.mods.get(u).is_some_and(|m| m.git))
            .unwrap();
        let entries = mod_entries(&a, git);
        assert!(titles(&entries).contains(&"# Git".to_string()));
        assert!(find(&entries, "Repository").enabled);
        assert!(
            !find(&entries, "Update").enabled,
            "made up: no folder to pull"
        );
        let mut a = a;
        let name = format!("#{git}");
        let why = a
            .apply(&Action::ModGitPage { name: name.clone() })
            .unwrap_err();
        assert!(why.contains("made up"), "{why}");
        assert!(a.apply(&Action::ModGitUpdate { name }).is_err());
        assert!(a.opening.is_empty());
        assert!(a.downloads.entries.is_empty());
    }

    #[test]
    fn copy_puts_the_name_on_the_clipboard_and_refuses_what_a_made_up_mod_lacks() {
        let mut a = App::demo();
        let uid = active_workshop(&a, 1)[0];
        let name = format!("#{uid}");
        a.apply(&Action::ModCopy {
            name: name.clone(),
            what: Copied::Name,
        })
        .unwrap();
        assert_eq!(a.clipboard, Some(a.mods.get(uid).unwrap().name.clone()));
        a.clipboard = None;
        assert!(
            a.apply(&Action::ModCopy {
                name: name.clone(),
                what: Copied::PackageId
            })
            .is_err(),
            "made-up mods have no package ID"
        );
        assert!(
            a.apply(&Action::ModCopy {
                name: name.clone(),
                what: Copied::Link
            })
            .is_err()
        );
        assert!(
            a.apply(&Action::ModOpenPage { name: name.clone() })
                .is_err()
        );
        assert!(
            a.apply(&Action::ModWorkshopPage { name, steam: true })
                .is_err()
        );
        assert!(a.clipboard.is_none() && a.opening.is_empty());
    }

    #[test]
    fn a_tag_heading_folds_its_mods_and_the_tag_comes_off_them_all() {
        let mut a = App::demo();
        // Mods 5 and 11 carry made-up notes with tags of their own; these don't.
        let first = a.mods.list(Side::Active)[6];
        let second = a.mods.list(Side::Active)[7];
        for (uid, tag) in [(first, "Late game"), (second, "Late game")] {
            a.apply(&Action::ModGroup {
                mods: vec![format!("#{uid}")],
                tag: tag.into(),
            })
            .unwrap();
        }
        let head = a
            .mods
            .rows(Side::Active)
            .iter()
            .find_map(|r| match r {
                Row::Sub { first, count, .. } if a.mods.get(*first).unwrap().sub == "Late game" => {
                    Some((*first, *count))
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(head, (first, 2));
        let menu = tag_entries(&a, Side::Active, first);
        assert_eq!(
            titles(&menu),
            ["Hide its mods", "Take this tag off these mods"]
        );
        a.apply(&find(&menu, "Hide its mods").action.clone())
            .unwrap();
        assert!(!a.mods.rows(Side::Active).contains(&Row::Mod(first)));
        assert!(!a.mods.rows(Side::Active).contains(&Row::Mod(second)));
        assert_eq!(
            titles(&tag_entries(&a, Side::Active, first))[0],
            "Show its mods"
        );
        a.apply(&Action::TagFold {
            side: Side::Active,
            name: format!("#{first}"),
        })
        .unwrap();
        assert!(a.mods.rows(Side::Active).contains(&Row::Mod(second)));
        a.apply(&Action::TagTakeOff {
            side: Side::Active,
            name: format!("#{first}"),
        })
        .unwrap();
        assert!(a.mods.get(first).unwrap().sub.is_empty());
        assert!(a.mods.get(second).unwrap().sub.is_empty());
        assert!(
            a.apply(&Action::TagMenu {
                side: Side::Active,
                name: format!("#{first}")
            })
            .is_err()
        );
    }

    #[test]
    fn grouping_under_an_existing_tag_and_removing_it_touch_only_the_chosen_mods() {
        let mut a = App::demo();
        let list = a.mods.list(Side::Active).to_vec();
        let (one, two, three) = (list[6], list[7], list[8]);
        a.apply(&Action::ModGroup {
            mods: vec![format!("#{one}")],
            tag: "Stone".into(),
        })
        .unwrap();
        // The menu of another mod in that category offers the tag.
        let entries = mod_entries(&a, two);
        let group = find(&entries, "Group under Stone");
        a.apply(&group.action.clone()).unwrap();
        assert_eq!(a.mods.get(two).unwrap().sub, "Stone");
        choose(&mut a, &[one, two, three]);
        let entries = mod_entries(&a, one);
        let Action::ModUntag { mods, tag } = &find(&entries, "Remove the tag Stone").action else {
            panic!("not an untag action");
        };
        assert_eq!((mods.len(), tag.as_str()), (2, "Stone"));
        a.apply(&find(&entries, "Remove the tag Stone").action.clone())
            .unwrap();
        assert!(a.mods.get(one).unwrap().sub.is_empty());
        assert!(a.mods.get(two).unwrap().sub.is_empty());
    }

    #[test]
    fn the_menu_action_keeps_a_selection_and_the_page_and_columns_have_actions() {
        let mut a = App::demo();
        let some = active_workshop(&a, 3);
        choose(&mut a, &some);
        a.apply(&Action::ModMenu {
            name: format!("#{}", some[1]),
        })
        .unwrap();
        assert_eq!(a.mod_menu.wanted, Some(Wanted::Mod(some[1])));
        assert_eq!(crate::selection::chosen(&a).len(), 3, "still chosen");
        a.apply(&Action::ShortcutsOpen).unwrap();
        assert!(a.mod_menu.keys_open);
        a.apply(&Action::ShortcutsClose).unwrap();
        assert!(!a.mod_menu.keys_open);
        use crate::prefs::ModColumn::*;
        a.apply(&Action::ModColumnMove {
            column: Author,
            by: 1,
        })
        .unwrap();
        assert_eq!(
            a.settings.prefs.shown_columns(),
            [Version, Author, Load, Dependencies]
        );
        a.apply(&Action::ModColumnMove {
            column: Dependencies,
            by: -5,
        })
        .unwrap();
        assert_eq!(
            a.settings.prefs.shown_columns(),
            [Dependencies, Version, Author, Load]
        );
        assert!(
            a.apply(&Action::ModColumnMove {
                column: Dependencies,
                by: -1
            })
            .is_ok(),
            "at the end already is said, not refused"
        );
    }

    #[test]
    fn invert_selects_what_was_not_selected_and_drops_what_was() {
        let mut a = App::demo();
        let shown = crate::selection::shown(&a, Side::Active);
        choose(&mut a, &shown[..2]);
        a.apply(&Action::SelectInvert { side: Side::Active })
            .unwrap();
        let now = crate::selection::chosen(&a);
        assert_eq!(now.len(), shown.len() - 2);
        assert!(!now.contains(&shown[0]) && !now.contains(&shown[1]));
        a.apply(&Action::SelectInvert { side: Side::Active })
            .unwrap();
        let again = crate::selection::chosen(&a);
        assert_eq!(again.len(), 2);
    }

    #[test]
    fn an_installed_workshop_mod_opens_its_pages_and_copies_its_link() {
        use rimstack_core::mods::library::Library;
        use rimstack_core::rimworld::paths::{ModRoot, Source};
        let root = std::env::temp_dir().join(format!("rimhub-menu-{}", std::process::id()));
        let dir = root.join("2009463077");
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::write(
            dir.join("About").join("About.xml"),
            "<ModMetaData><packageId>test.menu</packageId><name>Menu Mod</name>\
             <url>https://example.com/menu</url></ModMetaData>",
        )
        .unwrap();
        let roots = [ModRoot {
            path: root.clone(),
            source: Source::Workshop,
        }];
        let mut library = Library::default();
        library.installed = rimstack_core::mods::library::scan(&roots);
        let mut m = rimstack_core::mods::demo::generate(1).remove(0);
        m.name = "Menu Mod".into();
        m.id = "test.menu".into();
        m.workshop = true;
        m.installed = library.ids().next().map(|(id, _)| id);
        let mut a = App::with(crate::model::Mods::new(vec![m], Vec::new()), "test");
        a.game = Some(crate::game::Game::at(dir.join("ModsConfig.xml"), library));
        let entries = mod_entries(&a, 0);
        let shown = titles(&entries);
        for want in [
            "Open folder",
            "Mod's own page",
            "Copy package id",
            "Page in Steam",
            "Page in the browser",
            "Copy link",
        ] {
            assert!(shown.contains(&want.to_string()), "{want}: {shown:?}");
        }
        assert!(find(&entries, "Page in Steam").enabled);
        a.apply(&Action::ModOpenPage { name: "#0".into() }).unwrap();
        a.apply(&Action::ModWorkshopPage {
            name: "#0".into(),
            steam: false,
        })
        .unwrap();
        a.apply(&Action::ModWorkshopPage {
            name: "#0".into(),
            steam: true,
        })
        .unwrap();
        assert_eq!(
            a.opening,
            [
                Opening::Page("https://example.com/menu".into()),
                Opening::Page(crate::info::workshop_page("2009463077")),
                Opening::Page("steam://url/CommunityFilePage/2009463077".into()),
            ]
        );
        a.apply(&Action::ModCopy {
            name: "#0".into(),
            what: Copied::Link,
        })
        .unwrap();
        assert_eq!(
            a.clipboard.as_deref(),
            Some(crate::info::workshop_page("2009463077").as_str())
        );
        a.apply(&Action::ModCopy {
            name: "#0".into(),
            what: Copied::PackageId,
        })
        .unwrap();
        assert_eq!(a.clipboard.as_deref(), Some("test.menu"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_page_that_isnt_a_web_link_is_never_opened() {
        assert!(web_link("https://example.com/a") && web_link(" HTTP://example.com"));
        assert!(!web_link("file:///c:/windows/system32/calc.exe"));
        assert!(!web_link("steam://run/1"));
        assert!(!web_link("javascript:alert(1)"));
    }

    #[test]
    fn a_link_opens_as_a_page_a_workshop_link_to_an_installed_mod_shows_it_instead() {
        let mut a = App::demo();
        a.apply(&Action::OpenLink {
            url: "https://example.com/x".into(),
        })
        .unwrap();
        assert_eq!(
            a.opening.last(),
            Some(&Opening::Page("https://example.com/x".into()))
        );
        assert!(
            a.apply(&Action::OpenLink {
                url: "file:///C:/secret".into()
            })
            .is_err()
        );
        // Steam links that act on the client rather than open a page are refused.
        for url in [
            "steam://run/294100",
            "steam://install/1",
            "STEAM://uninstall/1",
        ] {
            assert!(
                a.apply(&Action::OpenLink { url: url.into() }).is_err(),
                "{url}"
            );
        }
        a.apply(&Action::OpenLink {
            url: "steam://url/CommunityFilePage/9".into(),
        })
        .unwrap();
        // An item that isn't installed opens its page.
        a.apply(&Action::OpenLink {
            url: "https://steamcommunity.com/sharedfiles/filedetails/?id=42".into(),
        })
        .unwrap();
        assert!(matches!(a.opening.last(), Some(Opening::Page(p)) if p.contains("42")));
        assert_eq!(
            workshop_link_item("https://steamcommunity.com/workshop/filedetails/?l=en&id=7#x"),
            Some("7".into())
        );
        assert_eq!(
            workshop_link_item("https://example.com/filedetails/?id=7"),
            None
        );
    }

    #[test]
    fn describe_lists_each_new_action_in_a_form_that_runs() {
        let described = crate::agent::describe(&App::demo());
        let listed = described["actions"].as_array().unwrap();
        for name in [
            "mod_untag",
            "mod_version_ignore",
            "mod_menu",
            "tag_menu",
            "tag_fold",
            "tag_take_off",
            "open_link",
            "mod_open_page",
            "mod_workshop_page",
            "mod_copy",
            "latest_fetch",
            "details_filing",
            "mod_git_page",
            "mod_git_update",
            "select_invert",
            "shortcuts_open",
            "shortcuts_close",
            "mod_column_move",
        ] {
            let example = listed
                .iter()
                .find(|a| a["do"] == name)
                .unwrap_or_else(|| panic!("{name} is described"));
            serde_json::from_value::<Action>(example.clone())
                .unwrap_or_else(|e| panic!("{name} doesn't read back: {e}"));
        }
    }
}
