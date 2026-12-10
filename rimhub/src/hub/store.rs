//! The hub's files under `<data>/RimHub/hub/`: what is kept, how much, and the threads that read
//! and write it. Nothing here runs on the UI thread: `Hub` reads once at start on a thread and
//! hands every write to one writer thread, which writes only the newest of a burst.
//!
//! A file that fails to parse is set aside as `<name>.bad` and started fresh, so one damaged
//! file never stops the hub, and never takes the player's read state down with the feed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::about::Fingerprint;
use super::{Item, Seen, Source};

pub const FEED: &str = "feed.json";
pub const SEEN: &str = "seen.json";
pub const ABOUT: &str = "about.json";

/// How much of the feed is kept (decision 5: 180 days or 2,000 items, whichever comes first;
/// unread kept until read).
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub items: usize,
    pub bytes: usize,
    pub days: u64,
    /// Per mod: Workshop notes, Git commits, forge releases.
    pub notes: usize,
    pub commits: usize,
    pub releases: usize,
    /// What `seen.json` may weigh.
    pub seen_bytes: usize,
}

pub const LIMITS: Limits = Limits {
    items: 2000,
    bytes: 2 * 1024 * 1024,
    days: 180,
    notes: 8,
    commits: 20,
    releases: 3,
    seen_bytes: 256 * 1024,
};

#[derive(Default, Serialize, Deserialize)]
struct Feed {
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Default, Serialize, Deserialize)]
struct AboutFile {
    #[serde(default)]
    mods: BTreeMap<String, Fingerprint>,
}

/// Everything the hub keeps, as read.
#[derive(Default)]
pub struct Loaded {
    pub items: Vec<Item>,
    pub seen: Seen,
    pub about: BTreeMap<String, Fingerprint>,
}

fn size(item: &Item) -> usize {
    serde_json::to_vec(item).map_or(0, |v| v.len() + 1)
}

/// Sorts newest first and drops what is over the bounds: too many per mod, too old, too many,
/// too heavy. Unread items are never dropped, whatever their age or the count.
pub fn bound(items: &mut Vec<Item>, seen: &Seen, now: u64, limits: &Limits) {
    items.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
    let oldest = now.saturating_sub(limits.days * 86_400);
    let mut per_mod: BTreeMap<(String, u8), usize> = BTreeMap::new();
    items.retain(|item| {
        if seen.unread_item(item) {
            return true;
        }
        if item.time < oldest {
            return false;
        }
        let (class, most) = match item.source {
            Source::Steam => (0, limits.notes),
            Source::Commit => (1, limits.commits),
            Source::Release => (2, limits.releases),
            _ => return true,
        };
        let Some(key) = &item.mod_key else {
            return true;
        };
        let held = per_mod.entry((key.clone(), class)).or_default();
        *held += 1;
        *held <= most
    });
    let sizes: Vec<usize> = items.iter().map(size).collect();
    let mut total: usize = sizes.iter().sum();
    let mut count = items.len();
    let mut drop = vec![false; items.len()];
    for at in (0..items.len()).rev() {
        if count <= limits.items && total <= limits.bytes {
            break;
        }
        if seen.unread_item(&items[at]) {
            continue;
        }
        drop[at] = true;
        count -= 1;
        total -= sizes[at];
    }
    let mut at = 0;
    items.retain(|_| {
        at += 1;
        !drop[at - 1]
    });
}

/// Read state only for items still kept; mutes stay as the player left them.
pub fn prune_seen(seen: &mut Seen, items: &[Item], limits: &Limits) {
    let kept: std::collections::BTreeSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
    seen.read.retain(|id| kept.contains(id.as_str()));
    seen.unread.retain(|id| kept.contains(id.as_str()));
    // The watermark covers whatever the explicit ids would, so dropping them is only a loss of
    // exceptions, never of the player's place.
    let weight = |s: &Seen| serde_json::to_vec(s).map_or(0, |v| v.len());
    if weight(seen) > limits.seen_bytes {
        seen.read.clear();
    }
    if weight(seen) > limits.seen_bytes {
        seen.unread.clear();
    }
}

/// Reads `name`; a missing file is the default, a damaged one is set aside as `<name>.bad`.
fn read_one<T: DeserializeOwned + Default>(dir: &Path, name: &str) -> T {
    let path = dir.join(name);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return T::default();
    };
    match serde_json::from_str(&text) {
        Ok(read) => read,
        Err(_) => {
            let bad = dir.join(format!("{name}.bad"));
            let _ = std::fs::remove_file(&bad);
            let _ = std::fs::rename(&path, &bad);
            T::default()
        }
    }
}

/// Reads the three files in `dir`, within bounds. Runs on a thread in a window.
pub fn load(dir: &Path, now: u64) -> Loaded {
    let feed: Feed = read_one(dir, FEED);
    let mut seen: Seen = read_one(dir, SEEN);
    let about: AboutFile = read_one(dir, ABOUT);
    let mut items = feed.items;
    bound(&mut items, &seen, now, &LIMITS);
    prune_seen(&mut seen, &items, &LIMITS);
    Loaded {
        items,
        seen,
        about: about.mods,
    }
}

/// What to write: the parts that changed.
#[derive(Default)]
pub struct Snapshot {
    pub feed: Option<Vec<Item>>,
    pub seen: Option<Seen>,
    pub about: Option<BTreeMap<String, Fingerprint>>,
}

impl Snapshot {
    fn newer(&mut self, newer: Snapshot) {
        self.feed = newer.feed.or(self.feed.take());
        self.seen = newer.seen.or(self.seen.take());
        self.about = newer.about.or(self.about.take());
    }

    fn write(self, dir: &Path) -> Result<(), String> {
        fn put<T: Serialize>(dir: &Path, name: &str, value: &T) -> Result<(), String> {
            let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
            rimstack_core::base::atomic_file::write(&dir.join(name), text)
                .map_err(|e| e.to_string())
        }
        if let Some(items) = self.feed {
            put(dir, FEED, &Feed { items })?;
        }
        if let Some(seen) = self.seen {
            put(dir, SEEN, &seen)?;
        }
        if let Some(mods) = self.about {
            put(dir, ABOUT, &AboutFile { mods })?;
        }
        Ok(())
    }
}

/// One thread that writes snapshots in the order sent, only the newest of a burst.
pub struct Writer {
    tx: Sender<Snapshot>,
    said: Receiver<String>,
    thread: JoinHandle<()>,
}

impl Writer {
    pub fn spawn(dir: PathBuf) -> Writer {
        let (tx, rx) = channel::<Snapshot>();
        let (say, said) = channel();
        let thread = std::thread::spawn(move || {
            while let Ok(mut snapshot) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    snapshot.newer(newer);
                }
                if let Err(why) = snapshot.write(&dir) {
                    let _ = say.send(why);
                }
            }
        });
        Writer { tx, said, thread }
    }

    pub fn send(&self, snapshot: Snapshot) {
        let _ = self.tx.send(snapshot);
    }

    /// A write that failed, as a sentence for the status bar.
    pub fn failure(&self) -> Option<String> {
        self.said.try_recv().ok()
    }

    /// Waits for everything sent to reach the disk.
    #[cfg(test)]
    pub fn finish(self) {
        drop(self.tx);
        let _ = self.thread.join();
    }
}
