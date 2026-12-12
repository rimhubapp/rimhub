//! Proposals: the only way the assistant changes anything. A `propose_*` tool checks its
//! arguments against the app and keeps a [`Proposal`], a list of ordinary `Action`s waiting
//! for the player. `AssistantApprove` runs exactly those Actions, as one undo step; nothing
//! here saves, so `ModsConfig.xml` is untouched until the player presses Save.
//!
//! A proposal remembers the load order it was made against. If that order moved since (a mod
//! was moved, deactivated or removed), Approve refuses and says what changed, so a stale
//! proposal can't undo the player's later edits.

use serde_json::{Value, json};

use super::patch;
use super::tools::{self, Class, Kind, Tool};
use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Screen;
use crate::model::Side;
use crate::{tr, tr_n};

/// Proposals kept; the oldest settled ones go first.
pub const KEPT: usize = 20;
/// Actions one proposal may list.
pub const MOST_ACTIONS: usize = 20;
/// The longest title the model may give a card.
pub const TITLE_CHARS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Approved,
    Dismissed,
}

#[derive(Clone, Debug)]
pub struct Proposal {
    pub id: u64,
    /// The card's heading: ours, from the kind of proposal.
    pub title: String,
    /// A title the model gave, cut and cleaned. A card shows it as the model's words, quoted,
    /// never as RimHub's own heading.
    pub said_title: Option<String>,
    /// What the card says, one line to a change, in the mods' shown names.
    pub lines: Vec<String>,
    /// Run in order on Approve. Mods are named `#uid`.
    pub actions: Vec<Action>,
    /// The mods the actions name, and the active order when the proposal was made.
    mods: Vec<u32>,
    basis: Vec<u32>,
    /// A patch proposal writes a file instead of running Actions.
    pub patch: Option<PatchCard>,
    pub status: Status,
}

/// What a patch proposal shows and writes. Nothing on it has touched the disk.
#[derive(Clone, Debug)]
pub struct PatchCard {
    /// The mod it patches, as named in the list, and its package ID.
    pub target: String,
    pub package: String,
    /// Cleaned: one file under `Patches/`.
    pub file: String,
    pub xml: String,
    /// Where it goes, with the player's folders hidden.
    pub dest: String,
    /// A file of that name is there already, and approving replaces it.
    pub replaces: bool,
}

#[derive(Debug, Default)]
pub struct State {
    pub proposals: Vec<Proposal>,
    next: u64,
    /// A patch being written or taken back on a worker.
    pub busy: Option<patch::Busy>,
}

impl State {
    pub fn get(&self, id: u64) -> Option<&Proposal> {
        self.proposals.iter().find(|p| p.id == id)
    }

    fn add(&mut self, mut p: Proposal) -> u64 {
        self.next += 1;
        p.id = self.next;
        self.proposals.push(p);
        while self.proposals.len() > KEPT {
            let at = self
                .proposals
                .iter()
                .position(|p| p.status != Status::Pending)
                .unwrap_or(0);
            self.proposals.remove(at);
        }
        self.next
    }

    /// `--describe`'s view.
    pub fn describe(&self) -> Value {
        Value::Array(
            self.proposals
                .iter()
                .map(|p| {
                    json!({ "id": p.id, "title": p.title, "assistant_title": p.said_title, "status": p.status, "lines": p.lines,
                            "actions": p.actions,
                            "patch": p.patch.as_ref().map(|c| json!({ "target": c.target, "file": c.file, "bytes": c.xml.len(), "destination": c.dest })) })
                })
                .collect(),
        )
    }
}

pub fn tools() -> Vec<Tool> {
    let names =
        |about: &str| json!({ "type": "array", "items": {"type": "string"}, "description": about });
    let make = |name, about, schema| Tool {
        name,
        kind: Kind::Propose,
        about,
        schema,
        action: None,
    };
    vec![
        make(
            "propose_order",
            "Propose load-order moves. Nothing changes until the player approves. Each move names a mod and `before` or `after` another active mod.",
            json!({ "type": "object", "required": ["moves"], "properties": {
                "moves": { "type": "array", "items": { "type": "object", "required": ["name"],
                    "properties": { "name": {"type": "string"}, "before": {"type": "string"}, "after": {"type": "string"} } } },
                "title": {"type": "string"} } }),
        ),
        make(
            "propose_activation",
            "Propose turning mods on (with their requirements) or off (with their dependents).",
            json!({ "type": "object", "properties": {
                "on": names("Inactive mods to activate"), "off": names("Active mods to deactivate"), "title": {"type": "string"} } }),
        ),
        make(
            "propose_sort",
            "Propose sorting the whole load order with RimHub's rules.",
            json!({ "type": "object", "properties": { "title": {"type": "string"} } }),
        ),
        make(
            "propose_patch",
            "Propose an XML patch for one installed mod. The player sees the XML and approves; RimHub then saves it as one file in its own local mod \"RimHub Patches\" (never in the target mod's folder), which can be undone from History. The XML must have the root <Patch>, only vanilla PatchOperation* classes, and be at most 64 KB. Guard it for the target mod with PatchOperationFindMod or MayRequire.",
            json!({ "type": "object", "required": ["target_mod", "xml"], "properties": {
                "target_mod": {"type": "string", "description": "The installed mod the patch is for: its name or package ID. Used for naming and guidance only."},
                "file": {"type": "string", "description": "A file name for Patches/, such as FixWeapons.xml. Letters, digits, _ and - only; anything else is cleaned."},
                "xml": {"type": "string", "description": "The whole patch file."},
                "title": {"type": "string"} } }),
        ),
        make(
            "propose_hunt",
            "Propose starting the mod hunt to find a mod that breaks the game.",
            json!({ "type": "object", "properties": { "title": {"type": "string"} } }),
        ),
    ]
}

