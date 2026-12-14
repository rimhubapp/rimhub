//! History: the load orders RimHub kept just before it changed one ("Earlier"), and the journal
//! of what RimHub changed ("What RimHub changed"), each change with a way to take it back.
//!
//! **Earlier.** Before saving, sorting, using another list (a list, an earlier order, a change
//! taken back) or starting the mod hunt, the load order as it was is kept here, newest first.
//! Restoring one puts it back in the load order as one undo step; nothing reaches the game until
//! Save. `crate::app::App::run` takes them, around the actions that change the order this way.
//!
//! **The journal.** Each entry says what changed, when, and how to take it back: a `kind` naming
//! the writer that made it, and an `undo` that only that writer reads. The journal never looks
//! inside `undo`; it stores the entry and, when the player takes it back, hands it to the take-back
//! the writer registered for its kind (`History::register`, from `App::with`). A new writer (a
//! mod-settings editor, say) adds entries with `History::note` and registers its own take-back,
//! without a change here. A writer marks its entry taken back (`History::took_back`) once the
//! change really is undone, which for a writer working on a thread is when its job lands.
//!
//! **Where it lives, and how much.** One file, `<data>/RimHub/history.json` (`brand::FOLDER`),
//! read on a thread when the window opens and written on a thread of its own after each change;
//! nothing is written until the read has landed, so a quick first change can't overwrite the
//! file with less. Both lists are bounded by count and by bytes, the oldest going first. Headless
//! runs and made-up mods keep their history for the run only.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::Waker;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app::App;
use crate::language::tr;

/// Earlier load orders kept, at most, and their size on disk, at most.
pub const EARLIER_KEPT: usize = 30;
pub const EARLIER_BYTES: usize = 512 * 1024;
/// Journal entries kept, at most, and their size on disk, at most.
pub const JOURNAL_KEPT: usize = 200;
pub const JOURNAL_BYTES: usize = 256 * 1024;

/// Why an earlier load order was kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    Save,
    Sort,
    List,
    Hunt,
}

impl Why {
    pub fn said(self) -> &'static str {
        match self {
            Why::Save => tr("Before saving"),
            Why::Sort => tr("Before sorting"),
            Why::List => tr("Before using another list"),
            Why::Hunt => tr("Before the mod hunt"),
        }
    }
}

/// A load order as it was, by the IDs lists name mods by (`crate::lists::id_of`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Earlier {
    pub id: u64,
    /// Seconds since 1970.
    pub at: u64,
    pub why: Why,
    pub ids: Vec<String>,
}

/// One change RimHub made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    /// Seconds since 1970.
    pub at: u64,
    /// The writer that made it, whose take-back reads `undo`.
    pub kind: String,
    /// The icon its row shows, by name (`ui::lists` draws the names it knows, a clock otherwise).
    #[serde(default)]
    pub icon: String,
    /// One line, in the language on screen when it was made.
    pub what: String,
    /// What the writer needs to take it back; the journal never reads it. `null` for an entry
    /// that's only a record (a Steam update, say), which shows no Take back.
    #[serde(default)]
    pub undo: Value,
    #[serde(default)]
    pub taken_back: bool,
}

/// What `history.json` holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// Oldest first.
    #[serde(default)]
    pub earlier: Vec<Earlier>,
    /// Oldest first.
    #[serde(default)]
    pub journal: Vec<Entry>,
    /// Past every id given, shared by both lists.
    #[serde(default)]
    pub next: u64,
}

/// Takes back a journal entry of the kind it was registered for: a sentence for the status bar,
/// or one saying why it can't.
pub type TakeBack = fn(&mut App, &Entry) -> Result<String, String>;

type Writer = (Sender<Kept>, Receiver<String>);

#[derive(Default)]
pub struct History {
    pub kept: Kept,
    /// `history.json`; `None` keeps the history for this run only.
    pub path: Option<PathBuf>,
    takers: BTreeMap<String, TakeBack>,
    reading: Option<Receiver<Kept>>,
    /// Changed while the read was under way: written once it lands.
    unwritten: bool,
    writer: Option<Writer>,
}

/// `<data>/RimHub/history.json`, beside the lists folder.
pub fn default_file() -> Option<PathBuf> {
    let (own, _) = crate::lists::default_dirs();
    Some(own?.parent()?.join("history.json"))
}

fn read_file(path: &std::path::Path) -> Kept {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut kept: Kept = serde_json::from_str(&text).unwrap_or_default();
    // A file written by hand, or damaged, still keeps ids apart and stays within bounds.
    let most = kept
        .earlier
        .iter()
        .map(|e| e.id)
        .chain(kept.journal.iter().map(|e| e.id))
        .max();
    kept.next = kept.next.max(most.map_or(1, |m| m + 1));
    bound(&mut kept);
    kept
}

