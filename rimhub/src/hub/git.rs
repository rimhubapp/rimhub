//! Git history from installed checkouts. This source never fetches.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use rimstack_core::mods::library::{Installed, ModId};
use rimstack_core::sources::git;
use serde::{Deserialize, Serialize};

use super::{Act, Item, Source, State, now};
use crate::app::{Action, App};
use crate::downloads::Pulled;
use crate::hub::view::Scope;
use crate::language::tr;
use crate::model::Side;
use crate::tr_n;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub checkout: String,
    pub count: usize,
    pub smaller: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub details: String,
}

impl Summary {
    pub fn title(&self, state: State) -> String {
        if state == State::Installed {
            tr_n!(self.count, "{} commit · pulled", "{} commits · pulled")
        } else {
            tr_n!(self.count, "{} commit · pending", "{} commits · pending")
        }
    }

    pub fn folded(&self) -> Option<String> {
        (self.smaller > 0).then(|| {
            tr_n!(
                self.smaller,
                "and {} smaller commit",
                "and {} smaller commits"
            )
        })
    }
}

#[derive(Default)]
pub(super) struct Feed {
    pub heads: BTreeMap<String, String>,
    scan: bool,
    refresh: BTreeSet<String>,
    pulls: Vec<Pull>,
    running: Option<Receiver<Found>>,
    pub(super) refreshing: bool,
    validated: BTreeSet<String>,
}

impl Feed {
    pub fn busy(&self) -> bool {
        self.running.is_some() || !self.pulls.is_empty() || !self.refresh.is_empty()
    }
}

struct Checkout {
    key: String,
    package: String,
    path: PathBuf,
}

impl Checkout {
    fn of(m: &Installed) -> Option<Self> {
        if !rimstack_core::kept::updates::asks_git(m.source, m.git, false) || m.leftover {
            return None;
        }
        let package = m.key()?;
        Some(Self {
            key: format!("{}:{}", package, m.folder),
            package,
            path: m.path.clone(),
        })
    }
}

struct Pull {
    checkout: Checkout,
    from: String,
    to: String,
}

#[derive(Default)]
struct Found {
    heads: BTreeMap<String, String>,
    items: BTreeMap<String, Item>,
    checked: BTreeSet<String>,
}

fn item(
    checkout: &Checkout,
    from: &str,
    to: &str,
    at: u64,
    state: State,
) -> rimstack_core::base::error::Result<Option<Item>> {
    let (count, commits) = git::commit_range(&checkout.path, from, to)?;
    if count == 0 {
        return Ok(None);
    }
    let time = if state == State::Pending {
        commits.first().map_or(at, |c| c.time)
    } else {
        at
    };
    let featured: Vec<_> = commits
        .into_iter()
        .filter(|c| !c.merge && !minor(&c.subject))
        .take(3)
        .collect();
    let smaller = count.saturating_sub(featured.len());
    let body = featured
        .iter()
        .map(|c| c.subject.as_str())
        .collect::<Vec<_>>()
        .join(" · ");
    let details = featured
        .into_iter()
        .filter(|c| !c.body.is_empty())
        .map(|c| format!("{}\n{}", c.subject, c.body))
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut acts = vec![Act::ShowDetails];
    if state == State::Pending {
        acts.push(Act::Update);
    }
    Ok(Some(Item {
        id: format!("git:{}:{to}", checkout.key),
        source: Source::Commit,
        mod_key: Some(checkout.package.clone()),
        time,
        added: 0,
        title: String::new(),
        body,
        link: None,
        state,
        acts,
        changes: Vec::new(),
        git: Some(Summary {
            checkout: checkout.key.clone(),
            count,
            smaller,
            details,
        }),
    }))
}

fn minor(subject: &str) -> bool {
    matches!(
        subject
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .next(),
        Some("" | "Merge" | "Bump" | "chore" | "ci")
    )
}