/// What the hunt does, in the words of its card: it is more than a change to the order.
const HUNT_CARD: &str = "Start the mod hunt. It switches mods off in rounds in RimHub's list (the game only gets it when you Save), keeps your current list as \"Before the mod hunt\", writes its progress to bisect.json in RimHub's data folder, copies your newest save to save-before-search there, and deletes older copies beyond the newest three.";

/// `line`, with the other mods an Action will also touch named, as `verb`.
fn also(app: &App, line: String, others: &[u32], verb: &str) -> String {
    if others.is_empty() {
        return line;
    }
    let names: Vec<String> = others.iter().map(|&u| name_of(app, u)).collect();
    format!("{line} (also {verb}: {})", names.join(", "))
}

fn name_of(app: &App, uid: u32) -> String {
    app.mods
        .get(uid)
        .map_or_else(String::new, |m| m.name.clone())
}

fn side_of(app: &App, uid: u32) -> Option<Side> {
    app.mods.place(uid).map(|(s, _)| s)
}

/// The mod a tool argument names, or why not: an unknown mod refuses the whole proposal.
fn mod_named(app: &App, name: &str) -> Result<u32, String> {
    app.find(name).ok_or_else(|| {
        format!("No mod is named {name:?}; check the name or package ID with list_mods")
    })
}

fn names_of(args: &Value, key: &str) -> Result<Vec<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or(format!("`{key}` holds names"))
            })
            .collect(),
        Some(_) => Err(format!("`{key}` must be a list of names")),
    }
}