/// Drops the oldest of each list until it's within its count and bytes.
fn bound(kept: &mut Kept) {
    fn trim<T: Serialize>(items: &mut Vec<T>, most: usize, bytes: usize) {
        if items.len() > most {
            items.drain(..items.len() - most);
        }
        let size = |t: &T| serde_json::to_vec(t).map_or(0, |v| v.len() + 1);
        let mut total: usize = items.iter().map(size).sum();
        let mut drop = 0;
        while total > bytes && drop < items.len() {
            total -= size(&items[drop]);
            drop += 1;
        }
        items.drain(..drop);
    }
    trim(&mut kept.earlier, EARLIER_KEPT, EARLIER_BYTES);
    trim(&mut kept.journal, JOURNAL_KEPT, JOURNAL_BYTES);
}

fn now() -> u64 {
    crate::launches::now()
}

impl History {
    /// Keeps the history in `path` from now on, read again from there; the take-backs stay.
    pub fn attach(&mut self, path: Option<PathBuf>) {
        let takers = std::mem::take(&mut self.takers);
        *self = History {
            path,
            takers,
            ..History::default()
        };
    }

    /// The take-back for entries of `kind`.
    pub fn register(&mut self, kind: &str, take_back: TakeBack) {
        self.takers.insert(kind.to_string(), take_back);
    }

    pub fn taker(&self, kind: &str) -> Option<TakeBack> {
        self.takers.get(kind).copied()
    }

    /// Reads the file: on a thread with a window, in place without.
    pub fn read(&mut self, waker: Option<&Waker>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(read_file(&path));
                    waker();
                });
                self.reading = Some(rx);
            }
            None => self.landed(read_file(&path)),
        }
    }

    /// What was read, with anything kept meanwhile after it, numbered past the file's. An entry's
    /// `undo` never names another entry by id, so renumbering them is safe.
    fn landed(&mut self, mut read: Kept) {
        let meanwhile = std::mem::take(&mut self.kept);
        for mut e in meanwhile.earlier {
            e.id = read.next;
            read.next += 1;
            read.earlier.push(e);
        }
        for mut e in meanwhile.journal {
            e.id = read.next;
            read.next += 1;
            read.journal.push(e);
        }
        bound(&mut read);
        self.kept = read;
        if std::mem::take(&mut self.unwritten) {
            self.changed();
        }
    }

    /// Lands a finished read; `Some` when a write failed, for the status bar.
    pub fn poll(&mut self) -> (bool, Option<String>) {
        let mut changed = false;
        if let Some(rx) = &self.reading
            && let Ok(read) = rx.try_recv()
        {
            self.reading = None;
            self.landed(read);
            changed = true;
        }
        let failed = self
            .writer
            .as_ref()
            .and_then(|(_, heard)| heard.try_recv().ok())
            .map(|why| crate::tr!("The history wasn't kept on disk: {}", why));
        (changed, failed)
    }

    fn changed(&mut self) {
        bound(&mut self.kept);
        let Some(path) = self.path.clone() else {
            return;
        };
        if self.reading.is_some() {
            self.unwritten = true;
            return;
        }
        let writer = self.writer.get_or_insert_with(|| {
            let (tx, rx) = channel::<Kept>();
            let (said, heard) = channel();
            std::thread::spawn(move || {
                while let Ok(mut kept) = rx.recv() {
                    // Only the newest of a burst is worth writing.
                    while let Ok(newer) = rx.try_recv() {
                        kept = newer;
                    }
                    let written = serde_json::to_string(&kept)
                        .map_err(|e| e.to_string())
                        .and_then(|text| {
                            rimstack_core::base::atomic_file::write(&path, text)
                                .map_err(|e| e.to_string())
                        });
                    if let Err(why) = written {
                        let _ = said.send(why);
                    }
                }
            });
            (tx, heard)
        });
        let _ = writer.0.send(self.kept.clone());
    }

    /// From 1, in the order made.
    fn next_id(&mut self) -> u64 {
        let id = self.kept.next.max(1);
        self.kept.next = id + 1;
        id
    }

    /// Keeps `ids` as the load order before a change; the newest's id when it's the same order.
    pub fn remember(&mut self, why: Why, ids: Vec<String>) -> u64 {
        if let Some(newest) = self.kept.earlier.last_mut()
            && newest.ids == ids
        {
            return newest.id;
        }
        let id = self.next_id();
        self.kept.earlier.push(Earlier {
            id,
            at: now(),
            why,
            ids,
        });
        self.changed();
        id
    }

    /// Adds a change to the journal; its id.
    pub fn note(&mut self, kind: &str, icon: &str, what: String, undo: Value) -> u64 {
        let id = self.next_id();
        self.kept.journal.push(Entry {
            id,
            at: now(),
            kind: kind.into(),
            icon: icon.into(),
            what,
            undo,
            taken_back: false,
        });
        self.changed();
        id
    }

    /// Adds a change that can't be taken back (a Steam update, say), only to say it happened.
    pub fn log(&mut self, kind: &str, icon: &str, what: String) -> u64 {
        self.note(kind, icon, what, Value::Null)
    }

    /// The entry can be taken back from here: it says how, its writer is known, and it wasn't.
    pub fn takes_back(&self, entry: &Entry) -> bool {
        !entry.taken_back && !entry.undo.is_null() && self.takers.contains_key(&entry.kind)
    }

    /// Marks a journal entry taken back.
    pub fn took_back(&mut self, id: u64) {
        if let Some(e) = self.kept.journal.iter_mut().find(|e| e.id == id) {
            e.taken_back = true;
            self.changed();
        }
    }

    pub fn earlier(&self, id: u64) -> Option<&Earlier> {
        self.kept.earlier.iter().find(|e| e.id == id)
    }

    pub fn entry(&self, id: u64) -> Option<&Entry> {
        self.kept.journal.iter().find(|e| e.id == id)
    }
}