fn collect(
    mut heads: BTreeMap<String, String>,
    checkouts: Vec<Checkout>,
    pending: BTreeSet<String>,
    refresh: BTreeSet<String>,
    pulls: Vec<Pull>,
    scan: bool,
    at: u64,
) -> Found {
    let mut found = Found::default();
    if scan {
        let installed: BTreeSet<_> = checkouts.iter().map(|c| &c.key).collect();
        heads.retain(|key, _| installed.contains(key));
    }
    for Pull { checkout, from, to } in pulls {
        if let Ok(pulled) = item(&checkout, &from, &to, at, State::Installed) {
            if let Some(item) = pulled {
                found.items.insert(item.id.clone(), item);
            }
            if scan || heads.get(&checkout.key).is_none_or(|head| head == &from) {
                heads.insert(checkout.key.clone(), to);
            }
            found.checked.insert(checkout.key);
        }
    }
    for checkout in checkouts {
        let asked = refresh.contains(&checkout.key);
        let recheck = asked || (scan && pending.contains(&checkout.key));
        if recheck {
            found.checked.insert(checkout.key.clone());
        }
        if !scan && !asked {
            continue;
        }
        let Ok(head) = git::head(&checkout.path) else {
            continue;
        };
        let compared = match heads.get(&checkout.key) {
            Some(old) if old != &head => item(&checkout, old, &head, at, State::Installed),
            _ => Ok(None),
        };
        if let Ok(change) = compared {
            if let Some(item) = change {
                found.items.entry(item.id.clone()).or_insert(item);
            }
            heads.insert(checkout.key.clone(), head.clone());
        }
        if recheck
            && let Ok(upstream) = git::upstream(&checkout.path)
            && let Ok(Some(item)) = item(&checkout, &head, &upstream, at, State::Pending)
        {
            found.items.entry(item.id.clone()).or_insert(item);
        }
    }
    found.heads = heads;
    found
}

pub(super) fn scanned(app: &mut App) {
    app.hub.git.scan = true;
}

pub(crate) fn pulled(app: &mut App, pulled: &Pulled) {
    let Some(checkout) = app.game.as_ref().and_then(|game| {
        game.library
            .installed
            .iter()
            .find(|m| m.path == pulled.folder)
            .and_then(Checkout::of)
    }) else {
        return;
    };
    let pull = Pull {
        checkout,
        from: pulled.from.clone(),
        to: pulled.to.clone(),
    };
    app.hub.git.pulls.push(pull);
    super::releases::scanned(app);
    if let Some(wake) = &app.waker {
        wake();
    }
}

pub(crate) fn after_check(app: &mut App, paths: &BTreeSet<String>) {
    let Some(game) = &app.game else { return };
    let eligible = game
        .library
        .installed
        .iter()
        .filter_map(Checkout::of)
        .filter(|c| paths.contains(c.path.to_string_lossy().as_ref()))
        .filter(|c| !app.hub.seen.muted.contains(&c.package))
        .map(|c| c.key);
    app.hub.git.refresh.extend(eligible);
    super::releases::scanned(app);
    if !app.hub.git.refresh.is_empty()
        && let Some(wake) = &app.waker
    {
        wake();
    }
}

fn for_uid(app: &App, uid: u32) -> Option<(ModId, Checkout)> {
    let id = app.mods.get(uid)?.installed?;
    Some((id, Checkout::of(app.game.as_ref()?.library.get(id)?)?))
}

/// The mods a Refresh of `scope` is about.
pub(super) fn scope_uids(app: &App, scope: &Scope) -> Result<Vec<u32>, String> {
    Ok(match scope {
        Scope::Mod { name } => vec![app.named(name)?],
        Scope::Active => app.mods.list(Side::Active).to_vec(),
        Scope::Installed => [Side::Active, Side::Inactive]
            .into_iter()
            .flat_map(|side| app.mods.list(side).iter().copied())
            .collect(),
    })
}

pub(super) fn refresh(app: &mut App, name: Option<&str>) -> Result<Option<String>, String> {
    let scope = if let Some(name) = name {
        Scope::Mod {
            name: name.to_owned(),
        }
    } else {
        if !app.hub.view.sources.is_empty() && !app.hub.view.sources.contains(&Source::Commit) {
            return Ok(None);
        }
        app.hub.view.scope.clone()
    };
    let uids = scope_uids(app, &scope)?;
    let eligible: BTreeSet<_> = uids
        .into_iter()
        .filter_map(|uid| for_uid(app, uid).map(|(_, checkout)| checkout))
        .filter(|c| !app.hub.seen.muted.contains(&c.package))
        .map(|c| c.key)
        .collect();
    if eligible.is_empty() {
        return Ok(None);
    }
    app.hub.git.refresh.extend(eligible);
    app.hub.git.refreshing = true;
    Ok(Some(tr("Reading Git commits…").into()))
}

