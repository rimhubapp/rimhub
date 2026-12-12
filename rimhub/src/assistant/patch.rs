//! A8: XML patches the assistant proposes and the player approves. An approved patch is one
//! file in a local mod RimHub owns, `<game>/Mods/RimHub Patches/Patches/<file>`. This is the
//! single place RimHub writes into the game's folder besides `ModsConfig.xml`, so it is
//! narrow on purpose:
//!
//! - the folder is made only when it isn't there; one that exists is used only when RimHub's
//!   marker (or its package ID) says RimHub made it, so a player's own mod of that name is
//!   never touched;
//! - the file name is cleaned to `[A-Za-z0-9_-]+.xml`, and nothing the model names is ever a
//!   path, so another mod's folder can't be reached;
//! - the bytes a write replaces are kept in RimHub's own data folder first, and the journal
//!   entry (`assistant-patch`) takes the write back byte for byte, unless the file was
//!   changed since;
//! - all disk work runs on a worker thread, and the checks below run before anything is
//!   offered to the player.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};

use rimstack_core::mods::library::Library;
use serde_json::{Value, json};

use crate::app::{Action, App};
use crate::copy_removal::plain_dir;
use crate::language::tr;
use crate::model::Side;
use crate::{mod_settings::write::sha256, tr};

pub const JOURNAL: &str = "assistant-patch";
/// The folder the mod lives in, under the game's `Mods`.
pub const MOD_FOLDER: &str = "RimHub Patches";
pub const PACKAGE_ID: &str = "rimhub.patches";
/// Proves a folder of that name is RimHub's own.
const MARKER: &str = "RimHubPatches.marker";
/// The most a patch file may hold.
pub const MAX_BYTES: usize = 64 * 1024;
const DEEPEST: usize = 16;

/// The vanilla `PatchOperation*` classes a patch may use.
pub const OPERATIONS: [&str; 13] = [
    "PatchOperationAdd",
    "PatchOperationInsert",
    "PatchOperationRemove",
    "PatchOperationReplace",
    "PatchOperationAttributeAdd",
    "PatchOperationAttributeSet",
    "PatchOperationAttributeRemove",
    "PatchOperationAddModExtension",
    "PatchOperationSetName",
    "PatchOperationConditional",
    "PatchOperationSequence",
    "PatchOperationFindMod",
    "PatchOperationTest",
];