/// The load order the way a list names it.
pub fn order_ids(app: &App) -> Vec<String> {
    app.mods
        .list(crate::model::Side::Active)
        .iter()
        .filter_map(|&u| app.mods.get(u))
        .map(crate::lists::id_of)
        .collect()
}

/// For `App::run`: why the load order is kept before `action`, and as it was then.
pub fn before(app: &App, action: &crate::app::Action) -> Option<(Why, Vec<String>)> {
    use crate::app::Action;
    let why = match action {
        Action::Sort | Action::SortApply => Why::Sort,
        Action::ListLoad { .. } | Action::EarlierRestore { .. } => Why::List,
        Action::HistoryTakeBack { id } => {
            // Only a change that puts another load order on show uses another list.
            app.history
                .entry(*id)
                .filter(|e| e.kind == crate::lists::ORDER)?;
            Why::List
        }
        Action::HuntStart => Why::Hunt,
        _ => return None,
    };
    Some((why, order_ids(app)))
}

/// For `App::run`, once `action` worked: keeps the order from before it when it changed, and
/// notes a sort in the journal.
pub fn after(app: &mut App, before: Option<(Why, Vec<String>)>) {
    let Some((why, ids)) = before else { return };
    if ids.is_empty() || order_ids(app) == ids {
        return;
    }
    app.history.remember(why, ids.clone());
    if why == Why::Sort {
        app.history.note(
            crate::lists::ORDER,
            "sort",
            tr("Sorted the load order").into(),
            crate::lists::order_undo(&ids),
        );
    }
}

/// `--describe`'s view: newest first.
pub fn describe(app: &App) -> Value {
    let k = &app.history.kept;
    serde_json::json!({
        "earlier": k.earlier.iter().rev().map(|e| serde_json::json!({
            "id": e.id, "at": e.at, "why": e.why, "mods": e.ids.len(),
        })).collect::<Vec<_>>(),
        "journal": k.journal.iter().rev().map(|e| serde_json::json!({
            "id": e.id, "at": e.at, "kind": e.kind, "what": e.what, "taken_back": e.taken_back,
            "takes_back": app.history.takes_back(e),
        })).collect::<Vec<_>>(),
        "kept_in": app.history.path,
    })
}

