//! Dependency, load-order rule, and incompatibility graph for RimHub.
//!
//! Rebuilt lazily whenever `Mods::revision()` changes (never per frame or per row) so both
//! list panes, tooltips, Details -> Load order, Issues, and Play draw from one shared truth.

use rimstack_core::base::translate::named;
use std::collections::{HashMap, HashSet};

use rimstack_core::mods::list::Category;
use rimstack_core::mods::rules::{self, Kind, Rule};
use rimstack_core::rimworld::about::About;
use rimstack_core::rimworld::id;
use serde::Serialize;
use serde_json::{Value, json};

use crate::game::Game;
use crate::model::{Mods, Problem, Row, Side};

/// Downstream wash attenuation threshold (Anti-Flood Rule): selecting a library required by more
/// than 12 active mods suppresses healthy downstream row washes so anomalies still pop.
pub const ANTI_FLOOD_LIMIT: usize = 12;

/// Maximum bucketed minimap ticks drawn on one scrollbar track.
const MINIMAP_BUCKETS: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    Upstream,
    UpstreamOutOfOrder,
    UpstreamInactiveActiveSel,
    UpstreamInactiveInactiveSel,
    Downstream,
    DownstreamOutOfOrder,
    Incompatible,
    BrokenRule,
}

impl Relation {
    fn rank(self) -> u8 {
        match self {
            Relation::Incompatible => 7,
            Relation::UpstreamInactiveActiveSel => 6,
            Relation::UpstreamOutOfOrder => 5,
            Relation::DownstreamOutOfOrder => 4,
            Relation::BrokenRule => 3,
            Relation::UpstreamInactiveInactiveSel => 2,
            Relation::Upstream => 1,
            Relation::Downstream => 0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Relation::Upstream => named("Required by selection"),
            Relation::UpstreamOutOfOrder => named("Required by selection (out of order)"),
            Relation::UpstreamInactiveActiveSel => named("Required by active selection (inactive)"),
            Relation::UpstreamInactiveInactiveSel => named("Will be pulled in by selection"),
            Relation::Downstream => named("Requires selection"),
            Relation::DownstreamOutOfOrder => named("Requires selection (loads before it)"),
            Relation::Incompatible => named("Incompatible with selection"),
            Relation::BrokenRule => named("Out of order with selection"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReqStatus {
    ActiveOk,
    OutOfOrder { at: usize },
    Inactive,
    NotInstalled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReqEntry {
    pub package_id: String,
    pub name: String,
    pub uid: Option<u32>,
    pub status: ReqStatus,
    pub satisfied_by: Option<String>,
    pub transitive_needed: Vec<u32>,
}

impl ReqEntry {
    fn sort_rank(&self) -> u8 {
        match self.status {
            ReqStatus::NotInstalled => 0,
            ReqStatus::Inactive => 1,
            ReqStatus::OutOfOrder { .. } => 2,
            ReqStatus::ActiveOk => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderRule {
    pub other_uid: u32,
    pub other_name: String,
    pub other_pos: Option<usize>,
    pub load_after: bool,
    pub provenance: &'static str,
    pub broken: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModDeps {
    pub requires: Vec<ReqEntry>,
    pub required_by_active: Vec<(u32, bool)>,
    pub required_by_inactive: Vec<u32>,
    pub incompatible_active: Vec<u32>,
    pub incompatible_inactive: Vec<u32>,
    pub inactive_pull_in: Vec<u32>,
    pub missing_count: usize,
    pub inactive_req_count: usize,
    pub order_req_count: usize,
    pub broken_rule_count: usize,
    pub rules: Vec<OrderRule>,
}

impl ModDeps {
    pub fn has_blocker(&self) -> bool {
        self.missing_count > 0
            || self.inactive_req_count > 0
            || !self.incompatible_active.is_empty()
    }

    pub fn has_order_warning(&self) -> bool {
        self.order_req_count > 0
            || self.broken_rule_count > 0
            || self.required_by_active.iter().any(|(_, bad)| *bad)
    }

    /// Blocking requirements that have an active position (already active but after us) or are
    /// installed inactive.
    pub fn has_auto_fix(&self) -> bool {
        self.inactive_req_count > 0
            || self.order_req_count > 0
            || self.rules.iter().any(|r| r.broken && r.other_pos.is_some())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickTone {
    Danger,
    Warning,
    Info,
    Muted,
}

impl TickTone {
    fn priority(self) -> u8 {
        match self {
            TickTone::Danger => 3,
            TickTone::Warning => 2,
            TickTone::Info => 1,
            TickTone::Muted => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapTick {
    pub frac: f32,
    pub tone: TickTone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DepPrompt {
    NeedsInactive { target: u32, needed: Vec<u32> },
    MissingDep { target: u32, missing: Vec<String> },
    ActiveClash { target: u32, clashes: Vec<u32> },
    GuardDeactivate { target: u32, dependents: Vec<u32> },
    PlayBlocked { count: usize, first: u32 },
}

impl DepPrompt {
    pub fn describe(&self, mods: &Mods) -> Value {
        let name = |u: u32| mods.get(u).map(|m| m.name.clone()).unwrap_or_default();
        let names = |list: &[u32]| list.iter().copied().map(name).collect::<Vec<_>>();
        match self {
            DepPrompt::NeedsInactive { target, needed } => json!({
                "kind": "activate_deps",
                "mod": name(*target),
                "affected": names(needed),
            }),
            DepPrompt::MissingDep { target, missing } => json!({
                "kind": "missing_dep",
                "mod": name(*target),
                "affected": missing,
            }),
            DepPrompt::ActiveClash { target, clashes } => json!({
                "kind": "clash",
                "mod": name(*target),
                "affected": names(clashes),
            }),
            DepPrompt::GuardDeactivate { target, dependents } => json!({
                "kind": "deactivate_dependents",
                "mod": name(*target),
                "affected": names(dependents),
            }),
            DepPrompt::PlayBlocked { count, first } => json!({
                "kind": "play_blocked",
                "mod": name(*first),
                "count": count,
            }),
        }
    }
}

/// Stable UIDs used by `--demo` dependency seeding, derived strictly from immutable mod traits so
/// tests and the `"deps"` scene reference exact roles safely across list edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DemoRoles {
    pub flood_lib: u32,
    pub anchor_lib: u32,
    pub mid: u32,
    pub after_target: u32,
    pub before_target: u32,
    pub dependent_first: u32,
    pub anchor_dependents: Vec<u32>,
    pub inact_chain_top: u32,
    pub inact_chain_mid: u32,
    pub inact_chain_base: u32,
    pub inact_pair_top: u32,
    pub inact_pair_base: u32,
    pub inact_missing: u32,
    pub inact_clash: u32,
}

impl DemoRoles {
    pub fn for_mods(mods: &Mods) -> Option<Self> {
        if mods.total() < 1000 {
            return None;
        }
        let by_cat = |cat: Category| -> Vec<u32> {
            let mut out: Vec<u32> = (122..mods.total() as u32)
                .filter(|&u| mods.get(u).is_some_and(|m| m.filed == cat))
                .collect();
            out.sort_by_cached_key(|&u| {
                mods.get(u)
                    .map(|m| m.name.to_lowercase())
                    .unwrap_or_default()
            });
            out
        };
        let loaders = by_cat(Category::Loaders);
        let game = by_cat(Category::Game);
        if loaders.len() < 6 || game.len() < 3 || mods.get(34).is_none() {
            return None;
        }
        Some(DemoRoles {
            flood_lib: 2,
            anchor_lib: 4,
            mid: 9,
            after_target: 3,
            before_target: 16,
            dependent_first: 15,
            anchor_dependents: vec![9, 10, 11, 12],
            inact_chain_top: game[0],
            inact_chain_mid: game[1],
            inact_chain_base: game[2],
            inact_pair_top: loaders[2],
            inact_pair_base: loaders[3],
            inact_missing: loaders[4],
            inact_clash: loaders[5],
        })
    }
}

#[derive(Clone, Default)]
struct RawSpec {
    requires: Vec<(Vec<String>, Option<String>)>,
    incompatible: Vec<String>,
    /// Explicit rules declared for this mod when inactive or beyond `rules::among`.
    rules: Vec<RawRule>,
}

#[derive(Clone)]
struct RawRule {
    other_uid: u32,
    load_after: bool,
    provenance: &'static str,
    broken: bool,
}

#[derive(Default)]
pub struct DepCache {
    revision: u64,
    has_game: bool,
    demo_deps: bool,
    initialized: bool,
    pub graph: DepGraph,
}

impl DepCache {
    pub fn rebuild_if_stale(&mut self, mods: &Mods, game: Option<&Game>, demo_deps: bool) {
        let rev = mods.revision();
        let has_game = game.is_some();
        if self.initialized
            && self.revision == rev
            && self.has_game == has_game
            && self.demo_deps == demo_deps
        {
            return;
        }
        self.revision = rev;
        self.has_game = has_game;
        self.demo_deps = demo_deps;
        self.initialized = true;
        self.graph = DepGraph::build(mods, game, demo_deps);
    }
}

#[derive(Clone, Debug, Default)]
pub struct DepGraph {
    entries: Vec<ModDeps>,
    active_pos: Vec<Option<usize>>,
    by_id: HashMap<String, Vec<u32>>,
    /// Direct active/inactive alternative satisfactions checked cleanly during deactivation guard.
    raw_reqs: Vec<Vec<Vec<String>>>,
}

impl DepGraph {
    pub fn build(mods: &Mods, game: Option<&Game>, demo_deps: bool) -> Self {
        let total = mods.total();
        let mut active_pos = vec![None; total];
        for (pos, &uid) in mods.list(Side::Active).iter().enumerate() {
            if let Some(slot) = active_pos.get_mut(uid as usize) {
                *slot = Some(pos);
            }
        }

        let specs = if let Some(g) = game {
            specs_from_library(mods, g, &active_pos)
        } else if demo_deps {
            specs_from_demo(mods)
        } else {
            vec![RawSpec::default(); total]
        };

        compile(mods, active_pos, specs, demo_deps)
    }

    pub fn of(&self, uid: u32) -> &ModDeps {
        static EMPTY: std::sync::OnceLock<ModDeps> = std::sync::OnceLock::new();
        self.entries
            .get(uid as usize)
            .unwrap_or_else(|| EMPTY.get_or_init(ModDeps::default))
    }

    pub fn suppress_downstream_wash(&self, selected: u32) -> bool {
        self.of(selected).required_by_active.len() > ANTI_FLOOD_LIMIT
    }

    /// Direct dependency relationships keyed by `uid` when `selected` is highlighted.
    pub fn relations_of(&self, mods: &Mods, selected: u32) -> HashMap<u32, Relation> {
        let mut map: HashMap<u32, Relation> = HashMap::new();
        let mut insert = |uid: u32, rel: Relation| {
            if uid == selected {
                return;
            }
            match map.get(&uid) {
                Some(&prev) if prev.rank() >= rel.rank() => {}
                _ => {
                    map.insert(uid, rel);
                }
            }
        };
        let sel_active = mods.place(selected).is_some_and(|(s, _)| s == Side::Active);
        let deps = self.of(selected);
        for req in &deps.requires {
            let Some(u) = req.uid else { continue };
            let rel = match req.status {
                ReqStatus::ActiveOk => Relation::Upstream,
                ReqStatus::OutOfOrder { .. } => Relation::UpstreamOutOfOrder,
                ReqStatus::Inactive => {
                    if sel_active {
                        Relation::UpstreamInactiveActiveSel
                    } else {
                        Relation::UpstreamInactiveInactiveSel
                    }
                }
                ReqStatus::NotInstalled => continue,
            };
            insert(u, rel);
        }
        for &(dep_uid, bad) in &deps.required_by_active {
            insert(
                dep_uid,
                if bad {
                    Relation::DownstreamOutOfOrder
                } else {
                    Relation::Downstream
                },
            );
        }
        for &u in &deps.incompatible_active {
            insert(u, Relation::Incompatible);
        }
        for &u in &deps.incompatible_inactive {
            insert(u, Relation::Incompatible);
        }
        for rule in &deps.rules {
            if rule.broken {
                insert(rule.other_uid, Relation::BrokenRule);
            }
        }
        map
    }

    /// Bucketed minimap markers for off-screen selection relations and active list problems.
    pub fn minimap_ticks(
        &self,
        mods: &Mods,
        side: Side,
        selected: Option<u32>,
    ) -> Vec<MinimapTick> {
        let rows = mods.rows(side);
        if rows.is_empty() {
            return Vec::new();
        }
        let rels = selected
            .map(|sel| self.relations_of(mods, sel))
            .unwrap_or_default();
        let suppress = selected.is_some_and(|sel| self.suppress_downstream_wash(sel));
        let mut buckets: [Option<TickTone>; MINIMAP_BUCKETS] = [None; MINIMAP_BUCKETS];
        let total = rows.len() as f32;
        for (i, row) in rows.iter().enumerate() {
            let Row::Mod(uid) = *row else { continue };
            let rel = rels.get(&uid).copied();
            let tone = match rel {
                Some(Relation::Incompatible | Relation::UpstreamInactiveActiveSel) => {
                    Some(TickTone::Danger)
                }
                Some(
                    Relation::UpstreamOutOfOrder
                    | Relation::DownstreamOutOfOrder
                    | Relation::BrokenRule,
                ) => Some(TickTone::Warning),
                Some(Relation::Upstream | Relation::UpstreamInactiveInactiveSel) => {
                    Some(TickTone::Info)
                }
                Some(Relation::Downstream) if !suppress => Some(TickTone::Muted),
                _ => None,
            };
            let Some(tone) = tone else { continue };
            let bucket = (((i as f32 + 0.5) / total) * MINIMAP_BUCKETS as f32)
                .floor()
                .clamp(0.0, (MINIMAP_BUCKETS - 1) as f32) as usize;
            match buckets[bucket] {
                Some(prev) if prev.priority() >= tone.priority() => {}
                _ => buckets[bucket] = Some(tone),
            }
        }
        buckets
            .into_iter()
            .enumerate()
            .filter_map(|(b, tone)| {
                tone.map(|t| MinimapTick {
                    frac: (b as f32 + 0.5) / MINIMAP_BUCKETS as f32,
                    tone: t,
                })
            })
            .collect()
    }

    /// Related UIDs for `Alt+[` / `Alt+]` navigation: requirements, clashes, broken rules,
    /// then active dependents.
    pub fn related_uids(&self, selected: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut push = |u: u32| {
            if u != selected && seen.insert(u) {
                out.push(u);
            }
        };
        let d = self.of(selected);
        for req in &d.requires {
            if let Some(u) = req.uid {
                push(u);
            }
        }
        for &u in &d.incompatible_active {
            push(u);
        }
        for &u in &d.incompatible_inactive {
            push(u);
        }
        for r in &d.rules {
            if r.broken {
                push(r.other_uid);
            }
        }
        for &(u, _) in &d.required_by_active {
            push(u);
        }
        out
    }

    /// Active dependents that would lose their last active satisfier if `target` were deactivated,
    /// computed transitively while respecting active `alternativePackageIds`.
    pub fn breaking_active_dependents(&self, mods: &Mods, target: u32) -> Vec<u32> {
        if mods.place(target).is_none_or(|(s, _)| s != Side::Active) {
            return Vec::new();
        }
        let mut removed = HashSet::new();
        removed.insert(target);
        loop {
            let mut added = false;
            for &uid in mods.list(Side::Active) {
                if removed.contains(&uid) {
                    continue;
                }
                let broken =
                    self.raw_reqs
                        .get(uid as usize)
                        .into_iter()
                        .flatten()
                        .any(|accepted| {
                            let any_remaining = accepted.iter().any(|acc_id| {
                                self.resolve_matching(acc_id).into_iter().any(|cand| {
                                    !removed.contains(&cand)
                                        && self
                                            .active_pos
                                            .get(cand as usize)
                                            .copied()
                                            .flatten()
                                            .is_some()
                                })
                            });
                            !any_remaining
                                && accepted.iter().any(|acc_id| {
                                    self.resolve_matching(acc_id)
                                        .into_iter()
                                        .any(|cand| removed.contains(&cand))
                                })
                        });
                if broken {
                    removed.insert(uid);
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        removed.remove(&target);
        mods.list(Side::Active)
            .iter()
            .copied()
            .filter(|u| removed.contains(u))
            .collect()
    }

    /// Topological union of all inactive requirements needed by currently active mods.
    pub fn all_needed_inactive(&self, mods: &Mods) -> Vec<u32> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for &uid in mods.list(Side::Active) {
            for &dep in &self.of(uid).inactive_pull_in {
                if seen.insert(dep) {
                    out.push(dep);
                }
            }
        }
        out
    }

    /// Blocking and ordering problems derived from the dependency graph on active mods.
    pub fn dep_problems(&self, mods: &Mods) -> Vec<Problem> {
        let mut out = Vec::new();
        let name_of = |u: u32| mods.get(u).map(|m| m.name.as_str()).unwrap_or("");
        let official = |uid| mods.get(uid).is_some_and(crate::model::is_official);
        for &uid in mods.list(Side::Active) {
            let d = self.of(uid);
            let me = name_of(uid);
            for req in &d.requires {
                match req.status {
                    ReqStatus::NotInstalled => out.push(Problem {
                        kind: "missing",
                        uid,
                        // The Workshop's name, when its database knows the package ID.
                        text: crate::tr!(
                            "{} needs {} (not installed)",
                            me,
                            mods.workshop_name(&req.package_id)
                                .map_or(req.name.as_str(), |w| w.name.as_str())
                        ),
                    }),
                    ReqStatus::Inactive => out.push(Problem {
                        kind: "inactive_req",
                        uid,
                        text: crate::tr!("{} needs {} (inactive)", me, req.name),
                    }),
                    ReqStatus::OutOfOrder { at }
                        if !official(uid) && !req.uid.is_some_and(official) =>
                    {
                        out.push(Problem {
                            kind: "dep_order",
                            uid,
                            text: crate::tr!(
                                "{} requires {} (#{} loads later)",
                                me,
                                req.name,
                                at + 1
                            ),
                        })
                    }
                    ReqStatus::ActiveOk | ReqStatus::OutOfOrder { .. } => {}
                }
            }
            for &clash in &d.incompatible_active {
                if uid < clash {
                    out.push(Problem {
                        kind: "incompatible",
                        uid,
                        text: crate::tr!("{} is incompatible with {}", me, name_of(clash)),
                    });
                }
            }
            for rule in &d.rules {
                if rule.broken && !official(uid) && !official(rule.other_uid) {
                    let verb = if rule.load_after {
                        "should load after"
                    } else {
                        "should load before"
                    };
                    out.push(Problem {
                        kind: "dep_order",
                        uid,
                        text: crate::tr!("{} {} {}", me, verb, rule.other_name),
                    });
                }
            }
        }
        out
    }

    fn resolve_matching(&self, raw_id: &str) -> Vec<u32> {
        let (canonical, _) = id::split_steam(raw_id);
        let direct = id::fold(raw_id);
        let mut out = Vec::new();
        if let Some(list) = self.by_id.get(&canonical) {
            out.extend(list.iter().copied());
        }
        if direct != canonical
            && let Some(list) = self.by_id.get(&direct)
        {
            for &u in list {
                if !out.contains(&u) {
                    out.push(u);
                }
            }
        }
        out
    }
}

fn compile(
    mods: &Mods,
    active_pos: Vec<Option<usize>>,
    specs: Vec<RawSpec>,
    demo_deps: bool,
) -> DepGraph {
    let total = mods.total();
    let mut by_id: HashMap<String, Vec<u32>> = HashMap::new();
    for uid in 0..total as u32 {
        let Some(m) = mods.get(uid) else { continue };
        if !m.id.is_empty() {
            by_id.entry(id::fold(&m.id)).or_default().push(uid);
        }
        if demo_deps {
            by_id.entry(format!("demo.{uid}")).or_default().push(uid);
        }
    }

    let raw_reqs: Vec<Vec<Vec<String>>> = specs
        .iter()
        .map(|s| s.requires.iter().map(|(acc, _)| acc.clone()).collect())
        .collect();

    let mut entries = vec![ModDeps::default(); total];

    let resolve = |raw_id: &str| -> Vec<u32> {
        let (canonical, wants_steam) = id::split_steam(raw_id);
        let direct = id::fold(raw_id);
        let mut cands = Vec::new();
        if let Some(list) = by_id.get(&canonical) {
            cands.extend(list.iter().copied());
        }
        if direct != canonical
            && let Some(list) = by_id.get(&direct)
        {
            for &u in list {
                if !cands.contains(&u) {
                    cands.push(u);
                }
            }
        }
        if wants_steam {
            cands.sort_by_key(|&u| mods.get(u).is_some_and(|m| !m.workshop));
        }
        cands
    };

    // Pass 1: resolve direct requirements, rules, and build back-edges (`required_by`, clashes).
    let mut dep_pairs: Vec<(u32, u32)> = Vec::new();
    let mut clash_pairs: Vec<(u32, u32)> = Vec::new();

    for (idx, spec) in specs.iter().enumerate() {
        let uid = idx as u32;
        let my_pos = active_pos[idx];

        let mut seen_req = HashSet::new();
        for (accepted, fallback) in &spec.requires {
            let Some(primary) = accepted.first() else {
                continue;
            };
            if !seen_req.insert(id::split_steam(primary).0) {
                continue;
            }
            let (primary_key, _) = id::split_steam(primary);
            let mut active_hit: Option<(u32, usize, bool)> = None;
            let mut inactive_hit: Option<(u32, bool)> = None;

            for acc in accepted {
                let (acc_key, _) = id::split_steam(acc);
                let is_alt = acc_key != primary_key;
                for cand in resolve(acc) {
                    if cand == uid {
                        continue;
                    }
                    if let Some(pos) = active_pos[cand as usize] {
                        if active_hit.is_none() {
                            active_hit = Some((cand, pos, is_alt));
                        }
                    } else if inactive_hit.is_none() {
                        inactive_hit = Some((cand, is_alt));
                    }
                }
                if active_hit.is_some() {
                    break;
                }
            }

            let entry = if let Some((cand, pos, is_alt)) = active_hit {
                let cand_name = mods.get(cand).map(|m| m.name.clone()).unwrap_or_default();
                let out_of_order = my_pos.is_some_and(|me| pos > me);
                if out_of_order {
                    entries[idx].order_req_count += 1;
                }
                dep_pairs.push((cand, uid));
                ReqEntry {
                    package_id: primary.clone(),
                    name: cand_name.clone(),
                    uid: Some(cand),
                    status: if out_of_order {
                        ReqStatus::OutOfOrder { at: pos }
                    } else {
                        ReqStatus::ActiveOk
                    },
                    satisfied_by: is_alt.then_some(cand_name),
                    transitive_needed: Vec::new(),
                }
            } else if let Some((cand, is_alt)) = inactive_hit {
                let cand_name = mods.get(cand).map(|m| m.name.clone()).unwrap_or_default();
                entries[idx].inactive_req_count += 1;
                dep_pairs.push((cand, uid));
                ReqEntry {
                    package_id: primary.clone(),
                    name: cand_name.clone(),
                    uid: Some(cand),
                    status: ReqStatus::Inactive,
                    satisfied_by: is_alt.then_some(cand_name),
                    transitive_needed: Vec::new(),
                }
            } else {
                entries[idx].missing_count += 1;
                ReqEntry {
                    package_id: primary.clone(),
                    name: fallback.clone().unwrap_or_else(|| primary.clone()),
                    uid: None,
                    status: ReqStatus::NotInstalled,
                    satisfied_by: None,
                    transitive_needed: Vec::new(),
                }
            };
            entries[idx].requires.push(entry);
        }

        for raw in &spec.rules {
            let other_name = mods
                .get(raw.other_uid)
                .map(|m| m.name.clone())
                .unwrap_or_default();
            let other_pos = active_pos.get(raw.other_uid as usize).copied().flatten();
            if raw.broken {
                entries[idx].broken_rule_count += 1;
            }
            entries[idx].rules.push(OrderRule {
                other_uid: raw.other_uid,
                other_name,
                other_pos,
                load_after: raw.load_after,
                provenance: raw.provenance,
                broken: raw.broken,
            });
        }

        for clash_id in &spec.incompatible {
            for other in resolve(clash_id) {
                if other != uid {
                    clash_pairs.push((uid, other));
                    clash_pairs.push((other, uid));
                }
            }
        }
    }

    for (provider, dependent) in dep_pairs {
        let p_pos = active_pos[provider as usize];
        let d_pos = active_pos[dependent as usize];
        if let Some(dp) = d_pos {
            let bad = p_pos.is_some_and(|pp| pp > dp);
            let list = &mut entries[provider as usize].required_by_active;
            if !list.iter().any(|(u, _)| *u == dependent) {
                list.push((dependent, bad));
            }
        } else {
            let list = &mut entries[provider as usize].required_by_inactive;
            if !list.contains(&dependent) {
                list.push(dependent);
            }
        }
    }

    for (a, b) in clash_pairs {
        if active_pos[b as usize].is_some() {
            let list = &mut entries[a as usize].incompatible_active;
            if !list.contains(&b) {
                list.push(b);
            }
        } else {
            let list = &mut entries[a as usize].incompatible_inactive;
            if !list.contains(&b) {
                list.push(b);
            }
        }
    }

    // Pass 2: cycle-safe topological inactive pull-in closure per mod and per direct inactive req.
    fn collect_pull_in(
        uid: u32,
        include_root: bool,
        entries: &[ModDeps],
        active_pos: &[Option<usize>],
        visiting: &mut HashSet<u32>,
        visited: &mut HashSet<u32>,
        out: &mut Vec<u32>,
    ) {
        if !visiting.insert(uid) {
            return;
        }
        if let Some(d) = entries.get(uid as usize) {
            for req in &d.requires {
                if req.status == ReqStatus::Inactive
                    && let Some(req_uid) = req.uid
                    && active_pos[req_uid as usize].is_none()
                    && !visited.contains(&req_uid)
                {
                    collect_pull_in(req_uid, true, entries, active_pos, visiting, visited, out);
                }
            }
        }
        visiting.remove(&uid);
        if include_root && active_pos[uid as usize].is_none() && visited.insert(uid) {
            out.push(uid);
        }
    }

    let pull_ins: Vec<(Vec<u32>, Vec<Vec<u32>>)> = (0..total as u32)
        .map(|uid| {
            let mut full = Vec::new();
            let mut visiting = HashSet::new();
            let mut visited = HashSet::new();
            collect_pull_in(
                uid,
                false,
                &entries,
                &active_pos,
                &mut visiting,
                &mut visited,
                &mut full,
            );
            let per_req = entries[uid as usize]
                .requires
                .iter()
                .map(|req| {
                    let mut sub = Vec::new();
                    if req.status == ReqStatus::Inactive
                        && let Some(req_uid) = req.uid
                    {
                        let mut sv = HashSet::new();
                        let mut sd = HashSet::new();
                        collect_pull_in(
                            req_uid,
                            false,
                            &entries,
                            &active_pos,
                            &mut sv,
                            &mut sd,
                            &mut sub,
                        );
                    }
                    sub
                })
                .collect();
            (full, per_req)
        })
        .collect();

    for (idx, (full, per_req)) in pull_ins.into_iter().enumerate() {
        let e = &mut entries[idx];
        e.inactive_pull_in = full;
        for (req, sub) in e.requires.iter_mut().zip(per_req) {
            req.transitive_needed = sub;
        }
        e.requires.sort_by_key(ReqEntry::sort_rank);
        e.required_by_active
            .sort_by_key(|&(u, bad)| (!bad, active_pos[u as usize].unwrap_or(usize::MAX)));
        e.rules
            .sort_by_key(|r| (!r.broken, r.other_pos.unwrap_or(usize::MAX)));
    }

    DepGraph {
        entries,
        active_pos,
        by_id,
        raw_reqs,
    }
}

fn specs_from_library(mods: &Mods, game: &Game, _active_pos: &[Option<usize>]) -> Vec<RawSpec> {
    let library = &game.library;
    let ver = library.game_version.as_str();
    let total = mods.total();
    let mut specs = vec![RawSpec::default(); total];

    for (uid, spec) in specs.iter_mut().enumerate() {
        let Some(m) = mods.get(uid as u32) else {
            continue;
        };
        let Some(inst) = m.installed.and_then(|id| library.get(id)) else {
            continue;
        };
        let Ok(about) = &inst.about else {
            continue;
        };
        for dep in about.dependencies.for_version(ver) {
            let accepted: Vec<String> = about.accepted_as(dep).map(str::to_string).collect();
            let fallback = library.name_of(&id::fold(dep));
            spec.requires.push((accepted, fallback));
        }
        spec.incompatible
            .extend(about.incompatible_with.for_version(ver).iter().cloned());
    }

    let active_uids = mods.list(Side::Active);
    let abouts: Vec<Option<&About>> = active_uids
        .iter()
        .map(|&u| {
            let inst_id = mods.get(u)?.installed?;
            library.get(inst_id)?.about.as_ref().ok()
        })
        .collect();
    let active_rules = rules::among(&abouts, ver);
    let mut seen_pair: HashSet<(u32, u32, bool)> = HashSet::new();
    for rule in active_rules {
        if rule.kind == Kind::Requires {
            continue;
        }
        let Some(&first_uid) = active_uids.get(rule.first) else {
            continue;
        };
        let Some(&then_uid) = active_uids.get(rule.then) else {
            continue;
        };
        let broken = rule.troubled();
        let prov = |me_idx: usize, rule: &Rule| -> &'static str {
            match rule.kind {
                Kind::CommunityAfter | Kind::CommunityBefore | Kind::CommunityBottom => "Community",
                Kind::Yours => "Yours",
                Kind::Inferred | Kind::Hint => "Detected",
                _ if rule.declared_by() == Some(me_idx) => "This mod",
                _ => "That mod",
            }
        };
        if seen_pair.insert((then_uid, first_uid, true)) {
            specs[then_uid as usize].rules.push(RawRule {
                other_uid: first_uid,
                load_after: true,
                provenance: prov(rule.then, &rule),
                broken,
            });
        }
        if seen_pair.insert((first_uid, then_uid, false)) {
            specs[first_uid as usize].rules.push(RawRule {
                other_uid: then_uid,
                load_after: false,
                provenance: prov(rule.first, &rule),
                broken,
            });
        }
    }
    specs
}

fn specs_from_demo(mods: &Mods) -> Vec<RawSpec> {
    let total = mods.total();
    let mut specs = vec![RawSpec::default(); total];
    let Some(r) = DemoRoles::for_mods(mods) else {
        return specs;
    };
    let req = |u: u32| (vec![format!("demo.{u}")], None);
    let pos_of = |u: u32| match mods.place(u) {
        Some((Side::Active, p)) => Some(p),
        _ => None,
    };

    // Anchor library (`uid 4`) -> 4 active dependents (`uid 9, 10, 11, 12`).
    for &u in &r.anchor_dependents {
        specs[u as usize].requires.push(req(r.anchor_lib));
    }

    // Flood library (`uid 2`, Game) -> 15 active dependents (`uid 20..=34`, > ANTI_FLOOD_LIMIT).
    for u in 20..=34u32 {
        specs[u as usize].requires.push(req(r.flood_lib));
    }

    // Mid mod (`uid 9`) -> required by `uid 15`, explicit LoadAfter/LoadBefore rules.
    specs[r.dependent_first as usize].requires.push(req(r.mid));
    if let (Some(mid_pos), Some(after_pos)) = (pos_of(r.mid), pos_of(r.after_target)) {
        let broken = after_pos > mid_pos;
        specs[r.mid as usize].rules.push(RawRule {
            other_uid: r.after_target,
            load_after: true,
            provenance: "This mod",
            broken,
        });
        specs[r.after_target as usize].rules.push(RawRule {
            other_uid: r.mid,
            load_after: false,
            provenance: "That mod",
            broken,
        });
    }
    if let (Some(mid_pos), Some(before_pos)) = (pos_of(r.mid), pos_of(r.before_target)) {
        let broken = mid_pos > before_pos;
        specs[r.mid as usize].rules.push(RawRule {
            other_uid: r.before_target,
            load_after: false,
            provenance: "This mod",
            broken,
        });
        specs[r.before_target as usize].rules.push(RawRule {
            other_uid: r.mid,
            load_after: true,
            provenance: "That mod",
            broken,
        });
    }

    // 3-step inactive pull-in chain in Game: `inact_chain_top -> mid -> base -> flood_lib`.
    specs[r.inact_chain_top as usize]
        .requires
        .push(req(r.inact_chain_mid));
    specs[r.inact_chain_mid as usize]
        .requires
        .push(req(r.inact_chain_base));
    specs[r.inact_chain_base as usize]
        .requires
        .push(req(r.flood_lib));

    // Top-of-Inactive 1-step pull-in in Loaders: `inact_pair_top -> inact_pair_base`.
    specs[r.inact_pair_top as usize]
        .requires
        .push(req(r.inact_pair_base));

    // Uninstalled dependency badge (`!`) in Loaders.
    specs[r.inact_missing as usize]
        .requires
        .push((vec!["madeup.missing_framework".into()], None));

    // Active incompatibility badge (`⊘`) in Loaders vs active `mid`.
    specs[r.inact_clash as usize]
        .incompatible
        .push(format!("demo.{}", r.mid));

    specs
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimstack_core::mods::demo;
    use rimstack_core::mods::library::{Installed, Library};
    use rimstack_core::mods::list::{Category, Mod};
    use rimstack_core::rimworld::about::{About, Versioned};
    use rimstack_core::rimworld::paths::Source;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn make_installed(id: &str, name: &str, category: Category, about: About) -> (Mod, Installed) {
        let mut m = demo::generate(1).pop().unwrap();
        m.id = id::fold(id);
        m.name = name.into();
        m.category = category;
        m.filed = category;
        let inst = Installed {
            path: PathBuf::from(format!("/mods/{name}")),
            source: Source::Workshop,
            folder: name.into(),
            about: Ok(about),
            kinds: Default::default(),
            code: Default::default(),
            preview: None,
            git: false,
            created: None,
            leftover: false,
        };
        (m, inst)
    }

    fn game_from_mods(
        active: Vec<(Mod, Installed)>,
        inactive: Vec<(Mod, Installed)>,
    ) -> (Mods, Game) {
        let active_len = active.len();
        let all_inst: Vec<Installed> = active
            .iter()
            .chain(inactive.iter())
            .map(|(_, i)| i.clone())
            .collect();
        let mut lib = Library::default();
        lib.installed = all_inst;
        lib.game_version = "1.6".into();
        let mut ids: Vec<_> = lib.ids().map(|(id, _)| id).collect();
        let mut act_mods: Vec<Mod> = active
            .into_iter()
            .zip(ids.drain(..active_len))
            .map(|((mut m, _), mid)| {
                m.installed = Some(mid);
                m
            })
            .collect();
        let mut inact_mods: Vec<Mod> = inactive
            .into_iter()
            .zip(ids)
            .map(|((mut m, _), mid)| {
                m.installed = Some(mid);
                m
            })
            .collect();
        lib.active = act_mods.clone();
        lib.inactive = inact_mods.clone();
        let mods = Mods::new(
            std::mem::take(&mut act_mods),
            std::mem::take(&mut inact_mods),
        );
        let game = Game::at(PathBuf::from("ModsConfig.xml"), lib);
        (mods, game)
    }

    #[test]
    fn transitive_requirements_order_and_cycle_safety() {
        let m_base = demo::generate(1).pop().unwrap();
        let mut mods_list = demo::generate(5);
        for (i, m) in mods_list.iter_mut().enumerate() {
            m.id = format!("test.m{i}");
            m.name = format!("Mod {i}");
            m.category = Category::Content;
            let _ = &m_base;
        }
        let mods = Mods::new(Vec::new(), mods_list);
        // Chain 0 -> 1 -> 2, and cycle 3 <-> 4.
        let mut specs = vec![RawSpec::default(); 5];
        specs[0].requires.push((vec!["test.m1".into()], None));
        specs[1].requires.push((vec!["test.m2".into()], None));
        specs[3].requires.push((vec!["test.m4".into()], None));
        specs[4].requires.push((vec!["test.m3".into()], None));

        let g = compile(&mods, vec![None; 5], specs, false);
        assert_eq!(g.of(0).inactive_pull_in, vec![2, 1]);
        assert!(g.of(3).inactive_pull_in == vec![4] && g.of(4).inactive_pull_in == vec![3]);
    }

    #[test]
    fn alternative_package_id_satisfies_requirement() {
        let mut about_ce = About {
            package_id: "ceteam.ce".into(),
            name: Some("Combat Extended".into()),
            ..About::default()
        };
        about_ce.dependencies.base = vec!["brrainz.harmony".into()];
        about_ce.alternatives.insert(
            "brrainz.harmony".into(),
            vec!["brrainz.harmony_fork".into()],
        );

        let fork = About {
            package_id: "brrainz.harmony_fork".into(),
            name: Some("Harmony Fork".into()),
            ..About::default()
        };
        let main = About {
            package_id: "brrainz.harmony".into(),
            name: Some("Harmony".into()),
            ..About::default()
        };

        let (mods, game) = game_from_mods(
            vec![
                make_installed(
                    "brrainz.harmony_fork",
                    "Harmony Fork",
                    Category::Loaders,
                    fork,
                ),
                make_installed("ceteam.ce", "Combat Extended", Category::Content, about_ce),
            ],
            vec![make_installed(
                "brrainz.harmony",
                "Harmony",
                Category::Loaders,
                main,
            )],
        );
        let g = DepGraph::build(&mods, Some(&game), false);
        let ce = g.of(1);
        assert_eq!(ce.missing_count, 0);
        assert_eq!(ce.inactive_req_count, 0);
        assert!(ce.inactive_pull_in.is_empty());
        assert_eq!(ce.requires[0].status, ReqStatus::ActiveOk);
        assert_eq!(ce.requires[0].satisfied_by.as_deref(), Some("Harmony Fork"));
        assert!(g.breaking_active_dependents(&mods, 2).is_empty());
    }

    #[test]
    fn steam_suffix_and_versioned_deps_resolve_correctly() {
        let mut by_version = BTreeMap::new();
        by_version.insert("1.6".into(), vec!["brrainz.harmony_steam".into()]);
        let about_mod = About {
            package_id: "author.dependent".into(),
            name: Some("Dependent".into()),
            dependencies: Versioned {
                base: vec!["madeup.old_only".into()],
                by_version,
            },
            ..About::default()
        };
        let harm = About {
            package_id: "brrainz.harmony".into(),
            name: Some("Harmony".into()),
            ..About::default()
        };
        let (mods, game) = game_from_mods(
            vec![
                make_installed("brrainz.harmony", "Harmony", Category::Loaders, harm),
                make_installed(
                    "author.dependent",
                    "Dependent",
                    Category::Content,
                    about_mod,
                ),
            ],
            Vec::new(),
        );
        let g = DepGraph::build(&mods, Some(&game), false);
        let dep = g.of(1);
        assert_eq!(dep.missing_count, 0);
        assert_eq!(dep.requires.len(), 1);
        assert_eq!(dep.requires[0].name, "Harmony");
        assert_eq!(dep.requires[0].satisfied_by, None);
    }

    #[test]
    fn anti_flood_and_minimap_ticks_suppress_downstream_past_twelve() {
        let mut active = demo::generate(15);
        for (i, m) in active.iter_mut().enumerate() {
            m.id = format!("test.a{i}");
            m.category = if i == 0 {
                Category::Loaders
            } else {
                Category::Content
            };
        }
        let mods = Mods::new(active, demo::generate(2));
        let mut specs = vec![RawSpec::default(); mods.total()];
        for spec in specs.iter_mut().take(15).skip(1) {
            spec.requires.push((vec!["test.a0".into()], None));
        }
        let active_pos: Vec<Option<usize>> = (0..15)
            .map(Some)
            .chain(std::iter::repeat_n(None, 2))
            .collect();
        let g = compile(&mods, active_pos, specs, false);
        assert!(g.suppress_downstream_wash(0));
        let ticks = g.minimap_ticks(&mods, Side::Active, Some(0));
        assert!(
            ticks.iter().all(|t| t.tone != TickTone::Muted),
            "downstream ticks must be suppressed past {ANTI_FLOOD_LIMIT}"
        );
    }
}