pub(super) fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if let Some(rx) = &app.hub.git.running {
        match rx.try_recv() {
            Ok(found) => {
                app.hub.git.running = None;
                app.hub.git.refreshing &= !app.hub.git.refresh.is_empty();
                land(app, found);
                changed = true;
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                app.hub.git.running = None;
                app.hub.git.refreshing &= !app.hub.git.refresh.is_empty();
                changed = true;
            }
        }
    }
    if app.hub.waiting || app.game.is_none() {
        return changed;
    }
    let feed = &mut app.hub.git;
    if !feed.scan && feed.pulls.is_empty() && feed.refresh.is_empty() {
        return changed;
    }
    let scan = std::mem::take(&mut feed.scan);
    let pulls = std::mem::take(&mut feed.pulls);
    let refresh = std::mem::take(&mut feed.refresh);
    let heads = feed.heads.clone();
    let pending = app
        .hub
        .items
        .iter()
        .filter(|i| i.state == State::Pending)
        .filter_map(|i| Some(i.git.as_ref()?.checkout.clone()))
        .collect();
    let checkouts = app
        .game
        .as_ref()
        .unwrap()
        .library
        .installed
        .iter()
        .filter_map(Checkout::of)
        .collect();
    let (tx, rx) = channel();
    app.hub.git.running = Some(rx);
    let wake = app.waker.clone();
    std::thread::spawn(move || {
        let _ = tx.send(collect(
            heads,
            checkouts,
            pending,
            refresh,
            pulls,
            scan,
            now(),
        ));
        if let Some(wake) = wake {
            wake();
        }
    });
    changed
}

fn land(app: &mut App, mut found: Found) {
    let hub = &mut app.hub;
    let kept: BTreeSet<_> = hub
        .items
        .iter()
        .filter(|i| {
            i.git
                .as_ref()
                .is_some_and(|g| !found.checked.contains(&g.checkout))
        })
        .map(|i| &i.id)
        .collect();
    hub.git.validated.retain(|id| kept.contains(id));
    hub.git.validated.extend(
        found
            .items
            .values()
            .filter(|i| i.state == State::Pending)
            .map(|i| i.id.clone()),
    );
    let before = hub.items.len();
    let mut updated = false;
    hub.items.retain_mut(|old| {
        if let Some(mut item) = found.items.remove(&old.id) {
            if old.state == State::Installed && item.state == State::Installed {
                item.time = old.time;
            }
            item.added = old.added;
            if *old != item {
                *old = item;
                updated = true;
            }
            return true;
        }
        old.state != State::Pending
            || old.git.as_ref().is_none_or(|g| {
                !found.checked.contains(&g.checkout) && found.heads.contains_key(&g.checkout)
            })
    });
    updated |= hub.items.len() != before;
    hub.add(found.items.into_values().collect());
    if updated {
        hub.bounded();
        hub.save(true, true, false);
    } else {
        hub.touch();
    }
    if hub.git.heads != found.heads {
        hub.git.heads = found.heads;
        if let Some(writer) = &hub.writer {
            writer.send(super::store::Snapshot {
                feed: Some(hub.items.clone()),
                seen: Some(hub.seen.clone()),
                git: Some(hub.git.heads.clone()),
                ..Default::default()
            });
        }
    }
}

pub(super) fn state(app: &App, item: &Item) -> State {
    if item.state != State::Pending
        || item.git.is_none()
        || app.game.is_none()
        || app.hub.git.validated.contains(&item.id)
    {
        item.state
    } else {
        State::Info
    }
}

pub(crate) fn available(app: &App, uid: u32) -> Option<crate::mod_updates::remote::Available> {
    use crate::mod_updates::remote::{Available, Via};
    let (id, checkout) = for_uid(app, uid)?;
    let item = app.hub.items.iter().find(|i| {
        state(app, i) == State::Pending
            && i.git.as_ref().is_some_and(|g| g.checkout == checkout.key)
    })?;
    Some(Available {
        via: Via::Git,
        id: checkout.path.to_string_lossy().into_owned(),
        mod_id: Some(id),
        name: app.mods.get(uid)?.name.clone(),
        active: app
            .mods
            .place(uid)
            .is_some_and(|(side, _)| side == Side::Active),
        behind: item.git.as_ref()?.count as u64,
        have: 0,
        now: 0,
    })
}

pub(super) fn update(app: &mut App, id: &str, item: &Item) -> Result<String, String> {
    let uid = item.mod_key.as_deref().and_then(|key| app.find(key));
    let uid = uid
        .filter(|uid| {
            state(app, item) == State::Pending
                && for_uid(app, *uid)
                    .is_some_and(|(_, c)| item.git.as_ref().is_some_and(|g| c.key == g.checkout))
        })
        .ok_or(tr("This news item has no update waiting"))?;
    let said = app.run(&Action::ModUpdate {
        name: format!("#{uid}"),
    })?;
    super::mark_read(&mut app.hub, id);
    Ok(said)
}