/// Runs a `propose_*` tool: a card, and nothing else.
pub fn call(app: &mut App, name: &str, args: &Value) -> Result<Value, String> {
    let said_title = args
        .get("title")
        .and_then(Value::as_str)
        .map(|t| {
            t.chars()
                .filter(|c| !c.is_control())
                .take(TITLE_CHARS)
                .collect::<String>()
        })
        .filter(|t| !t.trim().is_empty());
    let (mut actions, mut lines, mut mods) = (Vec::new(), Vec::new(), Vec::new());
    let mut card = None;
    let mut warnings: Vec<String> = Vec::new();
    let default_title = match name {
        "propose_order" => {
            let moves = args
                .get("moves")
                .and_then(Value::as_array)
                .filter(|m| !m.is_empty())
                .ok_or("`moves` must list at least one move")?;
            for m in moves {
                let field = |k: &str| m.get(k).and_then(Value::as_str);
                let uid = mod_named(app, field("name").ok_or("A move needs a `name`")?)?;
                let (target, after) = match (field("before"), field("after")) {
                    (Some(t), None) => (mod_named(app, t)?, false),
                    (None, Some(t)) => (mod_named(app, t)?, true),
                    _ => return Err("A move needs exactly one of `before` or `after`".into()),
                };
                // A move of a mod that isn't active would switch it on without its
                // requirements, so both ends must be in the load order.
                for end in [uid, target] {
                    if side_of(app, end) != Some(Side::Active) {
                        return Err(format!(
                            "{} is not in the load order. Moves are for active mods; use propose_activation to turn it on first",
                            name_of(app, end)
                        ));
                    }
                }
                if uid == target {
                    return Err("A mod can't be moved next to itself".into());
                }
                let (n, t) = (format!("#{uid}"), format!("#{target}"));
                actions.push(if after {
                    Action::MoveAfter { name: n, after: t }
                } else {
                    Action::MoveBefore { name: n, before: t }
                });
                lines.push(format!(
                    "{} {} {}",
                    name_of(app, uid),
                    if after { "after" } else { "before" },
                    name_of(app, target)
                ));
                mods.extend([uid, target]);
            }
            "Load order"
        }
        "propose_activation" => {
            for n in names_of(args, "on")? {
                let uid = mod_named(app, &n)?;
                if side_of(app, uid) == Some(Side::Active) {
                    return Err(format!("{} is already active", name_of(app, uid)));
                }
                actions.push(Action::ActivateWithRequirements {
                    name: format!("#{uid}"),
                });
                // What the Action will also switch on, worked out now so the card says so.
                let needed = app.deps().of(uid).inactive_pull_in.clone();
                lines.push(also(
                    app,
                    format!("Turn on {}", name_of(app, uid)),
                    &needed,
                    "turns on",
                ));
                mods.push(uid);
                mods.extend(needed);
            }
            for n in names_of(args, "off")? {
                let uid = mod_named(app, &n)?;
                if side_of(app, uid) != Some(Side::Active) {
                    return Err(format!("{} is not active", name_of(app, uid)));
                }
                actions.push(Action::DeactivateWithDependents {
                    name: format!("#{uid}"),
                });
                let dependents = app.deps().breaking_active_dependents(&app.mods, uid);
                lines.push(also(
                    app,
                    format!("Turn off {}", name_of(app, uid)),
                    &dependents,
                    "turns off",
                ));
                mods.push(uid);
                mods.extend(dependents);
            }
            if actions.is_empty() {
                return Err("Name at least one mod in `on` or `off`".into());
            }
            "Mods on and off"
        }
        "propose_sort" => {
            actions.push(Action::Sort);
            lines.push("Sort the load order".into());
            "Sort"
        }
        "propose_hunt" => {
            actions.push(Action::HuntStart);
            lines.push(HUNT_CARD.into());
            "Mod hunt"
        }
        "propose_patch" => {
            let (made, notes) = patch_card(app, args)?;
            lines.push(format!(
                "Write Patches/{} into the local mod \"{}\" (made on first use); it patches {}",
                made.file,
                patch::MOD_FOLDER,
                made.target
            ));
            lines.push(format!(
                "Optionally turn on {} (the player may choose Write only)",
                patch::MOD_FOLDER
            ));
            warnings = notes;
            card = Some(made);
            "XML patch"
        }
        _ => return Err(format!("No tool is named {name:?}")),
    };
    if actions.len() > MOST_ACTIONS {
        return Err(format!("A proposal lists {MOST_ACTIONS} changes at most"));
    }
    // Belt and braces: the registry's classes decide what a proposal may hold.
    if actions.iter().any(|a| tools::class(a) != Class::Propose) {
        return Err("That action can't be proposed".into());
    }
    mods.sort_unstable();
    mods.dedup();
    let id = app.assistant.add(Proposal {
        id: 0,
        title: default_title.into(),
        said_title,
        lines: lines.clone(),
        actions,
        mods,
        basis: app.mods.list(Side::Active).to_vec(),
        patch: card,
        status: Status::Pending,
    });
    Ok(
        json!({ "proposal": id, "lines": lines, "warnings": warnings,
               "note": if name == "propose_patch" {
                   "Shown to the player as a card. Nothing has been written. If the player approves, the file is written at once; there is no Save for the patch itself, only for turning its mod on."
               } else {
                   "Shown to the player as a card. Nothing has changed; the player approves, and saves."
               } }),
    )
}

/// Checks a `propose_patch` call: the mod, the XML and the file name. No disk is read.
fn patch_card(app: &App, args: &Value) -> Result<(PatchCard, Vec<String>), String> {
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    let target =
        text("target_mod").ok_or("`target_mod` is required (the mod's name or package ID)")?;
    let xml = text("xml").ok_or("`xml` is required (the whole patch file)")?;
    let uid = mod_named(app, target)?;
    let m = app.mods.get(uid).ok_or("That mod is not in the list")?;
    // A mod that is listed but not on disk can't be patched; made-up data (no game folder) is
    // let through, since nothing is written for it.
    let real = app.game.as_ref().is_some_and(|g| g.paths.game.is_some());
    if real && m.installed.is_none() {
        return Err(format!(
            "{} is not installed, so it can't be patched",
            m.name
        ));
    }
    patch::validate(xml)?;
    let fallback = if m.id.is_empty() { &m.name } else { &m.id };
    let file = patch::clean_file(text("file").unwrap_or(""), fallback);
    let shown = match app.game.as_ref().and_then(|g| g.paths.local_mods()) {
        Some(dir) => patch::destination(&dir, &file),
        None => std::path::Path::new("<the game's Mods folder>")
            .join(patch::MOD_FOLDER)
            .join("Patches")
            .join(&file),
    };
    let dest =
        super::redact::Redactor::new(&super::redact::Env::of(app)).redact(&shown.to_string_lossy());
    let replaces = app
        .game
        .as_ref()
        .and_then(|g| g.paths.local_mods())
        .is_some_and(|dir| patch::existing(&dir, &file).is_some());
    let mut warnings = Vec::new();
    if replaces {
        warnings.push(format!(
            "Patches/{file} exists already in {}; approving replaces it (History restores the old one)",
            patch::MOD_FOLDER
        ));
    }
    if !xml.contains("PatchOperationFindMod") && !xml.contains("MayRequire") {
        warnings.push(format!(
            "The patch isn't guarded: it will log errors when {} is off. Add MayRequire=\"{}\" on the Operation or wrap it in PatchOperationFindMod",
            m.name, m.id
        ));
    }
    Ok((
        PatchCard {
            target: m.name.clone(),
            package: m.id.clone(),
            file,
            xml: xml.to_owned(),
            dest,
            replaces,
        },
        warnings,
    ))
}