/// Checks a patch before it is offered: size, well-formed XML, root `<Patch>`, only
/// `<Operation>` below it, and every operation (also those nested in `match`, `nomatch` and
/// `operations`) of a known vanilla class.
pub fn validate(xml: &str) -> Result<(), String> {
    if xml.trim().is_empty() {
        return Err("`xml` is empty".into());
    }
    if xml.len() > MAX_BYTES {
        return Err(format!(
            "The patch is {} bytes; {MAX_BYTES} is the most. Split it into smaller patches",
            xml.len()
        ));
    }
    // The file is written as UTF-8, so a declaration of another encoding would be a lie.
    let head = xml.trim_start_matches('\u{feff}').trim_start();
    if let Some(declaration) = head
        .strip_prefix("<?xml")
        .and_then(|r| r.split("?>").next())
    {
        let lower = declaration.to_ascii_lowercase();
        if let Some(at) = lower.find("encoding") {
            let value: String = lower[at + 8..]
                .chars()
                .skip_while(|c| !matches!(c, '"' | '\''))
                .skip(1)
                .take_while(|c| !matches!(c, '"' | '\''))
                .collect();
            if value != "utf-8" {
                return Err(format!(
                    "The XML declaration says encoding {value:?}; patches are UTF-8. Drop the encoding or use utf-8"
                ));
            }
        }
    }
    let doc = roxmltree::Document::parse(xml)
        .map_err(|why| format!("The patch is not well-formed XML: {why}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "Patch" {
        return Err(format!(
            "The root element must be <Patch>, not <{}>",
            root.tag_name().name()
        ));
    }
    let mut seen = 0;
    for child in root.children().filter(roxmltree::Node::is_element) {
        if child.tag_name().name() != "Operation" {
            return Err(format!(
                "<Patch> holds <Operation> elements, not <{}>",
                child.tag_name().name()
            ));
        }
        operation(child, 0)?;
        seen += 1;
    }
    if seen == 0 {
        return Err("<Patch> holds no <Operation>".into());
    }
    Ok(())
}

fn operation(node: roxmltree::Node, depth: usize) -> Result<(), String> {
    if depth > DEEPEST {
        return Err("The operations are nested too deeply".into());
    }
    let class = node.attribute("Class").ok_or_else(|| {
        format!(
            "<{}> needs a Class (one of the vanilla PatchOperation classes)",
            node.tag_name().name()
        )
    })?;
    if !OPERATIONS.contains(&class) {
        return Err(format!(
            "{class:?} is not a vanilla patch operation RimHub accepts. Use one of: {}",
            OPERATIONS.join(", ")
        ));
    }
    for child in node.children().filter(roxmltree::Node::is_element) {
        match child.tag_name().name() {
            "match" | "nomatch" => operation(child, depth + 1)?,
            "operations" => {
                for li in child.children().filter(roxmltree::Node::is_element) {
                    operation(li, depth + 1)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// A file name that can only be one file under `Patches/`: the last part of what was given,
/// each other character made `_`, `.xml` added, at most 60 characters before it. `fallback`
/// names it when nothing usable is left.
pub fn clean_file(raw: &str, fallback: &str) -> String {
    let part = |text: &str| -> String {
        let last = text.rsplit(['/', '\\']).next().unwrap_or("").trim();
        let stem = match last
            .len()
            .checked_sub(4)
            .filter(|&at| last.is_char_boundary(at))
        {
            Some(at) if last[at..].eq_ignore_ascii_case(".xml") => &last[..at],
            _ => last,
        };
        let name: String = stem
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(60)
            .collect();
        name.trim_matches('_').to_owned()
    };
    let mut name = Some(part(raw))
        .filter(|n| !n.is_empty())
        .or_else(|| Some(part(fallback)).filter(|n| !n.is_empty()))
        .unwrap_or_else(|| "patch".into());
    let upper = name.to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ["COM", "LPT"].iter().any(|p| {
            upper
                .strip_prefix(p)
                .is_some_and(|n| n.len() == 1 && n != "0" && n.bytes().all(|b| b.is_ascii_digit()))
        });
    if device {
        name = format!("patch-{name}");
    }
    format!("{name}.xml")
}

/// Where the file goes, for the card: nothing here touches the disk.
pub fn destination(mods_dir: &Path, file: &str) -> PathBuf {
    mods_dir.join(MOD_FOLDER).join("Patches").join(file)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn about(version: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModMetaData>\n  <name>{MOD_FOLDER}</name>\n  <author>RimHub</author>\n  <packageId>{PACKAGE_ID}</packageId>\n  <supportedVersions>\n    <li>{}</li>\n  </supportedVersions>\n  <description>XML patches made by RimHub's assistant, each one approved by the player. To remove a patch, use History in RimHub and take it back, or delete its file in the Patches folder. To remove everything, turn this mod off and delete this folder.</description>\n</ModMetaData>\n",
        escape(version)
    )
}

/// Everything the writer needs, copied out of the app so a worker can run it.
#[derive(Clone, Debug)]
pub struct Job {
    pub mods_dir: PathBuf,
    /// RimHub's own folder, where the bytes a write replaces are kept.
    pub own: Option<PathBuf>,
    pub file: String,
    pub xml: String,
    pub version: String,
}

/// What a finished write says, and how to take it back.
#[derive(Debug)]
pub struct Done {
    pub what: String,
    pub undo: Value,
}

/// Backup sets kept; older ones go when a new one is made.
const PRUNE_TO: usize = 50;

/// Keeps the newest `keep` backup sets (named `<seconds>-<n>`).
fn prune(root: &Path, keep: usize) {
    let Ok(read) = fs::read_dir(root) else { return };
    let key = |name: &str| {
        let (a, b) = name.split_once('-').unwrap_or((name, "0"));
        (a.parse::<u64>().unwrap_or(0), b.parse::<u64>().unwrap_or(0))
    };
    let mut sets: Vec<String> = read
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    sets.sort_by_key(|n| key(n));
    let extra = sets.len().saturating_sub(keep);
    for name in &sets[..extra] {
        let _ = fs::remove_dir_all(root.join(name));
    }
}

static SETS: AtomicUsize = AtomicUsize::new(0);

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn backups(own: &Path) -> PathBuf {
    own.join("assistant-patches").join("backups")
}

fn is_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
}

/// RimHub made this folder: its marker file is there. A package ID alone proves nothing, since
/// a player's own mod could carry it.
fn ours(folder: &Path) -> bool {
    let about_dir = folder.join("About");
    plain_dir(&about_dir) && is_file(&about_dir.join(MARKER))
}

/// The versions `About.xml` lists, when it can be read.
fn listed_versions(about_xml: &Path) -> Option<Vec<String>> {
    let text = fs::read_to_string(about_xml).ok()?;
    let doc = roxmltree::Document::parse(&text).ok()?;
    let versions = doc
        .descendants()
        .find(|n| n.has_tag_name("supportedVersions"))?;
    Some(
        versions
            .children()
            .filter(|n| n.has_tag_name("li"))
            .filter_map(|n| n.text().map(|t| t.trim().to_owned()))
            .collect(),
    )
}

/// RimHub's own About.xml is rewritten with the game's version added when it lacks it, so the
/// game doesn't call the mod outdated. A file that can't be read is left alone.
fn keep_version_listed(folder: &Path, version: &str) -> Result<(), String> {
    let path = folder.join("About").join("About.xml");
    if !is_file(&path) {
        return Ok(());
    }
    let Some(mut listed) = listed_versions(&path) else {
        return Ok(());
    };
    if listed.iter().any(|v| v == version) {
        return Ok(());
    }
    listed.push(version.to_owned());
    let items: String = listed
        .iter()
        .map(|v| format!("    <li>{}</li>\n", escape(v)))
        .collect();
    let fresh = about(version).replace(&format!("    <li>{}</li>\n", escape(version)), &items);
    put(&path, fresh.as_bytes())
}

/// The file in `Patches/` that `file` names, compared without case (Windows and macOS see
/// `Fix.xml` and `fix.xml` as one file), by its real name. One folder listing.
pub fn existing(mods_dir: &Path, file: &str) -> Option<String> {
    let dir = mods_dir.join(MOD_FOLDER).join("Patches");
    if !plain_dir(&dir) {
        return None;
    }
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .find(|name| name.eq_ignore_ascii_case(file))
}

/// Writes `bytes` to `target` through a temporary file beside it, so a failure never leaves
/// half a patch, and reads it back.
fn put(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = target.parent().ok_or("No folder to write in")?;
    let temp = dir.join(format!(
        ".rimhub-{}-{}.tmp",
        std::process::id(),
        SETS.fetch_add(1, Ordering::Relaxed)
    ));
    let said = |why: std::io::Error| tr!("Could not write {}: {}", target.display(), why);
    fs::write(&temp, bytes).map_err(said)?;
    if let Err(why) = fs::rename(&temp, target) {
        let _ = fs::remove_file(&temp);
        return Err(said(why));
    }
    if fs::read(target).ok().as_deref() != Some(bytes) {
        return Err(tr!("{} doesn't read back as written", target.display()));
    }
    Ok(())
}

/// Writes the patch. Blocks on the disk: call it from a worker.
pub fn write(job: &Job) -> Result<Done, String> {
    // The Mods folder itself may be a link (kept on another drive): that one level is followed,
    // once. Everything below it must be plain folders.
    let mods_dir = match fs::symlink_metadata(&job.mods_dir) {
        Err(_) => return Err(tr("The game's Mods folder was not found").into()),
        Ok(_) if plain_dir(&job.mods_dir) => job.mods_dir.clone(),
        Ok(_) => fs::canonicalize(&job.mods_dir)
            .ok()
            .filter(|real| plain_dir(real))
            .ok_or_else(|| {
                tr("The game's Mods folder is not a folder RimHub can write to").to_owned()
            })?,
    };
    let folder = mods_dir.join(MOD_FOLDER);
    let file = clean_file(&job.file, "");
    let mut created_mod = false;
    match fs::symlink_metadata(&folder) {
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
            // The folder itself first, and cleaned up only if this made it: one that appeared
            // since the check above is somebody else's.
            fs::create_dir(&folder)
                .map_err(|why| tr!("Could not make {}: {}", folder.display(), why))?;
            let made = (|| -> std::io::Result<()> {
                fs::create_dir(folder.join("About"))?;
                fs::write(folder.join("About").join("About.xml"), about(&job.version))?;
                fs::write(
                    folder.join("About").join(MARKER),
                    "RimHub made this mod. It holds patches the assistant proposed and you approved.\n",
                )?;
                fs::create_dir(folder.join("Patches"))
            })();
            if let Err(why) = made {
                let _ = fs::remove_dir_all(&folder);
                return Err(tr!("Could not make {}: {}", folder.display(), why));
            }
            created_mod = true;
        }
        Err(why) => return Err(tr!("Could not open {}: {}", folder.display(), why)),
        Ok(_) => {
            if !plain_dir(&folder) || !ours(&folder) {
                return Err(tr!(
                    "{} is there already and RimHub didn't make it, so nothing was written. Rename it or move it away.",
                    folder.display()
                ));
            }
            keep_version_listed(&folder, &job.version)?;
        }
    }
    let patches = folder.join("Patches");
    if fs::symlink_metadata(&patches).is_err() {
        fs::create_dir(&patches)
            .map_err(|why| tr!("Could not make {}: {}", patches.display(), why))?;
    }
    if !plain_dir(&patches) {
        return Err(tr!("{} is not a plain folder", patches.display()));
    }
    let target = patches.join(&file);
    let old = match fs::symlink_metadata(&target) {
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => None,
        Ok(_) if is_file(&target) => Some(
            fs::read(&target).map_err(|why| tr!("Could not read {}: {}", target.display(), why))?,
        ),
        _ => return Err(tr!("{} is not a plain file", target.display())),
    };
    // The old bytes are kept first; if that fails, nothing is changed.
    let backup = match &old {
        None => None,
        Some(bytes) => {
            let own = job.own.as_ref().ok_or_else(|| {
                tr("RimHub has no folder of its own to keep the old file in, so it won't replace it")
            })?;
            let id = format!("{}-{}", now(), SETS.fetch_add(1, Ordering::Relaxed));
            let set = backups(own).join(&id);
            fs::create_dir_all(&set)
                .and_then(|()| fs::write(set.join(&file), bytes))
                .map_err(|why| {
                    tr!(
                        "The old file couldn't be kept, so nothing was changed: {}",
                        why
                    )
                })?;
            prune(&backups(own), PRUNE_TO);
            Some(id)
        }
    };
    put(&target, job.xml.as_bytes())?;
    let replaced = old.is_some();
    Ok(Done {
        what: if replaced {
            tr!("Replaced Patches/{} in {}", file, MOD_FOLDER)
        } else {
            tr!("Added Patches/{} to {}", file, MOD_FOLDER)
        },
        undo: json!({
            "mods_dir": job.mods_dir, "file": file, "created_mod": created_mod,
            "backup": backup, "sha": sha256(job.xml.as_bytes()),
        }),
    })
}

/// Takes a write back: deletes a new file, or puts the old bytes back, unless the file is no
/// longer what RimHub wrote. Blocks on the disk.
pub fn undo(own: Option<&Path>, undo: &Value) -> Result<String, String> {
    let unreadable = || tr("This change can't be read, so it can't be taken back").to_owned();
    let text = |key: &str| undo.get(key).and_then(Value::as_str);
    let (mods_dir, file, sha) = (
        text("mods_dir").ok_or_else(unreadable)?,
        text("file").ok_or_else(unreadable)?,
        text("sha").ok_or_else(unreadable)?,
    );
    // The name is cleaned again: a journal edited by hand can't point outside Patches/.
    if clean_file(file, "") != file {
        return Err(unreadable());
    }
    let folder = Path::new(mods_dir).join(MOD_FOLDER);
    if !plain_dir(&folder) || !ours(&folder) {
        return Err(tr("RimHub Patches is no longer there as RimHub made it").into());
    }
    let target = folder.join("Patches").join(file);
    let now = if is_file(&target) {
        fs::read(&target).ok()
    } else {
        None
    };
    let Some(now) = now else {
        return Err(tr!("Patches/{} is no longer there", file));
    };
    if sha256(&now) != sha {
        return Err(tr!(
            "Patches/{} was changed after RimHub wrote it, so it is left as it is",
            file
        ));
    }
    match text("backup") {
        None => {
            fs::remove_file(&target)
                .map_err(|why| tr!("Could not delete {}: {}", target.display(), why))?;
            Ok(tr!("Took back the patch: deleted Patches/{}", file))
        }
        Some(id) => {
            if id.contains(['/', '\\', ':']) || id.contains("..") {
                return Err(unreadable());
            }
            let own = own.ok_or_else(|| {
                tr("RimHub has no folder of its own to read the old file from").to_owned()
            })?;
            let kept = backups(own).join(id).join(file);
            let bytes = fs::read(&kept)
                .map_err(|_| tr("The old file is no longer kept, so this can't be taken back"))?;
            put(&target, &bytes)?;
            let _ = fs::remove_dir_all(backups(own).join(id));
            Ok(tr!(
                "Took back the patch: put the earlier Patches/{} back",
                file
            ))
        }
    }
}

/// What a worker hands back.
pub struct Out {
    pub done: Result<Done, String>,
    /// The library read again after a write, so the new mod shows.
    pub fresh: Option<(Library, u64)>,
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// Approving this proposal; turn the mod on afterwards.
    Approve { proposal: u64, activate: bool },
    /// Taking back this journal entry.
    Back { entry: u64 },
}

pub struct Busy {
    kind: Kind,
    rx: Receiver<Out>,
}

impl std::fmt::Debug for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Busy({:?})", self.kind)
    }
}

/// This proposal's write is running.
pub fn writing(app: &App, proposal: u64) -> bool {
    matches!(
        app.assistant.busy.as_ref().map(|b| b.kind),
        Some(Kind::Approve { proposal: p, .. }) if p == proposal
    )
}

pub fn busy(app: &App) -> bool {
    app.assistant.busy.is_some()
}

fn job_of(app: &App, card: &super::proposals::PatchCard) -> Result<Job, String> {
    let game = app
        .game
        .as_ref()
        .ok_or(tr("Patches need the installed game"))?;
    let mods_dir = game
        .paths
        .local_mods()
        .ok_or(tr("RimHub doesn't know where the game's Mods folder is"))?;
    let version = Some(game.library.game_version.clone())
        .filter(|v| !v.trim().is_empty())
        .ok_or(tr("RimHub can't tell which version of the game this is"))?;
    Ok(Job {
        mods_dir,
        own: app.mod_settings.own.clone(),
        file: card.file.clone(),
        xml: card.xml.clone(),
        version,
    })
}

/// Runs `work` on a worker, or inline when there is no window to wake.
fn start(
    app: &mut App,
    kind: Kind,
    work: impl FnOnce() -> Out + Send + 'static,
) -> Result<String, String> {
    if app.assistant.busy.is_some() {
        return Err(tr("Still writing a patch").into());
    }
    let working = match kind {
        Kind::Approve { .. } => tr("Writing the patch…"),
        Kind::Back { .. } => tr("Taking back the patch…"),
    };
    let Some(waker) = app.waker.clone() else {
        let out = work();
        return land(app, kind, out);
    };
    let (tx, rx) = channel();
    let locale = crate::language::current_locale();
    std::thread::Builder::new()
        .name("assistant-patch".into())
        .spawn(move || {
            crate::language::install(Some(locale));
            let _ = tx.send(work());
            waker();
        })
        .map_err(|why| tr!("Could not start writing: {}", why))?;
    app.assistant.busy = Some(Busy { kind, rx });
    Ok(working.into())
}

/// Writes an approved patch proposal. The proposal is marked approved when the write lands.
pub fn approve(
    app: &mut App,
    proposal: u64,
    card: &super::proposals::PatchCard,
    activate: bool,
) -> Result<String, String> {
    if app.assistant.busy.is_some() {
        return Err(tr("Still writing a patch").into());
    }
    let job = job_of(app, card)?;
    // The file may have appeared since the card was made: say so before replacing it.
    if !card.replaces && existing(&job.mods_dir, &card.file).is_some() {
        if let Some(p) = app
            .assistant
            .proposals
            .iter_mut()
            .find(|p| p.id == proposal)
            && let Some(c) = p.patch.as_mut()
        {
            c.replaces = true;
        }
        return Err(tr!(
            "Patches/{} exists now and would be replaced. Check the card, then approve again.",
            card.file
        ));
    }
    let (home, paths) = app
        .game
        .as_ref()
        .map(|g| (g.home.clone(), g.paths.clone()))
        .unwrap_or_default();
    start(app, Kind::Approve { proposal, activate }, move || {
        let done = write(&job);
        let fresh = done
            .is_ok()
            .then(|| crate::game::Game::load(home, &paths).ok())
            .flatten()
            .map(|g| (g.library, g.mod_stamp));
        Out { done, fresh }
    })
}

/// The journal's take-back for `assistant-patch`.
pub fn take_back(app: &mut App, entry: &crate::history::Entry) -> Result<String, String> {
    let folder = entry.undo.get("mods_dir").and_then(Value::as_str);
    let here = app
        .game
        .as_ref()
        .and_then(|g| g.paths.local_mods())
        .map(|p| p.to_string_lossy().into_owned());
    if folder.is_none() || folder.map(str::to_owned) != here {
        return Err(tr("That patch was written for another game folder").into());
    }
    let (own, undo_value, entry_id) = (app.mod_settings.own.clone(), entry.undo.clone(), entry.id);
    start(app, Kind::Back { entry: entry_id }, move || Out {
        done: undo(own.as_deref(), &undo_value).map(|said| Done {
            what: said,
            undo: Value::Null,
        }),
        fresh: None,
    })
}

pub fn poll(app: &mut App) -> bool {
    let Some(busy) = &app.assistant.busy else {
        return false;
    };
    let kind = busy.kind;
    let out = match busy.rx.try_recv() {
        Ok(out) => out,
        Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Out {
            done: Err(tr("The patch stopped before it finished").into()),
            fresh: None,
        },
    };
    app.assistant.busy = None;
    app.notice = land(app, kind, out).unwrap_or_else(|why| why);
    true
}

fn land(app: &mut App, kind: Kind, out: Out) -> Result<String, String> {
    let done = out.done?;
    match kind {
        Kind::Back { entry } => {
            app.history.took_back(entry);
            Ok(done.what)
        }
        Kind::Approve { proposal, activate } => {
            if let Some(p) = app
                .assistant
                .proposals
                .iter_mut()
                .find(|p| p.id == proposal)
            {
                p.status = super::proposals::Status::Approved;
            }
            let file = done
                .undo
                .get("file")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            app.history.note(JOURNAL, "sliders", done.what, done.undo);
            if let Some((library, stamp)) = out.fresh
                && app.game.is_some()
            {
                crate::live::take_library(app, library, stamp);
            }
            let on = |app: &App, uid| app.mods.place(uid).map(|(s, _)| s) == Some(Side::Active);
            Ok(match app.find(PACKAGE_ID) {
                Some(uid) if on(app, uid) => tr!(
                    "Wrote {} into RimHub Patches; the mod is already on. History can take the patch back.",
                    file
                ),
                Some(uid) if activate => {
                    match app.run(&Action::ActivateWithRequirements {
                        name: format!("#{uid}"),
                    }) {
                        Ok(_) => tr!(
                            "Wrote {} into RimHub Patches and turned the mod on. Save writes the load order; History can take the patch back.",
                            file
                        ),
                        Err(why) => tr!(
                            "Wrote {} into RimHub Patches, but the mod could not be turned on: {}",
                            file,
                            why
                        ),
                    }
                }
                _ => tr!(
                    "Wrote {} into RimHub Patches; the mod is off. Turn it on for the patch to apply. History can take the patch back.",
                    file
                ),
            })
        }
    }
}