/// Handles `EarlierRestore` and `HistoryTakeBack` for `App::run`.
pub fn run(app: &mut App, action: &crate::app::Action) -> Result<String, String> {
    use crate::app::Action;
    match action {
        Action::EarlierRestore { id } => {
            let earlier = app
                .history
                .earlier(*id)
                .cloned()
                .ok_or(tr("That earlier load order is no longer kept"))?;
            app.lists.pending_add = None;
            if !crate::lists::use_ids(app, &earlier.ids) {
                return Ok(tr("That is the load order already").into());
            }
            Ok(crate::tr!(
                "Restored the load order from {} (undo takes it back; Save writes it)",
                crate::launches::moment(earlier.at)
            ))
        }
        Action::HistoryTakeBack { id } => {
            let entry = app
                .history
                .entry(*id)
                .cloned()
                .ok_or(tr("That change is no longer in the history"))?;
            if entry.taken_back {
                return Err(tr("That change was taken back already").into());
            }
            let take_back = app
                .history
                .taker(&entry.kind)
                .filter(|_| app.history.takes_back(&entry))
                .ok_or(tr(
                    "RimHub only recorded this change; it can't take it back",
                ))?;
            take_back(app, &entry)
        }
        _ => Err(tr("Not a history action").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, what: &str) -> Entry {
        Entry {
            id,
            at: 0,
            kind: "test".into(),
            icon: String::new(),
            what: what.into(),
            undo: Value::Null,
            taken_back: false,
        }
    }

    #[test]
    fn a_log_only_entry_sits_beside_undoable_ones_and_refuses_to_be_taken_back() {
        let mut a = App::demo();
        let logged = a.history.log(
            "updates",
            "download",
            "Updated Made-up Mod (Workshop)".into(),
        );
        let sorted = a.history.note(
            crate::lists::ORDER,
            "sort",
            "Sorted".into(),
            crate::lists::order_undo(&["madeup.one".into()]),
        );
        let entry = |id| a.history.entry(id).unwrap().clone();
        assert!(!a.history.takes_back(&entry(logged)));
        assert!(a.history.takes_back(&entry(sorted)));
        let err = a
            .apply(&crate::app::Action::HistoryTakeBack { id: logged })
            .unwrap_err();
        assert!(err.contains("only recorded"), "{err}");
        let shown = describe(&a);
        assert_eq!(shown["journal"][0]["takes_back"], true);
        assert_eq!(shown["journal"][1]["takes_back"], false);
    }

    #[test]
    fn both_lists_are_bounded_by_count_and_bytes_oldest_first() {
        let mut kept = Kept::default();
        for id in 0..EARLIER_KEPT as u64 + 5 {
            kept.earlier.push(Earlier {
                id,
                at: 0,
                why: Why::Sort,
                ids: vec!["a.b".into()],
            });
        }
        for id in 0..JOURNAL_KEPT as u64 + 5 {
            kept.journal.push(entry(id, "Sorted"));
        }
        bound(&mut kept);
        assert_eq!(kept.earlier.len(), EARLIER_KEPT);
        assert_eq!(kept.earlier[0].id, 5);
        assert_eq!(kept.journal.len(), JOURNAL_KEPT);
        assert_eq!(kept.journal[0].id, 5);

        // A few huge load orders go past the bytes long before the count.
        let huge: Vec<String> = (0..20_000).map(|i| format!("author.mod{i}")).collect();
        let mut kept = Kept::default();
        for id in 0..4 {
            kept.earlier.push(Earlier {
                id,
                at: 0,
                why: Why::Save,
                ids: huge.clone(),
            });
        }
        bound(&mut kept);
        assert!(kept.earlier.len() < 4 && !kept.earlier.is_empty());
        assert_eq!(kept.earlier.last().unwrap().id, 3, "the newest stays");
        let size = serde_json::to_vec(&kept.earlier).unwrap().len();
        assert!(size <= EARLIER_BYTES, "{size}");
    }

    #[test]
    fn the_file_is_written_read_back_and_a_damaged_one_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("RimHub/history.json");
        let mut h = History::default();
        h.attach(Some(path.clone()));
        h.read(None);
        let first = h.remember(Why::Save, vec!["a.b".into()]);
        assert_eq!(
            h.remember(Why::Sort, vec!["a.b".into()]),
            first,
            "same order"
        );
        h.note(
            "order",
            "save",
            "Saved".into(),
            serde_json::json!({"ids": ["a.b"]}),
        );
        // The writer thread runs on; wait for the file to say what was kept.
        let mut read = Kept::default();
        for _ in 0..200 {
            read = read_file(&path);
            if read.journal.len() == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(read, h.kept);

        std::fs::write(&path, "not json").unwrap();
        assert!(read_file(&path).earlier.is_empty() && read_file(&path).journal.is_empty());
    }

    #[test]
    fn what_was_kept_before_the_read_landed_follows_it_numbered_past_the_file() {
        let mut h = History::default();
        assert_eq!(h.remember(Why::Sort, vec!["x".into()]), 1);
        assert_eq!(h.note("order", "sort", "Sorted".into(), Value::Null), 2);
        let mut read = Kept::default();
        read.earlier.push(Earlier {
            id: 5,
            at: 0,
            why: Why::Save,
            ids: vec!["y".into()],
        });
        read.journal.push(entry(6, "Saved"));
        read.next = 7;
        h.landed(read);
        let ids: Vec<u64> = h.kept.earlier.iter().map(|e| e.id).collect();
        assert_eq!(ids, [5, 7]);
        assert_eq!(h.kept.journal.last().unwrap().id, 8);
        assert_eq!(h.note("t", "", "x".into(), Value::Null), 9);
    }
}
