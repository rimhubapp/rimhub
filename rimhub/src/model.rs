//! The mod lists, free of any UI: what a view shows and what a handler changes. Every mod has a
//! stable `uid` (its index in `all`), so rows, selection, drags and undo carry a `u32`, never a
//! name or a clone of the mod.

use crate::players::{Figure, Selected};
use std::collections::{HashMap, HashSet};

use rimstack_core::mods::list::{Category, Mod, SortKey};
use serde::{Deserialize, Serialize};

/// The two lists, in the order `lists` keeps them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Inactive,
    Active,
}

impl Side {
    pub const ALL: [Side; 2] = [Side::Inactive, Side::Active];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn other(self) -> Side {
        match self {
            Side::Inactive => Side::Active,
            Side::Active => Side::Inactive,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Side::Inactive => "inactive",
            Side::Active => "active",
        }
    }
}

/// One line of a shown list: a category heading or a mod.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Header {
        category: Category,
        count: usize,
        collapsed: bool,
    },
    /// A tag's heading inside a category: `first` is the first mod under it (its `sub` is the
    /// tag, its category the heading's), `count` the mods the tag holds in this run.
    Sub {
        first: u32,
        count: usize,
        collapsed: bool,
    },
    Mod(u32),
}

/// What the Issues view lists as needing a look.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub kind: &'static str,
    pub uid: u32,
    pub text: String,
}

impl Problem {
    /// An advisory (a mod not listing the current game) rather than an error that breaks a
    /// game: advisories are summed up in one banner, errors counted in the load order's header.
    pub fn is_advisory(&self) -> bool {
        self.kind == "outdated"
    }
}

/// Both lists and every mod's category: a sort moves mods between categories, and undo puts
/// them back too.
#[derive(Clone, PartialEq)]
struct Snapshot {
    lists: [Vec<u32>; 2],
    categories: Vec<Category>,
}

/// The game the made-up mods are for. An installed game says its own version (`Version.txt`).
const MADE_UP_GAME: (u32, u32) = (1, 6);

/// "1.7.4871 rev600" or "1.7" as `(1, 7)`.
fn major_minor(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.').map(|p| p.trim().parse::<u32>().ok());
    Some((parts.next().flatten()?, parts.next().flatten()?))
}
const UNDO_DEPTH: usize = 100;
/// The filter word that keeps only the mods Find in files' last search found matches in,
/// RimStack's word for it.
pub const IN_SEARCH: &str = "in:search";

/// The id rules and the works-on list name a mod by: its package ID folded (a Workshop copy's
/// `_steam` dropped, as the community's files drop it), or for a made-up mod, which has none,
/// its name folded.
pub fn rule_key(m: &Mod) -> String {
    if m.id.trim().is_empty() {
        rimstack_core::rimworld::id::fold(&m.name)
    } else {
        rimstack_core::rimworld::id::split_steam(&m.id).0
    }
}

/// A player figure's colour: green from 70%, amber from 40%, red below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Good,
    Mixed,
    Bad,
}

impl Verdict {
    pub fn of(f: Figure) -> Verdict {
        match f.percent() {
            70.. => Verdict::Good,
            40.. => Verdict::Mixed,
            _ => Verdict::Bad,
        }
    }
}

/// Under this share a mod that lists the game still gets an amber pill: a patch can break it.
pub const LISTED_BUT_LOW: u32 = 50;

/// Which source decides what a mod's row says about the game version (works-on.md section 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// 1. The mod lists this game (or a newer one): no pill unless players say it is under 50%.
    Lists,
    /// 2. Enough players answered: their figure's pill, whatever the lists say.
    Players,
    /// 3. The works-on list or the player's own mark says it works: green, as before.
    WorksOn,
    /// 4. Nothing says so: amber "not confirmed", as before.
    Unconfirmed,
}

/// What a mod's version claim is made of: the winning level and every source, so Details can
/// show them all when they disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claim<'a> {
    pub level: Level,
    pub figure: Option<Selected<'a>>,
    pub on_list: bool,
    pub marked: bool,
}

impl Claim<'_> {
    /// The player pill a row shows, if any: `(figure, verdict)`.
    pub fn pill(&self) -> Option<(Figure, Verdict)> {
        let figure = self.figure?.figure;
        match self.level {
            Level::Players => Some((figure, Verdict::of(figure))),
            Level::Lists if figure.percent() < LISTED_BUT_LOW => Some((figure, Verdict::Mixed)),
            _ => None,
        }
    }
}

pub fn is_official(m: &Mod) -> bool {
    use rimstack_core::rimworld::official::{LoadRank, load_rank};
    matches!(load_rank(&m.id), LoadRank::Core | LoadRank::Expansion)
}

pub struct Mods {
    all: Vec<Mod>,
    removed: HashSet<u32>,
    /// Mods being unsubscribed: kept out of both lists' rows (and out of the load order) from
    /// the moment the player confirms until Steam's answer, so they vanish at once. A failure
    /// brings them back; success takes them away for good.
    /// `[inactive, active]`; the active list is the load order.
    lists: [Vec<u32>; 2],
    collapsed: [HashSet<Category>; 2],
    /// Tag headings folded away, by side, as RimStack folds them: by category and tag.
    collapsed_subs: [HashSet<(Category, String)>; 2],
    filter: String,
    rows: [Vec<Row>; 2],
    /// Mods on each side the filter lets through.
    matched: [usize; 2],
    /// A list the filter matches nothing in shows nothing rather than all its mods faded.
    hide_left_out: bool,
    /// Which lists are showing all their mods because the filter matches none.
    dimmed: [bool; 2],
    /// The load order as last saved, to say what changed.
    saved: Vec<u32>,
    undo: Vec<Snapshot>,
    /// While a group is open, the state it began from: edits inside it add no undo steps of
    /// their own, and closing it adds one.
    group: Option<Snapshot>,
    /// The redo stack as the group found it, for an abort to put back.
    group_redo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Bumped whenever the rows change, so lazily built rows know to build again.
    revision: u64,
    /// The game version advisories are about: a mod whose newest listed version is older is
    /// outdated.
    game: (u32, u32),
    /// Mods the community's works-on list says run on this game version without listing it
    /// (`rule_key`s): no advisory for them, as RimStack counts them.
    works_on: HashSet<String>,
    /// Mods whose game version warning the player set aside (`rule_key`s, from their notes):
    /// treated as the works-on list treats its mods.
    version_ok: HashSet<String>,
    /// What other players say about the installed mods on this game version (the Player answers
    /// database, when it is on and downloaded).
    players: std::sync::Arc<crate::players::Aggregate>,
    /// The mods with matches in Find in files' last search: what the `in:search` filter keeps,
    /// as RimStack's does.
    searched: HashSet<u32>,
    /// The Steam Workshop database's names, by folded package ID: what a mod that isn't
    /// installed is called and where it is, when the database is downloaded and on.
    workshop_names: std::sync::Arc<rimstack_core::rimworld::workshopdb::Names>,
    /// How the Inactive list is ordered: `None` by category under headings (the default), else
    /// by one of RimStack's keys, flat, each way (`true` is descending).
    inactive_by: Option<(SortKey, bool)>,
    /// The load order *shown* by a column: view only, the order itself never changes (RimStack's
    /// `show_by`). `None` shows it as it loads, under its headings.
    active_by: Option<(SortKey, bool)>,
    /// Sets of mods the app worked out for a filter word or a mark (`is:new`, `has:note`,
    /// `in:list:<name>`, the reference list), by that word. See `crate::filter`.
    marked: HashMap<String, HashSet<u32>>,
    /// Mods on their way out of the library, by why (`recycle`, `unsubscribe`): hidden from
    /// both lists, the filter's counts and `App::find` from the moment the player confirms
    /// until a rescan no longer finds their folder, or the move fails and they come back.
    pending: HashMap<&'static str, HashSet<u32>>,
}

