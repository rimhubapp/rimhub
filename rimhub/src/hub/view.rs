//! What the Hub screen shows: the filters the player set, and the feed they leave, grouped by
//! day. No drawing here (`ui/hub.rs` does that), so the rail's count and the screen's rows come
//! from one place and the actions can be tested without a window.
//!
//! The feed is worked out once per change (`feed`) and kept until the items, the read state,
//! the filters or the mods move, since the rail asks for its count on every frame.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use chrono::{Datelike, Local, TimeZone};
use rimstack_core::rimworld::id::fold;
use serde::{Deserialize, Serialize};

use super::{Item, Source, key_of};
use crate::app::App;
use crate::model::Side;

/// Whose news is on show.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// The load order's mods (and RimWorld's own news).
    #[default]
    Active,
    /// Every installed mod.
    Installed,
    /// One mod, by shown name, package id or `#uid`.
    Mod { name: String },
}

/// How far back the feed goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Since {
    /// Since the game was last started (everything while no launch is known).
    LastLaunch,
    Days(u32),
    /// Everything kept.
    #[default]
    All,
}

/// Something the header says once, for the feed as a whole rather than per row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// No connection: the feed is what was fetched earlier.
    Offline,
    /// Steam asked RimHub to slow down; trying again at this time (seconds since 1970).
    Refused { until: u64 },
    /// A source failed, in a sentence a player would understand.
    Failed(String),
}

/// The filters the player set, as `layout.json` keeps them between runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    pub scope: Scope,
    pub sources: Vec<Source>,
    pub unread_only: bool,
    pub since: Since,
}

/// The filters, which rows are open, and what the header says. Only the filters are kept
/// (`Filters`); the rest is for the run.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub scope: Scope,
    /// Only these kinds of item; empty is all.
    pub sources: Vec<Source>,
    pub unread_only: bool,
    pub since: Since,
    /// Ids of rows shown in full.
    pub open: BTreeSet<String>,
    pub notice: Option<Notice>,
    /// When the sources were last asked, seconds since 1970; `None` before the first time.
    pub checked: Option<u64>,
    /// The list of muted mods is unfolded under the header.
    pub muted_open: bool,
    /// The Sources popover in the header is open.
    pub sources_open: bool,
    /// On a stacked (narrow) Hub, the Workshop suggestions are showing instead of the feed.
    pub suggestions: bool,
    /// A fetch is running (the rail says so while nothing is unread).
    pub fetching: bool,
}

impl View {
    /// What `layout.json` keeps. Looking at one mod is a way in from elsewhere, not a setting:
    /// it comes back as the load order.
    pub fn filters(&self) -> Filters {
        Filters {
            scope: match &self.scope {
                Scope::Mod { .. } => Scope::Active,
                other => other.clone(),
            },
            sources: self.sources.clone(),
            unread_only: self.unread_only,
            since: self.since,
        }
    }

    pub fn restore(&mut self, kept: Filters) {
        // A file may say one mod (a hand edit, another build): that is never a setting.
        self.scope = match kept.scope {
            Scope::Mod { .. } => Scope::Active,
            other => other,
        };
        self.sources = kept.sources;
        self.unread_only = kept.unread_only;
        self.since = kept.since;
    }
}

/// What a day's rows are filed under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Today,
    Yesterday,
    EarlierThisWeek,
    /// Year and month.
    Month(i32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Group(Group),
    /// An index into `Hub::items`.
    Item(usize),
}

/// A mod the feed can name: its uid for opening it, and its shown name.
#[derive(Clone, Debug)]
pub struct Named {
    pub uid: u32,
    pub name: String,
    pub active: bool,
}

pub struct Feed {
    pub lines: Vec<Line>,
    /// Folded package id to the installed mod.
    pub names: HashMap<String, Named>,
    /// Unread among them.
    pub unread: usize,
    /// Unread in the Active scope, whatever the filters say: the rail's count.
    pub rail: usize,
    /// Items the filters other than "unread only" would show: tells an empty feed from a
    /// filtered-out one.
    pub matching: usize,
}

/// What a feed was worked out for: the hub's revision, the mods' revision, the day, and when
/// the game was last started (what "since last launch" counts from).
pub type Key = (u64, u64, u64, u64);

/// What decides which items pass.
pub struct Pass {
    scope: Scope,
    mod_key: Option<String>,
    active: HashSet<String>,
    installed: HashSet<String>,
    sources: Vec<Source>,
    cutoff: u64,
}

impl Pass {
    fn new(app: &App, names: &HashMap<String, Named>) -> Pass {
        let v = &app.hub.view;
        let mod_key = match &v.scope {
            Scope::Mod { name } => Some(key_of(app, name).unwrap_or_else(|_| fold(name))),
            _ => None,
        };
        let cutoff = match v.since {
            Since::All => 0,
            Since::Days(n) => super::now().saturating_sub(u64::from(n) * 86_400),
            Since::LastLaunch => app
                .logs
                .history
                .time(crate::launches::Pick::Last)
                .max(app.mod_updates.last_start)
                .unwrap_or(0),
        };
        Pass {
            scope: v.scope.clone(),
            mod_key,
            active: names
                .iter()
                .filter(|(_, n)| n.active)
                .map(|(k, _)| k.clone())
                .collect(),
            installed: names.keys().cloned().collect(),
            sources: v.sources.clone(),
            cutoff,
        }
    }