/// Why the proposal no longer fits the load order, or `None` when it does.
fn stale(app: &App, p: &Proposal) -> Option<String> {
    for &uid in &p.mods {
        if app.mods.get(uid).is_none() || app.mods.is_pending(uid) {
            return Some(tr!(
                "{} is no longer in the mod list, so this proposal is out of date. Ask again.",
                name_of(app, uid)
            ));
        }
    }
    if p.mods.is_empty() || app.mods.list(Side::Active) == p.basis.as_slice() {
        return None;
    }
    let before = |uid: u32| p.basis.iter().position(|&u| u == uid);
    let now = |uid: u32| app.mods.list(Side::Active).iter().position(|&u| u == uid);
    // Which of the mods it names moved, to say so.
    let moved = p.mods.iter().find(|&&u| before(u) != now(u));
    // Only the mods around the ones it names can change what a move means; a mod added or
    // moved elsewhere that shifts them all counts too, so any change refuses.
    Some(match moved {
        Some(&uid) => tr!(
            "{} has moved since this was proposed, so it is out of date. Ask again.",
            name_of(app, uid)
        ),
        None => {
            tr("The load order changed since this was proposed, so it is out of date. Ask again.")
                .into()
        }
    })
}

/// `AssistantApprove`, `AssistantDismiss` and `AssistantView`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    let id = match action {
        Action::AssistantApprove { id }
        | Action::AssistantApproveOnly { id }
        | Action::AssistantDismiss { id }
        | Action::AssistantView { id } => *id,
        _ => return Err(tr("Not an assistant action").into()),
    };
    let p = app
        .assistant
        .get(id)
        .cloned()
        .ok_or_else(|| tr("That proposal is no longer there").to_owned())?;
    if let Action::AssistantView { .. } = action {
        let first = p.mods.first().copied();
        app.run(&Action::Screen {
            screen: Screen::Mods,
        })?;
        if let Some(uid) = first {
            app.run(&Action::Select {
                name: format!("#{uid}"),
            })?;
        }
        return Ok(tr!("Showing {} on the Mods screen", p.title));
    }
    match p.status {
        Status::Approved => return Err(tr("That proposal was already approved").into()),
        Status::Dismissed => return Err(tr("That proposal was already dismissed").into()),
        Status::Pending => {}
    }
    let set = |app: &mut App, status| {
        if let Some(p) = app.assistant.proposals.iter_mut().find(|p| p.id == id) {
            p.status = status;
        }
    };
    if let Action::AssistantDismiss { .. } = action {
        if patch::writing(app, id) {
            return Err(tr("The patch is being written; wait for it to finish").into());
        }
        set(app, Status::Dismissed);
        return Ok(tr("Dismissed the assistant's proposal").into());
    }
    if let Some(card) = &p.patch {
        let activate = matches!(action, Action::AssistantApprove { .. });
        return patch::approve(app, id, card, activate);
    }
    if matches!(action, Action::AssistantApproveOnly { .. }) {
        return Err(tr("Only a patch can be approved without turning anything on").into());
    }
    if let Some(why) = stale(app, &p) {
        return Err(why);
    }
    // Exactly the listed Actions, one undo step. A failure puts back what ran.
    // The group makes it one step even when the undo stack is full, and a failure puts back
    // the order it began from without touching undo or redo.
    app.mods.begin_group();
    for a in &p.actions {
        if let Err(why) = app.run(a) {
            app.mods.abort_group();
            return Err(why);
        }
    }
    app.mods.end_group();
    set(app, Status::Approved);
    Ok(tr_n!(
        p.actions.len(),
        "Applied {} change from the assistant. Undo takes it back; Save writes it.",
        "Applied {} changes from the assistant. Undo takes them back; Save writes them."
    ))
}