impl Mods {
    pub fn new(active: Vec<Mod>, inactive: Vec<Mod>) -> Self {
        let mut all = Vec::with_capacity(active.len() + inactive.len());
        let mut take = |list: Vec<Mod>| -> Vec<u32> {
            list.into_iter()
                .map(|m| {
                    all.push(m);
                    (all.len() - 1) as u32
                })
                .collect()
        };
        let active = take(active);
        let mut inactive = take(inactive);
        sort_inactive(&all, &mut inactive);
        let mut mods = Mods {
            all,
            removed: HashSet::new(),
            saved: active.clone(),
            lists: [inactive, active],
            collapsed: Default::default(),
            collapsed_subs: Default::default(),
            filter: String::new(),
            rows: Default::default(),
            matched: [0; 2],
            hide_left_out: false,
            dimmed: [false; 2],
            undo: Vec::new(),
            group: None,
            group_redo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            game: MADE_UP_GAME,
            works_on: HashSet::new(),
            version_ok: HashSet::new(),
            players: Default::default(),
            searched: HashSet::new(),
            workshop_names: Default::default(),
            inactive_by: None,
            active_by: None,
            marked: HashMap::new(),
            pending: HashMap::new(),
        };
        mods.refresh();
        mods
    }

    /// Takes the installed game's version ("1.7" or "1.7.4871 rev600"); one that can't be read
    /// keeps the default.
    pub fn set_game(&mut self, version: &str) {
        if let Some(game) = major_minor(version) {
            self.game = game;
        }
    }

    /// The game version advisories are about, as the player reads it ("1.7").
    pub fn current_game(&self) -> String {
        format!("{}.{}", self.game.0, self.game.1)
    }

    /// Whether a mod's newest listed game version is older than the game's: its row shows that
    /// version as a pill.
    pub fn is_outdated(&self, version: &str) -> bool {
        major_minor(version).is_some_and(|v| v < self.game)
    }

    /// Whether `m` gets the "doesn't list this game" advisory: outdated, and not on the
    /// works-on list in use.
    pub fn is_advisory(&self, m: &Mod) -> bool {
        self.is_outdated(&m.latest_game) && !self.trusted(m)
    }

    /// The works-on list or the player says `m` runs on this game version.
    fn trusted(&self, m: &Mod) -> bool {
        let key = rule_key(m);
        self.works_on.contains(&key)
            || (!self.version_ok.is_empty()
                && self
                    .version_ok
                    .contains(&rimstack_core::rimworld::id::fold(&key)))
    }

    /// Whether `m` doesn't list the game but the works-on list says it works on it anyway: its
    /// row shows the version it lists in green instead of amber.
    pub fn works_anyway(&self, m: &Mod) -> bool {
        self.is_outdated(&m.latest_game) && self.trusted(m)
    }

    /// The mods whose game version warning the player set aside (`rule_key`s).
    pub fn set_version_ok(&mut self, keys: HashSet<String>) {
        if keys != self.version_ok {
            self.version_ok = keys;
            self.refresh();
        }
    }

    /// The works-on list in use (empty when it's off or never downloaded); rows show it at once.
    /// The mods a search of their files found matches in; the rows change only when the filter
    /// asks for them (`in:search`).
    pub fn set_searched(&mut self, uids: HashSet<u32>) {
        if uids != self.searched {
            self.searched = uids;
            if self.filter.split_whitespace().any(|w| w == IN_SEARCH) {
                self.refresh();
            }
        }
    }

    pub fn searched(&self) -> &HashSet<u32> {
        &self.searched
    }

    pub fn set_works_on(&mut self, keys: HashSet<String>) {
        if keys != self.works_on {
            self.works_on = keys;
            self.refresh();
        }
    }

    /// The player answers in use (empty when the database is off or never downloaded); rows show
    /// them at once.
    pub fn set_players(&mut self, players: std::sync::Arc<crate::players::Aggregate>) {
        if !std::sync::Arc::ptr_eq(&players, &self.players) {
            self.players = players;
            self.refresh();
        }
    }