    /// Whether the filters (all but "unread only") let `item` through.
    pub fn shows(&self, item: &Item) -> bool {
        if !self.sources.is_empty() && !self.sources.contains(&item.source) {
            return false;
        }
        if item.time < self.cutoff {
            return false;
        }
        match (&self.scope, item.mod_key.as_deref()) {
            // RimWorld's own news belongs to every scope but one mod's.
            (Scope::Active | Scope::Installed, None) => true,
            (Scope::Active, Some(key)) => self.active.contains(key),
            (Scope::Installed, Some(key)) => self.installed.contains(key),
            (Scope::Mod { .. }, key) => key.is_some() && key == self.mod_key.as_deref(),
        }
    }
}

fn names(app: &App) -> HashMap<String, Named> {
    let mut out = HashMap::new();
    for (side, active) in [(Side::Inactive, false), (Side::Active, true)] {
        for &uid in app.mods.list(side) {
            if let Some(m) = app.mods.get(uid).filter(|m| !m.id.is_empty()) {
                out.insert(
                    fold(&m.id),
                    Named {
                        uid,
                        name: m.name.clone(),
                        active,
                    },
                );
            }
        }
    }
    out
}

/// The muted mods as (folded package id, shown name), by name. A mod that isn't installed any
/// more shows its package id.
pub fn muted(app: &App) -> Vec<(String, String)> {
    let names = names(app);
    let mut out: Vec<(String, String)> = app
        .hub
        .seen
        .muted
        .iter()
        .map(|key| {
            let name = names
                .get(key)
                .map_or_else(|| key.clone(), |n| n.name.clone());
            (key.clone(), name)
        })
        .collect();
    out.sort_by_key(|(_, name)| name.to_lowercase());
    out
}

/// The filter's predicate as it is now, for "Mark all read".
pub fn pass(app: &App) -> Pass {
    Pass::new(app, &names(app))
}

fn group_of(time: u64, now: u64) -> Group {
    let local = |t: u64| {
        i64::try_from(t)
            .ok()
            .and_then(|t| Local.timestamp_opt(t, 0).single())
            .map(|t| t.date_naive())
    };
    let (Some(day), Some(today)) = (local(time), local(now)) else {
        return Group::Month(1970, 1);
    };
    let ago = today.signed_duration_since(day).num_days();
    match ago {
        i64::MIN..=0 => Group::Today,
        1 => Group::Yesterday,
        2..=6 => Group::EarlierThisWeek,
        _ => Group::Month(day.year(), day.month()),
    }
}

fn build(app: &App) -> Feed {
    let hub = &app.hub;
    let names = names(app);
    let pass = Pass::new(app, &names);
    let now = super::now();
    let mut lines = Vec::new();
    let (mut unread, mut matching) = (0, 0);
    let mut at: Option<Group> = None;
    // Newest first whatever order the store holds: sources add in their own order, and the
    // day groups below need items of a day to sit together.
    let mut order: Vec<usize> = (0..hub.items.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(hub.items[i].time));
    for i in order {
        let item = &hub.items[i];
        if hub.seen.is_muted(item) || !pass.shows(item) {
            continue;
        }
        matching += 1;
        let is_unread = hub.is_unread(item);
        if hub.view.unread_only && !is_unread {
            continue;
        }
        unread += usize::from(is_unread);
        let group = group_of(item.time, now);
        if at != Some(group) {
            at = Some(group);
            lines.push(Line::Group(group));
        }
        lines.push(Line::Item(i));
    }
    let rail = hub
        .items
        .iter()
        .filter(|i| hub.is_unread(i))
        .filter(|i| match i.mod_key.as_deref() {
            None => true,
            Some(key) => names.get(key).is_some_and(|n| n.active),
        })
        .count();
    Feed {
        lines,
        names,
        unread,
        rail,
        matching,
    }
}

/// The feed for what's on screen, worked out again only when something it depends on moved.
pub fn feed(app: &App) -> Rc<Feed> {
    let hub = &app.hub;
    let launch = app
        .logs
        .history
        .time(crate::launches::Pick::Last)
        .max(app.mod_updates.last_start)
        .unwrap_or(0);
    let key: Key = (
        hub.rev.get(),
        app.mods.revision(),
        super::now() / 86_400,
        launch,
    );
    if let Some((k, f)) = &*hub.feed.borrow()
        && *k == key
    {
        return f.clone();
    }
    let made = Rc::new(build(app));
    *hub.feed.borrow_mut() = Some((key, made.clone()));
    made
}

/// Month names as the headings say them, looked up one by one so each language has its own.
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The heading over a day's rows.
pub fn group_title(g: Group) -> String {
    use crate::language::tr;
    match g {
        Group::Today => tr("Today").into(),
        Group::Yesterday => tr("Yesterday").into(),
        Group::EarlierThisWeek => tr("Earlier this week").into(),
        Group::Month(y, m) => {
            let month = MONTHS.get(m as usize - 1).map_or("", |n| tr(n));
            // The year may come first or last, so the language says where each goes.
            tr("{month} {year}")
                .replace("{month}", month)
                .replace("{year}", &y.to_string())
        }
    }
}