    /// What players say about `m` on this game version, when enough of them answered.
    pub fn figure(&self, m: &Mod) -> Option<Selected<'_>> {
        self.players.figure(&rule_key(m), &m.version)
    }

    /// The installed mods' `rule_key`s: what the player answers keep figures for.
    pub fn installed_keys(&self) -> HashSet<String> {
        [Side::Active, Side::Inactive]
            .into_iter()
            .flat_map(|side| self.list(side).iter().copied())
            .filter_map(|u| self.get(u))
            .map(rule_key)
            .collect()
    }

    /// How many mods have a figure from players.
    pub fn players_len(&self) -> usize {
        self.players.len()
    }

    /// Whether the player answers have any data, so "not enough answers yet" can be said.
    pub fn has_players(&self) -> bool {
        !self.players.game.is_empty()
    }

    /// Whether the works-on list itself says `m` runs on this game version.
    pub fn on_works_on(&self, m: &Mod) -> bool {
        self.works_on.contains(&rule_key(m))
    }

    /// Whether the player marked `m` as working on this game version.
    pub fn marked_working(&self, m: &Mod) -> bool {
        !self.version_ok.is_empty()
            && self
                .version_ok
                .contains(&rimstack_core::rimworld::id::fold(&rule_key(m)))
    }

    /// What is known about whether `m` works on this game version, by the order of
    /// works-on.md section 7: informational, never blocks a launch.
    pub fn version_claim(&self, m: &Mod) -> Claim<'_> {
        let figure = self.figure(m);
        let on_list = self.on_works_on(m);
        let marked = self.marked_working(m);
        let level = if !self.is_outdated(&m.latest_game) {
            Level::Lists
        } else if figure.is_some() {
            Level::Players
        } else if on_list || marked {
            Level::WorksOn
        } else {
            Level::Unconfirmed
        };
        Claim {
            level,
            figure,
            on_list,
            marked,
        }
    }

    /// Whether players consider `m` working (a figure of at least 70%): the filter's test.
    pub fn players_say_works(&self, m: &Mod) -> bool {
        self.figure(m)
            .is_some_and(|f| Verdict::of(f.figure) == Verdict::Good)
    }

    /// The Workshop names in use (empty when the database is off or not downloaded).
    pub fn set_workshop_names(
        &mut self,
        names: std::sync::Arc<rimstack_core::rimworld::workshopdb::Names>,
    ) {
        if !std::sync::Arc::ptr_eq(&names, &self.workshop_names) {
            self.workshop_names = names;
            self.refresh();
        }
    }

    /// The Workshop's name and item id for a package ID, as RimStack names a mod that isn't
    /// installed (`describe::missing`).
    pub fn workshop_name(
        &self,
        package_id: &str,
    ) -> Option<&rimstack_core::rimworld::workshopdb::Item> {
        let (key, _) = rimstack_core::rimworld::id::split_steam(package_id);
        self.workshop_names.get(&key)
    }

    /// What a mod that isn't installed is called: its Workshop name when that database knows
    /// the package ID, else the ID itself (RimStack's `describe::missing`).
    pub fn missing_name(&self, package_id: &str) -> String {
        self.workshop_name(package_id)
            .map_or_else(|| package_id.to_string(), |item| item.name.clone())
    }

    pub fn workshop_names_len(&self) -> usize {
        self.workshop_names.len()
    }

    pub fn works_on_len(&self) -> usize {
        self.works_on.len()
    }

    pub fn total(&self) -> usize {
        self.all.len() - self.removed.len()
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Merges any snapshots pushed after `prior_len` down to one step from `prior_len`.
    pub fn squash_undo_since(&mut self, prior_len: usize) {
        while self.undo.len() > prior_len + 1 {
            self.undo.remove(prior_len + 1);
        }
    }

    #[cfg(test)]
    pub(crate) fn set_name(&mut self, uid: u32, name: &str) {
        self.all[uid as usize].name = name.into();
    }

    #[cfg(test)]
    pub(crate) fn set_id(&mut self, uid: u32, id: &str) {
        self.all[uid as usize].id = id.into();
    }

    pub fn get(&self, uid: u32) -> Option<&Mod> {
        self.all
            .get(uid as usize)
            .filter(|_| !self.removed.contains(&uid))
    }

    pub fn list(&self, side: Side) -> &[u32] {
        &self.lists[side.index()]
    }

    pub fn rows(&self, side: Side) -> &[Row] {
        &self.rows[side.index()]
    }

    pub fn matched(&self, side: Side) -> usize {
        self.matched[side.index()]
    }

    /// Whether `side` shows its mods faded: the filter matches none of them.
    pub fn dimmed(&self, side: Side) -> bool {
        self.dimmed[side.index()]
    }

    pub fn set_hide_left_out(&mut self, hide: bool) {
        if hide != self.hide_left_out {
            self.hide_left_out = hide;
            self.refresh();
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Which list `uid` is in and where.
    pub fn place(&self, uid: u32) -> Option<(Side, usize)> {
        Side::ALL.into_iter().find_map(|side| {
            let at = self.lists[side.index()].iter().position(|&u| u == uid)?;
            Some((side, at))
        })
    }

    /// Hides `uids` as on their way out for `why`, replacing what `why` hid before. They leave
    /// the load order in every undo step too, so undo can't bring a mod back whose folder is
    /// going.
    pub fn set_pending(&mut self, why: &'static str, uids: HashSet<u32>) {
        for snapshot in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            let [inactive, active] = &mut snapshot.lists;
            let leaving: Vec<u32> = active
                .iter()
                .copied()
                .filter(|u| uids.contains(u))
                .collect();
            active.retain(|u| !uids.contains(u));
            inactive.extend(leaving);
        }
        if uids.is_empty() {
            self.pending.remove(why);
        } else {
            self.pending.insert(why, uids);
        }
        self.refresh();
    }

    /// The mods `why` hides.
    pub fn pending(&self, why: &str) -> HashSet<u32> {
        self.pending.get(why).cloned().unwrap_or_default()
    }

    /// Whether `uid` is hidden as on its way out, for any reason.
    pub fn is_pending(&self, uid: u32) -> bool {
        self.pending.values().any(|set| set.contains(&uid))
    }

    pub fn set_filter(&mut self, text: &str) {
        let text = text.trim().to_lowercase();
        if text != self.filter {
            self.filter = text;
            self.refresh();
        }
    }

    pub fn toggle_category(&mut self, side: Side, category: Category) {
        let set = &mut self.collapsed[side.index()];
        if !set.remove(&category) {
            set.insert(category);
        }
        self.refresh();
    }

    /// The tags mods in `category` are under, sorted, each once.
    pub fn tags_in(&self, category: Category) -> Vec<String> {
        let tags: std::collections::BTreeSet<&str> = Side::ALL
            .into_iter()
            .flat_map(|side| self.lists[side.index()].iter())
            .filter(|&&u| !self.is_pending(u))
            .map(|&u| &self.all[u as usize])
            .filter(|m| m.category == category && !m.sub.is_empty())
            .map(|m| m.sub.as_str())
            .collect();
        tags.into_iter().map(str::to_owned).collect()
    }

    /// Folds the tag heading over `first` (its mods hide), or opens it again.
    pub fn toggle_sub(&mut self, side: Side, first: u32) {
        let Some(m) = self.all.get(first as usize).filter(|m| !m.sub.is_empty()) else {
            return;
        };
        let key = (m.category, m.sub.clone());
        let set = &mut self.collapsed_subs[side.index()];
        if !set.remove(&key) {
            set.insert(key);
        }
        self.refresh();
    }

    /// Collapses (or opens) every heading on `side`.
    pub fn set_all_collapsed(&mut self, side: Side, collapsed: bool) {
        let set = &mut self.collapsed[side.index()];
        if collapsed {
            set.extend(Category::ALL);
        } else {
            set.clear();
        }
        self.refresh();
    }

    pub fn is_collapsed(&self, side: Side, category: Category) -> bool {
        self.collapsed[side.index()].contains(&category)
    }

    /// Moves `uid` to the other list: into the load order at the end of its category, or back
    /// among the inactive mods in name order.
    pub fn toggle(&mut self, uid: u32) -> Option<Side> {
        let (side, _) = self.place(uid)?;
        self.move_to(uid, side.other(), None);
        Some(side.other())
    }

    /// Puts `uid` on `side`; in the load order, just before `before` when given.
    pub fn move_to(&mut self, uid: u32, side: Side, before: Option<u32>) -> bool {
        let Some((from, at)) = self.place(uid) else {
            return false;
        };
        if from == side && (side == Side::Inactive || before == Some(uid)) {
            return false;
        }
        self.remember();
        self.lists[from.index()].remove(at);
        match side {
            Side::Inactive => {
                let list = &mut self.lists[0];
                list.push(uid);
                sort_inactive(&self.all, list);
            }
            Side::Active => {
                let place = before
                    .and_then(|b| self.lists[1].iter().position(|&u| u == b))
                    .unwrap_or_else(|| self.slot_in_order(uid));
                self.lists[1].insert(place, uid);
            }
        }
        self.refresh();
        true
    }

    /// Activates (and optionally positions before `before`) `uids` in one undo step, or
    /// coalesced into the previous undo snapshot when `coalesce_undo` is true.
    pub fn activate_many_before(
        &mut self,
        uids: &[u32],
        before: Option<u32>,
        keep_order: bool,
        coalesce_undo: bool,
    ) -> bool {
        let mut seen = HashSet::new();
        let ordered: Vec<u32> = uids
            .iter()
            .copied()
            .filter(|&u| self.get(u).is_some() && Some(u) != before && seen.insert(u))
            .collect();
        if ordered.is_empty() {
            return false;
        }
        let anchor_pos = before.and_then(|b| self.lists[1].iter().position(|&u| u == b));
        let will_change = ordered.iter().any(|&u| match self.place(u) {
            Some((Side::Inactive, _)) => true,
            Some((Side::Active, pos)) => anchor_pos.is_some_and(|a| pos > a),
            None => false,
        });
        if !will_change {
            return false;
        }
        if coalesce_undo && !self.undo.is_empty() {
            self.redo.clear();
        } else {
            self.remember();
        }
        if let Some(anchor) = before.filter(|b| self.lists[1].contains(b)) {
            let mut min_pos = 0usize;
            for &u in &ordered {
                let anchor_now = self.lists[1].iter().position(|&x| x == anchor).unwrap();
                match self.place(u) {
                    Some((Side::Inactive, idx)) => {
                        self.lists[0].remove(idx);
                        let at = self
                            .slot_in_order(u)
                            .min(anchor_now)
                            .max(min_pos)
                            .min(anchor_now);
                        self.lists[1].insert(at, u);
                        min_pos = at + 1;
                    }
                    Some((Side::Active, idx)) => {
                        if idx < anchor_now && idx >= min_pos {
                            min_pos = idx + 1;
                        } else {
                            self.lists[1].remove(idx);
                            let anchor_after =
                                self.lists[1].iter().position(|&x| x == anchor).unwrap();
                            let at = self
                                .slot_in_order(u)
                                .min(anchor_after)
                                .max(min_pos)
                                .min(anchor_after);
                            self.lists[1].insert(at, u);
                            min_pos = at + 1;
                        }
                    }
                    None => {}
                }
            }
        } else {
            let mut min_pos = 0usize;
            for &u in &ordered {
                if let Some((Side::Inactive, idx)) = self.place(u) {
                    self.lists[0].remove(idx);
                    let mut at = self.slot_in_order(u);
                    if keep_order {
                        at = at.max(min_pos);
                    }
                    self.lists[1].insert(at, u);
                    min_pos = at + 1;
                } else if let Some((Side::Active, idx)) = self.place(u)
                    && keep_order
                {
                    if idx < min_pos {
                        let moved = self.lists[1].remove(idx);
                        let target = (min_pos - 1).min(self.lists[1].len());
                        self.lists[1].insert(target, moved);
                        min_pos = target + 1;
                    } else {
                        min_pos = min_pos.max(idx + 1);
                    }
                }
            }
        }
        self.refresh();
        true
    }

    /// Deactivates all active mods in `uids` in one undo step.
    pub fn deactivate_many(&mut self, uids: &[u32]) -> bool {
        let set: HashSet<u32> = uids
            .iter()
            .copied()
            .filter(|&u| self.place(u).is_some_and(|(s, _)| s == Side::Active))
            .collect();
        if set.is_empty() {
            return false;
        }
        self.remember();
        self.lists[1].retain(|u| !set.contains(u));
        self.lists[0].extend(set);
        sort_inactive(&self.all, &mut self.lists[0]);
        self.refresh();
        true
    }

    /// Puts `uid` in the load order immediately after `after`.
    pub fn move_after(&mut self, uid: u32, after: u32) -> bool {
        if uid == after {
            return false;
        }
        let Some((from, from_at)) = self.place(uid) else {
            return false;
        };
        let Some((Side::Active, after_at)) = self.place(after) else {
            return false;
        };
        if from == Side::Active && from_at == after_at + 1 {
            return false;
        }
        self.remember();
        self.lists[from.index()].remove(from_at);
        let target = self.lists[1]
            .iter()
            .position(|&u| u == after)
            .map_or(self.lists[1].len(), |p| p + 1);
        self.lists[1].insert(target, uid);
        self.refresh();
        true
    }

    /// Puts `uids` side by side in the load order just before `before` (at the end without it),
    /// in their load order first and then as given, as one undo step: a dragged selection.
    pub fn move_many_before(&mut self, uids: &[u32], before: Option<u32>) -> bool {
        let mut seen = HashSet::new();
        let mut moving: Vec<u32> = uids
            .iter()
            .copied()
            .filter(|&u| self.get(u).is_some() && Some(u) != before && seen.insert(u))
            .collect();
        let at = |u: u32| match self.place(u) {
            Some((Side::Active, at)) => at,
            _ => usize::MAX,
        };
        moving.sort_by_key(|&u| at(u));
        if moving.is_empty() || before.is_some_and(|b| !self.lists[1].contains(&b)) {
            return false;
        }
        let mut after = self.lists[1].clone();
        after.retain(|u| !seen.contains(u));
        let place = before
            .and_then(|b| after.iter().position(|&u| u == b))
            .unwrap_or(after.len());
        after.splice(place..place, moving.iter().copied());
        if after == self.lists[1] {
            return false;
        }
        self.remember();
        self.lists[0].retain(|u| !seen.contains(u));
        self.lists[1] = after;
        self.refresh();
        true
    }

    /// Moves an active mod one place up (`-1`) or down (`1`) in the load order.
    pub fn nudge(&mut self, uid: u32, by: isize) -> bool {
        let Some((Side::Active, at)) = self.place(uid) else {
            return false;
        };
        let to = at as isize + by;
        if to < 0 || to as usize >= self.lists[1].len() {
            return false;
        }
        self.remember();
        self.lists[1].swap(at, to as usize);
        self.refresh();
        true
    }

    /// After the last active mod whose category comes no later than `uid`'s.
    fn slot_in_order(&self, uid: u32) -> usize {
        let category = self.all[uid as usize].category;
        let active = &self.lists[1];
        active
            .iter()
            .rposition(|&u| self.all[u as usize].category <= category)
            .map_or(0, |at| at + 1)
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            lists: self.lists.clone(),
            categories: self.all.iter().map(|m| m.category).collect(),
        }
    }

    fn restore(&mut self, to: Snapshot) -> Snapshot {
        let now = self.snapshot();
        self.lists = to.lists;
        for (m, c) in self.all.iter_mut().zip(to.categories) {
            m.category = c;
        }
        now
    }

    fn remember(&mut self) {
        if self.group.is_some() {
            return;
        }
        self.undo.push(self.snapshot());
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Starts a group of edits that end as one undo step, however full the undo stack is.
    pub fn begin_group(&mut self) {
        self.group = Some(self.snapshot());
        self.group_redo = self.redo.clone();
    }

    /// Ends the group: one undo step if anything changed.
    pub fn end_group(&mut self) {
        let Some(start) = self.group.take() else {
            return;
        };
        let now = self.snapshot();
        if start.lists != now.lists || start.categories != now.categories {
            self.undo.push(start);
            if self.undo.len() > UNDO_DEPTH {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.group_redo.clear();
    }

    /// Ends the group and puts back what it started from, leaving undo and redo as they were.
    pub fn abort_group(&mut self) {
        if let Some(start) = self.group.take() {
            self.restore(start);
            self.redo = std::mem::take(&mut self.group_redo);
            self.refresh();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(before) = self.undo.pop() else {
            return false;
        };
        let now = self.restore(before);
        self.redo.push(now);
        self.refresh();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop() else {
            return false;
        };
        let now = self.restore(after);
        self.undo.push(now);
        self.refresh();
        true
    }

    /// Mods that joined or left the load order, plus moves, since the last save.
    pub fn changes(&self) -> usize {
        let now: HashSet<u32> = self.lists[1].iter().copied().collect();
        let then: HashSet<u32> = self.saved.iter().copied().collect();
        let joined_or_left = now.symmetric_difference(&then).count();
        let kept_now: Vec<u32> = self.lists[1]
            .iter()
            .copied()
            .filter(|u| then.contains(u))
            .collect();
        // Moved: those outside the longest run that kept its order, so one mod dragged to the
        // top is one change, not a shift of every mod below it.
        let was_at: std::collections::HashMap<u32, usize> = self
            .saved
            .iter()
            .copied()
            .enumerate()
            .map(|(i, u)| (u, i))
            .collect();
        let places: Vec<usize> = kept_now.iter().map(|u| was_at[u]).collect();
        joined_or_left + places.len() - longest_rising(&places)
    }

    /// Package IDs of the load order, in order, for `ModsConfig.xml`; a folder that isn't a
    /// readable mod has none and is left out.
    pub fn active_ids(&self) -> Vec<String> {
        self.lists[1]
            .iter()
            .map(|&u| self.all[u as usize].id.clone())
            .filter(|id| !id.is_empty())
            .collect()
    }

    /// Replaces the load order with `order` (the same mods, rearranged), with the categories a
    /// sort settled on, as one step undo takes back.
    pub fn set_active_order(&mut self, order: Vec<u32>, categories: &[(u32, Category)]) -> bool {
        let mut same: Vec<u32> = order.clone();
        let mut now = self.lists[1].clone();
        same.sort_unstable();
        now.sort_unstable();
        if same != now {
            return false;
        }
        self.remember();
        for &(uid, category) in categories {
            if let Some(m) = self.all.get_mut(uid as usize) {
                m.category = category;
            }
        }
        self.lists[1] = order;
        self.refresh();
        true
    }

    /// Puts the load order back as it was last saved; undo takes that back.
    pub fn revert(&mut self) -> bool {
        if self.changes() == 0 {
            return false;
        }
        self.remember();
        let saved = self.saved.clone();
        let keep: HashSet<u32> = saved.iter().copied().collect();
        let leaving: Vec<u32> = self.lists[1]
            .iter()
            .copied()
            .filter(|u| !keep.contains(u))
            .collect();
        self.lists[0].retain(|u| !keep.contains(u));
        self.lists[0].extend(leaving);
        sort_inactive(&self.all, &mut self.lists[0]);
        self.lists[1] = saved;
        self.refresh();
        true
    }

    /// Adds a mod that was just installed, among the inactive ones. Undo never takes it out of
    /// the lists: every kept snapshot learns of it too.
    pub fn add_installed(&mut self, m: Mod) -> u32 {
        self.all.push(m);
        let uid = (self.all.len() - 1) as u32;
        self.lists[0].push(uid);
        sort_inactive(&self.all, &mut self.lists[0]);
        for snapshot in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            snapshot.lists[0].push(uid);
            sort_inactive(&self.all, &mut snapshot.lists[0]);
        }
        self.refresh();
        uid
    }

    /// Hides mods from both lists' rows until `unhide` or `forget`; any in the load order leave
    /// it (the caller makes that its own undo step first, with `deactivate_many`).
    pub fn hide(&mut self, uids: &[u32]) {
        let before = self.pending("unsubscribe");
        let known: Vec<u32> = uids
            .iter()
            .copied()
            .filter(|&u| self.get(u).is_some())
            .collect();
        let mut hidden = before.clone();
        hidden.extend(known);
        if hidden != before {
            self.pending.insert("unsubscribe", hidden);
            self.refresh();
        }
    }

    /// Shows hidden mods again, among the inactive ones.
    pub fn unhide(&mut self, uids: &[u32]) {
        let before = self.pending("unsubscribe");
        let mut hidden = before.clone();
        hidden.retain(|uid| !uids.contains(uid));
        if hidden != before {
            self.pending.insert("unsubscribe", hidden);
            self.refresh();
        }
    }

    pub fn is_hidden(&self, uid: u32) -> bool {
        self.is_pending(uid)
    }

    /// Takes mods out of the lists for good, and out of every undo step: what a library read
    /// again does for a folder that's gone, for mods that have no folder (made-up ones).
    pub fn forget(&mut self, uids: &[u32]) {
        let gone: HashSet<u32> = uids.iter().copied().collect();
        if gone.is_empty() {
            return;
        }
        for list in self
            .lists
            .iter_mut()
            .chain(self.undo.iter_mut().flat_map(|s| s.lists.iter_mut()))
            .chain(self.redo.iter_mut().flat_map(|s| s.lists.iter_mut()))
        {
            list.retain(|u| !gone.contains(u));
        }
        self.saved.retain(|u| !gone.contains(u));
        for set in self.pending.values_mut() {
            set.retain(|u| !gone.contains(u));
        }
        self.removed.extend(gone);
        self.refresh();
    }

    /// Puts your notes' tags on mods (`uid`, tags), so rows and the filter know them.
    pub fn set_tags(&mut self, tags: &[(u32, Vec<String>)]) {
        let mut changed = false;
        for (uid, tags) in tags {
            if let Some(m) = self.all.get_mut(*uid as usize)
                && m.tags != *tags
            {
                m.sub = tags.first().cloned().unwrap_or_default();
                m.tags = tags.clone();
                changed = true;
            }
        }
        if changed {
            self.refresh();
        }
    }

    /// Reconcile fresh rows by folder so the UI and undo history can keep using their UIDs.
    pub fn refresh_installed(
        &mut self,
        old: &rimstack_core::mods::library::Library,
        fresh: &rimstack_core::mods::library::Library,
        saved_ids: &[String],
        use_disk: bool,
    ) {
        let key = |library: &rimstack_core::mods::library::Library, m: &Mod| match m
            .installed
            .and_then(|id| library.get(id))
        {
            Some(installed) => Ok(installed.path.clone()),
            None => Err(rimstack_core::rimworld::id::fold(&m.id)),
        };
        let mut previous = HashMap::<_, Vec<u32>>::new();
        for &uid in self.lists.iter().flatten().rev() {
            previous
                .entry(key(old, &self.all[uid as usize]))
                .or_default()
                .push(uid);
        }
        let current = self.active_ids();
        let saved = fresh.arrange(saved_ids);
        let pending = fresh.arrange(&current);
        let facts: HashMap<_, _> = fresh
            .active
            .iter()
            .chain(&fresh.inactive)
            .filter_map(|m| Some((m.installed?, (m.updated, m.size))))
            .collect();
        let mut by_key = HashMap::<_, Vec<u32>>::new();
        let mut present = HashSet::new();
        let mut add =
            |mut m: Mod, present: &mut HashSet<u32>, by_key: &mut HashMap<_, Vec<u32>>| {
                let identity = key(fresh, &m);
                let existing = previous.get_mut(&identity).and_then(Vec::pop).or_else(|| {
                    // A pending active entry can lose its folder or gain one after a download.
                    let id = rimstack_core::rimworld::id::fold(&m.id);
                    let candidates = if m.installed.is_some() {
                        previous.get_mut(&Err(id))
                    } else {
                        previous.values_mut().find(|uids| {
                            uids.last().is_some_and(|&uid| {
                                rimstack_core::rimworld::id::fold(&self.all[uid as usize].id) == id
                            })
                        })
                    };
                    candidates.and_then(Vec::pop)
                });
                if let Some(&(updated, size)) = m.installed.and_then(|id| facts.get(&id)) {
                    m.updated = updated;
                    m.size = size;
                }
                let uid = if let Some(uid) = existing {
                    let before = &self.all[uid as usize];
                    m.tags = before.tags.clone();
                    if before.chosen || !before.held_by.is_empty() {
                        m.category = before.category;
                        m.filed = before.filed;
                        m.chosen = before.chosen;
                        m.held_by = before.held_by.clone();
                    }
                    self.all[uid as usize] = m;
                    uid
                } else {
                    let uid = self.all.len() as u32;
                    self.all.push(m);
                    uid
                };
                present.insert(uid);
                by_key.entry(identity).or_default().push(uid);
                uid
            };
        let active: Vec<_> = pending
            .active
            .into_iter()
            .map(|m| add(m, &mut present, &mut by_key))
            .collect();
        let mut inactive: Vec<_> = pending
            .inactive
            .into_iter()
            .map(|m| add(m, &mut present, &mut by_key))
            .collect();
        let mut occurrences = HashMap::new();
        let mut baseline = Vec::new();
        for m in saved.active {
            let identity = key(fresh, &m);
            let at = occurrences.entry(identity.clone()).or_insert(0);
            let uid = match by_key.get(&identity).and_then(|uids| uids.get(*at)) {
                Some(&uid) => uid,
                None => {
                    let uid = add(m, &mut present, &mut by_key);
                    inactive.push(uid);
                    uid
                }
            };
            *at += 1;
            baseline.push(uid);
        }
        self.lists = [inactive, active];
        self.saved = baseline;
        self.removed.extend(previous.into_values().flatten());
        // A folder found again stays hidden; one gone has finished leaving.
        for set in self.pending.values_mut() {
            set.retain(|uid| present.contains(uid));
        }
        self.pending.retain(|_, set| !set.is_empty());
        for snapshot in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            snapshot
                .lists
                .iter_mut()
                .for_each(|list| list.retain(|uid| present.contains(uid)));
            let seen: HashSet<_> = snapshot.lists.iter().flatten().copied().collect();
            snapshot.lists[0].extend(present.difference(&seen).copied());
        }
        if use_disk {
            self.replace_active(self.saved.clone());
        }
        self.set_game(&fresh.game_version);
        self.refresh();
    }

    pub fn mark_saved(&mut self, order: Vec<u32>) {
        self.saved = order;
    }

    /// Active mods per category, in category order, for the overview.
    pub fn category_counts(&self, side: Side) -> Vec<(Category, usize)> {
        let mut counts: Vec<(Category, usize)> = Vec::new();
        for &uid in &self.lists[side.index()] {
            let category = self.all[uid as usize].category;
            match counts.iter_mut().find(|(c, _)| *c == category) {
                Some((_, n)) => *n += 1,
                None => counts.push((category, 1)),
            }
        }
        counts.sort_by_key(|(c, _)| *c);
        counts
    }

    /// What needs a look in the load order: mods not updated for a current game version, the
    /// game, a DLC or a loader loading after content, and names that appear twice.
    pub fn problems(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        let active = &self.lists[1];
        let mut highest: Option<Category> = None;
        let mut names: HashSet<String> = HashSet::new();
        for &uid in active {
            let m = &self.all[uid as usize];
            if self.is_advisory(m) {
                out.push(Problem {
                    kind: "outdated",
                    uid,
                    text: crate::tr!("{} lists RimWorld {} at most", m.name, m.latest_game),
                });
            }
            // A category is enough to flag a late loader, but it cannot establish a DLC rule.
            if let Some(h) = highest
                && !is_official(m)
                && m.category <= Category::Game
                && h >= Category::Content
            {
                out.push(Problem {
                    kind: "order",
                    uid,
                    text: crate::tr!(
                        "{} ({}) loads after {}",
                        m.name,
                        crate::language::tr(m.category.label()),
                        crate::language::tr(h.label())
                    ),
                });
            }
            highest = Some(highest.map_or(m.category, |h| h.max(m.category)));
            if !names.insert(m.name.to_lowercase()) {
                out.push(Problem {
                    kind: "duplicate",
                    uid,
                    text: crate::tr!("{} is active twice", m.name),
                });
            }
        }
        out
    }

    /// Makes `order` (distinct mods) the load order and every other mod inactive, as one step
    /// undo takes back: loading a list.
    pub fn replace_active(&mut self, order: Vec<u32>) -> bool {
        if order == self.lists[1] || order.iter().any(|&u| self.get(u).is_none()) {
            return false;
        }
        self.remember();
        let keep: HashSet<u32> = order.iter().copied().collect();
        let mut inactive: Vec<u32> = self
            .lists
            .iter()
            .flatten()
            .copied()
            .filter(|u| !keep.contains(u))
            .collect();
        sort_inactive(&self.all, &mut inactive);
        self.lists = [inactive, order];
        self.refresh();
        true
    }

    /// Opens the heading `uid` sits under, so its row shows; its side and row, unless the filter
    /// hides it.
    pub fn reveal(&mut self, uid: u32) -> Option<(Side, usize)> {
        let (side, _) = self.place(uid)?;
        let category = self.all[uid as usize].category;
        let tag = (category, self.all[uid as usize].sub.clone());
        // `|` not `||`: both folds open, so the row shows.
        if self.collapsed[side.index()].remove(&category)
            | self.collapsed_subs[side.index()].remove(&tag)
        {
            self.refresh();
        }
        // A list shown faded holds mods the filter leaves out: not showing, as far as going to
        // one is concerned.
        if self.dimmed[side.index()] {
            return None;
        }
        let at = self.rows[side.index()]
            .iter()
            .position(|r| *r == Row::Mod(uid))?;
        Some((side, at))
    }

    /// The load order as last saved.
    pub fn saved(&self) -> &[u32] {
        &self.saved
    }

    /// Hands over a set worked out by the app for `word` (see `crate::filter`); the rows change
    /// when it differs from the one held.
    pub fn set_marked(&mut self, word: &str, uids: HashSet<u32>) {
        if self.marked.get(word) == Some(&uids) {
            return;
        }
        if uids.is_empty() {
            self.marked.remove(word);
        } else {
            self.marked.insert(word.to_string(), uids);
        }
        self.refresh();
    }

    pub fn is_marked(&self, word: &str, uid: u32) -> bool {
        self.marked.get(word).is_some_and(|set| set.contains(&uid))
    }

    pub fn marked_count(&self, word: &str) -> usize {
        self.marked.get(word).map_or(0, HashSet::len)
    }

    pub fn inactive_by(&self) -> Option<(SortKey, bool)> {
        self.inactive_by
    }

    /// Orders the Inactive list by `order` (`None`: by category, under headings).
    pub fn set_inactive_by(&mut self, order: Option<(SortKey, bool)>) {
        if order != self.inactive_by {
            self.inactive_by = order;
            self.refresh();
        }
    }

    pub fn active_by(&self) -> Option<(SortKey, bool)> {
        self.active_by
    }

    pub fn set_active_by(&mut self, order: Option<(SortKey, bool)>) {
        if order != self.active_by {
            self.active_by = order;
            self.refresh();
        }
    }

    /// Changes what's known about the installed mods (load times, sizes, dates): `learn` says
    /// whether it changed a mod, and the rows are rebuilt only if any did.
    pub fn learn(&mut self, mut learn: impl FnMut(u32, &mut Mod) -> bool) {
        let mut changed = false;
        for (uid, m) in self.all.iter_mut().enumerate() {
            changed |= learn(uid as u32, m);
        }
        if changed {
            self.refresh();
        }
    }

    /// Rebuilds both sides' rows: headings for each run of a category, hiding collapsed runs'
    /// mods and anything the filter leaves out.
    fn refresh(&mut self) {
        self.revision += 1;
        // A hidden mod never sits in the load order, whatever undo or a library read put back.
        if self.lists[1].iter().any(|u| self.is_pending(*u)) {
            let (out, kept): (Vec<u32>, Vec<u32>) =
                self.lists[1].iter().partition(|u| self.is_pending(**u));
            self.lists[1] = kept;
            self.lists[0].extend(out);
        }
        crate::inactive::arrange(&self.all, &mut self.lists[0], self.inactive_by);
        let filter = crate::filter::Filter::parse(&self.filter);
        let worked = crate::filter::Worked::of(&filter, self);
        let admits = |side: Side, u: u32, all: bool| {
            !self.is_pending(u)
                && (all
                    || filter.is_empty()
                    || filter.admits(u, &self.all[u as usize], side, self, &worked))
        };
        // `all` takes no notice of the filter: what a list it matches nothing in shows, faded.
        let build = |side: Side, all: bool| {
            let mut rows = Vec::new();
            let mut matched = 0;
            let list = &self.lists[side.index()];
            // Column orders arrange a copy so the load order itself stays as it is.
            let by = match side {
                Side::Inactive => self.inactive_by,
                Side::Active => self.active_by,
            };
            let mut gathered = Vec::new();
            let runs = if let Some((key, _)) = by {
                gathered.extend(list.iter().copied().filter(|&u| admits(side, u, all)));
                if key != SortKey::Group {
                    if side == Side::Active {
                        crate::inactive::arrange(&self.all, &mut gathered, by);
                    }
                    matched = gathered.len();
                    rows.extend(gathered.into_iter().map(Row::Mod));
                    return (rows, matched);
                }
                self.gather_groups(&mut gathered);
                &gathered
            } else {
                // In load order a filtered-out category still separates consecutive runs.
                list
            };
            let category_of = |u: u32| self.all[u as usize].category;
            for run in runs.chunk_by(|&a, &b| category_of(a) == category_of(b)) {
                let category = category_of(run[0]);
                let visible: Vec<_> = run
                    .iter()
                    .copied()
                    .filter(|&u| by.is_some() || admits(side, u, all))
                    .collect();
                if visible.is_empty() {
                    continue;
                }
                matched += visible.len();
                let collapsed = self.is_collapsed(side, category);
                rows.push(Row::Header {
                    category,
                    count: visible.len(),
                    collapsed,
                });
                if !collapsed {
                    self.push_with_subs(side, category, &visible, &mut rows);
                }
            }
            (rows, matched)
        };
        let mut built: [(Vec<Row>, usize); 2] = Default::default();
        let mut dimmed = [false; 2];
        for side in Side::ALL {
            let (mut rows, matched) = build(side, false);
            if matched == 0 && !filter.is_empty() && !self.hide_left_out {
                rows = build(side, true).0;
                dimmed[side.index()] = !rows.is_empty();
            }
            built[side.index()] = (rows, matched);
        }
        self.dimmed = dimmed;
        for side in Side::ALL {
            let (rows, matched) = std::mem::take(&mut built[side.index()]);
            self.rows[side.index()] = rows;
            self.matched[side.index()] = matched;
        }
    }

    /// As in RimStack, untagged mods come first within each category, then tags in order of
    /// first appearance. The stable sort keeps the load order within each group.
    fn gather_groups(&self, shown: &mut [u32]) {
        let group = |u: u32| {
            let m = &self.all[u as usize];
            (m.category, m.sub.as_str())
        };
        let mut first_at = HashMap::new();
        for (at, &u) in shown.iter().enumerate() {
            first_at.entry(group(u)).or_insert(at);
        }
        shown.sort_by_cached_key(|&u| {
            let key = group(u);
            (key.0, !key.1.is_empty(), first_at[&key])
        });
    }

    /// One category's shown mods, each run under the same tag put under a tag heading (as
    /// RimStack does): the load order's own order is never changed, only headed.
    fn push_with_subs(&self, side: Side, category: Category, shown: &[u32], rows: &mut Vec<Row>) {
        let mut at = 0;
        while at < shown.len() {
            let tag = &self.all[shown[at] as usize].sub;
            let count = shown[at..]
                .iter()
                .take_while(|&&u| self.all[u as usize].sub == *tag)
                .count();
            let collapsed = !tag.is_empty()
                && self.collapsed_subs[side.index()].contains(&(category, tag.clone()));
            if !tag.is_empty() {
                rows.push(Row::Sub {
                    first: shown[at],
                    count,
                    collapsed,
                });
            }
            if !collapsed {
                rows.extend(shown[at..at + count].iter().copied().map(Row::Mod));
            }
            at += count;
        }
    }
}

/// The length of the longest strictly rising subsequence (patience sorting).
fn longest_rising(values: &[usize]) -> usize {
    let mut tails: Vec<usize> = Vec::new();
    for &v in values {
        let at = tails.partition_point(|&t| t < v);
        if at == tails.len() {
            tails.push(v);
        } else {
            tails[at] = v;
        }
    }
    tails.len()
}

fn sort_inactive(all: &[Mod], list: &mut [u32]) {
    list.sort_by_cached_key(|&u| {
        let m = &all[u as usize];
        (m.category, m.name.to_lowercase())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimstack_core::mods::demo;

    fn mods() -> Mods {
        Mods::new(demo::generate(40), demo::generate(60))
    }

    #[test]
    fn activating_lands_at_the_end_of_its_category_and_undo_puts_it_back() {
        let mut m = mods();
        let uid = m.list(Side::Inactive)[0];
        let category = m.get(uid).unwrap().category;
        assert_eq!(m.toggle(uid), Some(Side::Active));
        let (side, at) = m.place(uid).unwrap();
        assert_eq!(side, Side::Active);
        let active = m.list(Side::Active);
        assert!(
            active[..at]
                .iter()
                .all(|&u| m.get(u).unwrap().category <= category)
        );
        assert!(
            active[at + 1..]
                .iter()
                .all(|&u| m.get(u).unwrap().category > category)
        );
        assert_eq!(m.changes(), 1);
        assert!(m.undo());
        assert_eq!(m.place(uid).unwrap().0, Side::Inactive);
        assert_eq!(m.changes(), 0);
        assert!(m.redo());
        assert_eq!(m.place(uid).unwrap().0, Side::Active);
    }

    #[test]
    fn the_filter_narrows_rows_and_keeps_headings_only_for_matches() {
        let mut m = mods();
        let total = m.matched(Side::Active);
        m.set_filter("fluffy");
        assert!(m.matched(Side::Active) < total);
        for row in m.rows(Side::Active) {
            if let Row::Mod(uid) = row {
                assert!(
                    m.get(*uid)
                        .unwrap()
                        .author
                        .to_lowercase()
                        .contains("fluffy")
                );
            }
        }
    }

    #[test]
    fn collapsing_a_category_hides_its_mods_but_keeps_its_heading() {
        let mut m = mods();
        let Row::Header { category, .. } = m.rows(Side::Active)[0] else {
            panic!("a heading first")
        };
        m.toggle_category(Side::Active, category);
        assert!(matches!(
            m.rows(Side::Active)[0],
            Row::Header {
                collapsed: true,
                ..
            }
        ));
        assert!(matches!(m.rows(Side::Active)[1], Row::Header { .. }));
    }

    #[test]
    fn group_view_gathers_tags_within_categories_in_load_order() {
        let mut app = crate::app::App::demo();
        let order = app.mods.list(Side::Active).to_vec();
        let category = |u| app.mods.get(u).unwrap().category;
        let run = order
            .chunk_by(|&a, &b| category(a) == category(b))
            .find(|run| run.len() >= 3)
            .unwrap();
        let (a, b, c) = (run[0], run[1], run[2]);
        app.mods.set_tags(&[
            (a, vec!["Tweaks".into()]),
            (b, vec!["Extras".into()]),
            (c, vec!["Tweaks".into()]),
        ]);
        app.apply(&crate::app::Action::ActiveOrder { by: "group".into() })
            .unwrap();
        assert_eq!(app.mods.list(Side::Active), order);
        let rows = app.mods.rows(Side::Active);
        assert!(rows.windows(5).any(|run| matches!(
            run,
            [Row::Sub { count: 2, first, .. }, Row::Mod(x), Row::Mod(y),
             Row::Sub { count: 1, .. }, Row::Mod(z)]
                if (*first, *x, *y, *z) == (a, a, c, b)
        )));
    }

    #[test]
    fn only_versions_before_the_current_game_are_outdated() {
        let mut m = mods();
        assert!(m.is_outdated("1.5") && m.is_outdated("1.4"));
        assert!(!m.is_outdated("1.6") && !m.is_outdated("1.9") && !m.is_outdated(""));
        // An installed 1.7 makes 1.6 mods outdated too, as RimStack counts them.
        m.set_game("1.7.4871 rev600");
        assert_eq!(m.current_game(), "1.7");
        assert!(m.is_outdated("1.6") && !m.is_outdated("1.7"));
        m.set_game("not a version");
        assert_eq!(m.current_game(), "1.7");
    }

    #[test]
    fn a_mod_the_works_on_list_names_is_no_advisory() {
        let mut m = mods();
        let outdated: Vec<u32> = m
            .list(Side::Active)
            .iter()
            .copied()
            .filter(|&u| m.is_outdated(&m.get(u).unwrap().latest_game))
            .collect();
        let before = m.problems().iter().filter(|p| p.is_advisory()).count();
        assert_eq!(before, outdated.len());
        let trusted = rule_key(m.get(outdated[0]).unwrap());
        let revision = m.revision();
        m.set_works_on(HashSet::from([trusted]));
        assert!(
            m.revision() > revision,
            "rows rebuild to turn the pill green"
        );
        let after = m.problems().iter().filter(|p| p.is_advisory()).count();
        assert_eq!(after, before - 1);
        assert!(!m.is_advisory(m.get(outdated[0]).unwrap()));
        assert!(m.is_advisory(m.get(outdated[1]).unwrap()));
        assert!(m.works_anyway(m.get(outdated[0]).unwrap()), "shown green");
        assert!(!m.works_anyway(m.get(outdated[1]).unwrap()), "still amber");
    }

    fn players(
        game: &str,
        min: u32,
        figures: &[(String, u32, u32)],
    ) -> std::sync::Arc<crate::players::Aggregate> {
        let mods: serde_json::Map<String, serde_json::Value> = figures
            .iter()
            .map(|(key, yes, total)| {
                (
                    key.clone(),
                    serde_json::json!({
                        "overall": [yes, total, "2026-09-02"], "recent": null, "versions": {}
                    }),
                )
            })
            .collect();
        let file = serde_json::json!({
            "schema": crate::players::SCHEMA, "game": game, "recent_days": 90,
            "min_answers": min, "mods": mods,
        });
        std::sync::Arc::new(crate::players::parse(file.to_string().as_bytes(), game, None).unwrap())
    }

    /// One mod listing the game and one that doesn't, to put every source on.
    fn listed_and_old(m: &Mods) -> (u32, u32) {
        let active = m.list(Side::Active).to_vec();
        let old = active
            .iter()
            .copied()
            .find(|&u| m.is_outdated(&m.get(u).unwrap().latest_game))
            .unwrap();
        let new = active
            .iter()
            .copied()
            .find(|&u| !m.is_outdated(&m.get(u).unwrap().latest_game))
            .unwrap();
        (old, new)
    }

    #[test]
    fn the_version_claim_follows_the_precedence_table() {
        let mut m = mods();
        let (old, new) = listed_and_old(&m);
        let (old_key, new_key) = (rule_key(m.get(old).unwrap()), rule_key(m.get(new).unwrap()));
        fn claim(m: &Mods, u: u32) -> Claim<'_> {
            m.version_claim(m.get(u).unwrap())
        }
        // Level 4: nothing says it works (amber, as before). Level 1: it lists the game.
        assert_eq!(claim(&m, old).level, Level::Unconfirmed);
        assert_eq!(claim(&m, new).level, Level::Lists);
        assert_eq!(claim(&m, new).pill(), None);
        // Level 3: the works-on list, and the player's own mark.
        m.set_works_on(HashSet::from([old_key.clone()]));
        assert_eq!(claim(&m, old).level, Level::WorksOn);
        assert!(claim(&m, old).on_list);
        m.set_works_on(HashSet::new());
        m.set_version_ok(HashSet::from([old_key.clone()]));
        assert_eq!(claim(&m, old).level, Level::WorksOn);
        assert!(claim(&m, old).marked && !claim(&m, old).on_list);
        m.set_version_ok(HashSet::new());

        // Level 2: a player figure wins, with its colour by share: 70 green, 40 amber, below red.
        let at = |yes, total| {
            let f = Figure { yes, total };
            (f, Verdict::of(f))
        };
        for (yes, total, verdict) in [
            (10, 12, Verdict::Good),
            (7, 10, Verdict::Good),
            (69, 100, Verdict::Mixed),
            (4, 10, Verdict::Mixed),
            (39, 100, Verdict::Bad),
            (1, 10, Verdict::Bad),
        ] {
            m.set_players(players("1.6", 3, &[(old_key.clone(), yes, total)]));
            let c = claim(&m, old);
            assert_eq!(
                (c.level, c.pill()),
                (Level::Players, Some((c.figure.unwrap().figure, verdict)))
            );
            assert_eq!(at(yes, total).1, verdict);
        }
        // List against figure: the figure's pill wins, and both sources stay known for Details.
        m.set_works_on(HashSet::from([old_key.clone()]));
        m.set_players(players("1.6", 3, &[(old_key.clone(), 1, 10)]));
        let c = claim(&m, old);
        assert_eq!(c.level, Level::Players);
        assert!(c.on_list);
        assert_eq!(c.pill().map(|p| p.1), Some(Verdict::Bad));

        // Level 1 with a figure: no pill from 50% up, an amber one below it.
        m.set_players(players("1.6", 3, &[(new_key.clone(), 5, 10)]));
        assert_eq!(claim(&m, new).pill(), None);
        m.set_players(players("1.6", 3, &[(new_key.clone(), 49, 100)]));
        assert_eq!(claim(&m, new).pill().map(|p| p.1), Some(Verdict::Mixed));
        assert_eq!(claim(&m, new).level, Level::Lists);
    }

    #[test]
    fn a_figure_under_the_files_threshold_is_hidden() {
        let mut m = mods();
        let (old, _) = listed_and_old(&m);
        let key = rule_key(m.get(old).unwrap());
        let percent = |m: &Mods| m.figure(m.get(old).unwrap()).map(|f| f.figure.percent());
        m.set_players(players("1.6", 3, &[(key.clone(), 2, 2)]));
        assert_eq!(percent(&m), None, "N = 2 is under 3");
        m.set_players(players("1.6", 3, &[(key.clone(), 2, 3)]));
        assert_eq!(percent(&m), Some(67));
        // The file's threshold is the one that counts.
        m.set_players(players("1.6", 5, &[(key.clone(), 3, 4)]));
        assert_eq!(percent(&m), None);
        assert_eq!(
            m.version_claim(m.get(old).unwrap()).level,
            Level::Unconfirmed
        );
    }

    fn golden_players() -> std::sync::Arc<crate::players::Aggregate> {
        let file = include_bytes!("../tests/fixtures/reports/aggregate-1.6.json");
        std::sync::Arc::new(crate::players::parse(file, "1.6", None).unwrap())
    }

    #[test]
    fn the_version_claim_uses_the_installed_version_then_recent_then_overall() {
        use crate::players::Basis;
        let mut m = mods();
        let (uid, _) = listed_and_old(&m);
        let mut installed = m.get(uid).unwrap().clone();
        m.set_players(golden_players());
        for (id, version, basis, percent, date) in [
            (
                "madeup.roads",
                "  2.\t3 ",
                Basis::Version("2.3"),
                83,
                "2026-12-03",
            ),
            ("madeup.walls", "3.0", Basis::Recent(90), 56, "2026-12-03"),
            ("madeup.murals", "1.4", Basis::Overall, 90, "2026-10-03"),
            ("madeup.zoning", "", Basis::Recent(90), 50, "2026-12-03"),
            ("madeup.roads", "9.9", Basis::Recent(90), 63, "2026-12-05"),
        ] {
            installed.id = id.into();
            installed.version = version.into();
            let chosen = m.version_claim(&installed).figure.unwrap();
            assert_eq!(
                (chosen.basis, chosen.figure.percent()),
                (basis, percent),
                "{id}"
            );
            assert_eq!(chosen.date.to_string(), date);
        }
    }

    #[test]
    fn a_local_mark_keeps_the_players_red_pill() {
        let mut m = mods();
        let (uid, _) = listed_and_old(&m);
        let mut installed = m.get(uid).unwrap().clone();
        installed.id = "madeup.lights".into();
        installed.version = "2.3".into();
        m.set_version_ok(HashSet::from([installed.id.clone()]));
        m.set_players(golden_players());
        let claim = m.version_claim(&installed);
        assert!(claim.marked);
        assert_eq!(claim.level, Level::Players);
        assert_eq!(
            claim.pill(),
            Some((Figure { yes: 5, total: 13 }, Verdict::Bad))
        );
    }

    #[test]
    fn the_players_ok_filter_uses_the_chosen_figure() {
        let mut m = mods();
        let (old, new) = listed_and_old(&m);
        m.learn(|uid, row| {
            let (id, version) = match uid {
                u if u == old => ("madeup.roads", "2.3"),
                u if u == new => ("madeup.zoning", ""),
                _ => return false,
            };
            row.id = id.into();
            row.version = version.into();
            true
        });
        m.set_players(golden_players());
        m.set_hide_left_out(true);
        m.set_filter(crate::filter::PLAYERS_OK);
        let shown = |m: &Mods| {
            m.rows(Side::Active)
                .iter()
                .filter_map(|r| match r {
                    Row::Mod(u) => Some(*u),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&m), vec![old]);
        m.learn(|uid, row| {
            if uid != old {
                return false;
            }
            row.version = "9.9".into();
            true
        });
        assert!(shown(&m).is_empty());
    }

    #[test]
    fn a_rule_key_is_the_folded_package_id_or_a_made_up_mod_s_name() {
        let mut one = rimstack_core::mods::demo::generate(1).pop().unwrap();
        one.name = "Big Mod".into();
        assert_eq!(rule_key(&one), "big mod");
        one.id = "Ann.Roads_steam".into();
        assert_eq!(rule_key(&one), "ann.roads");
    }

    #[test]
    fn one_mod_dragged_to_the_top_is_one_change() {
        let mut m = mods();
        let order = m.list(Side::Active).to_vec();
        m.move_to(*order.last().unwrap(), Side::Active, Some(order[0]));
        assert_eq!(m.changes(), 1);
        m.move_to(order[3], Side::Active, Some(order[1]));
        assert_eq!(m.changes(), 2);
    }

    #[test]
    fn dropping_before_another_mod_reorders_and_reports_the_move() {
        let mut m = mods();
        let order = m.list(Side::Active).to_vec();
        assert!(m.move_to(order[5], Side::Active, Some(order[1])));
        assert_eq!(m.list(Side::Active)[1], order[5]);
        assert!(m.changes() > 0);
        assert!(m.problems().iter().all(|p| p.kind != "duplicate"));
    }
}
