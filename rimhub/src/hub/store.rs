//! The hub's files under `<data>/RimHub/hub/`: what is kept, how much, and the threads that read
//! and write it. Nothing here runs on the UI thread: `Hub` reads once at start on a thread and
//! hands every write to one writer thread, which writes only the newest of a burst.
//!
//! A file that fails to parse is set aside as `<name>.bad` and started fresh, so one damaged
//! file never stops the hub, and never takes the player's read state down with the feed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::about::Fingerprint;
use super::{Item, Seen, Source};

pub const FEED: &str = "feed.json";
pub const SEEN: &str = "seen.json";
pub const ABOUT: &str = "about.json";
pub const FETCH: &str = "fetch.json";
const GIT: &str = "git.json";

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
    /// About.xml changes per mod.
    pub about: usize,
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
    about: 8,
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
    pub fetch: super::steam::Fetch,
    pub git: BTreeMap<String, String>,
}

/// About what the item weighs on disk, without encoding it: bounds run on every add, and the
/// feed's size only has to be near the truth.
pub fn weight(item: &Item) -> usize {
    160 + item.id.len()
        + item.title.len()
        + item.body.len()
        + item.link.as_ref().map_or(0, String::len)
        + item.mod_key.as_ref().map_or(0, String::len)
        + item.changes.len() * 64
        + item
            .git
            .as_ref()
            .map_or(0, |g| g.checkout.len() + g.details.len() + 64)
        + item.acts.len() * 16
}

/// Sorts newest first and drops what is over the bounds. Per mod, too many of a kind go, unread
/// or not. Then what is too old, too many or too heavy goes, oldest first, except unread items
/// of a mod that isn't muted. Last, a hard ceiling of twice the count and bytes drops the oldest
/// of anything, so a feed nobody reads still can't grow without end.
pub fn bound(items: &mut Vec<Item>, seen: &Seen, now: u64, limits: &Limits) {
    items.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
    let oldest = now.saturating_sub(limits.days * 86_400);
    let mut per_mod: BTreeMap<(String, u8), usize> = BTreeMap::new();
    items.retain(|item| {
        let (class, most) = match item.source {
            Source::Steam => (0, limits.notes),
            Source::Commit => (1, limits.commits),
            Source::Release => (2, limits.releases),
            Source::About => (3, limits.about),
            _ => return true,
        };
        let Some(key) = &item.mod_key else {
            return true;
        };
        let held = per_mod.entry((key.clone(), class)).or_default();
        // A folded Git row may keep several subjects. Each takes a slot in the commit budget.
        *held += item
            .git
            .as_ref()
            .map_or(1, |g| g.count.saturating_sub(g.smaller).clamp(1, 3));
        *held <= most
    });
    items.retain(|item| item.time >= oldest || seen.protected(item));
    drop_oldest(items, limits.items, limits.bytes, &|i| seen.protected(i));
    drop_oldest(items, limits.items * 2, limits.bytes * 2, &|_| false);
}

/// Drops the oldest items, skipping those `keep` names, until at most `count` items weighing at
/// most `bytes` remain (or only kept ones are left).
fn drop_oldest(items: &mut Vec<Item>, count: usize, bytes: usize, keep: &dyn Fn(&Item) -> bool) {
    let mut total: usize = items.iter().map(weight).sum();
    let mut left = items.len();
    if left <= count && total <= bytes {
        return;
    }
    let mut drop = vec![false; items.len()];
    for at in (0..items.len()).rev() {
        if left <= count && total <= bytes {
            break;
        }
        if keep(&items[at]) {
            continue;
        }
        drop[at] = true;
        left -= 1;
        total -= weight(&items[at]);
    }
    let mut at = 0;
    items.retain(|_| {
        at += 1;
        !drop[at - 1]
    });
}

/// Read state only for items still kept; mutes stay as the player left them. Should the marks
/// still be too many, those of muted mods' items go first (nothing shows them), then the read
/// marks, then the unread ones: the watermark covers the rest, so what's lost is exceptions.
pub fn prune_seen(seen: &mut Seen, items: &[Item], limits: &Limits) {
    let kept: BTreeSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
    seen.read.retain(|id| kept.contains(id.as_str()));
    seen.unread.retain(|id| kept.contains(id.as_str()));
    let mut newest: Vec<_> = seen
        .steam
        .iter()
        .map(|(id, at)| (std::cmp::Reverse(*at), id.clone()))
        .collect();
    newest.sort();
    let mut bytes = 0;
    seen.steam = newest
        .into_iter()
        .take_while(|(_, id)| {
            bytes += id.len() + 24;
            bytes <= limits.seen_bytes / 3
        })
        .map(|(std::cmp::Reverse(at), id)| (id, at))
        .collect();
    let mut newest: Vec<_> = seen
        .newest
        .iter()
        .map(|(key, at)| (std::cmp::Reverse(*at), key.clone()))
        .collect();
    newest.sort();
    let mut bytes = 0;
    seen.newest = newest
        .into_iter()
        .take_while(|(_, key)| {
            bytes += key.len() + 24;
            bytes <= limits.seen_bytes / 3
        })
        .map(|(std::cmp::Reverse(at), key)| (key, at))
        .collect();
    let weight = |s: &Seen| -> usize {
        [&s.read, &s.unread, &s.muted]
            .iter()
            .flat_map(|set| set.iter())
            .map(|id| id.len() + 4)
            .sum::<usize>()
            + s.steam.keys().map(|id| id.len() + 24).sum::<usize>()
            + s.newest.keys().map(|key| key.len() + 24).sum::<usize>()
            + 64
    };
    if weight(seen) > limits.seen_bytes {
        let hidden: Vec<String> = items
            .iter()
            .filter(|i| seen.is_muted(i))
            .map(|i| i.id.clone())
            .collect();
        for id in hidden {
            seen.read.remove(&id);
            seen.unread.remove(&id);
        }
    }
    if weight(seen) > limits.seen_bytes {
        seen.read.clear();
    }
    if weight(seen) > limits.seen_bytes {
        seen.unread.clear();
    }
    while weight(seen) > limits.seen_bytes && seen.muted.pop_last().is_some() {}
}

/// Reads `name`; a missing file is the default, a damaged one is set aside as `<name>.bad`.
fn read_one<T: DeserializeOwned + Default>(dir: &Path, name: &str) -> T {
    let path = dir.join(name);
    let Ok(file) = std::fs::File::open(&path) else {
        return T::default();
    };
    use std::io::Read;
    let limit = match name {
        FETCH => super::steam::MOST_CACHE_BYTES,
        SEEN => LIMITS.seen_bytes,
        // Allow for JSON escaping and older snapshots.
        _ => 8 * 1024 * 1024,
    };
    let mut bytes = Vec::new();
    if file.take(limit as u64 + 1).read_to_end(&mut bytes).is_err() {
        return T::default();
    }
    match serde_json::from_slice(&bytes) {
        Ok(read) if bytes.len() <= limit => read,
        _ => {
            let bad = dir.join(format!("{name}.bad"));
            let _ = std::fs::remove_file(&bad);
            let _ = std::fs::rename(&path, &bad);
            T::default()
        }
    }
}

/// Reads the files in `dir`, within bounds. Runs on a thread in a window.
pub fn load(dir: &Path, now: u64) -> Loaded {
    let feed: Feed = read_one(dir, FEED);
    let mut seen: Seen = read_one(dir, SEEN);
    let about: AboutFile = read_one(dir, ABOUT);
    let mut fetch: super::steam::Fetch = read_one(dir, FETCH);
    fetch.bound();
    let mut items = feed.items;
    bound(&mut items, &seen, now, &LIMITS);
    prune_seen(&mut seen, &items, &LIMITS);
    Loaded {
        items,
        seen,
        about: about.mods,
        fetch,
        git: read_one(dir, GIT),
    }
}

/// What to write: the parts that changed.
#[derive(Default)]
pub struct Snapshot {
    pub feed: Option<Vec<Item>>,
    pub seen: Option<Seen>,
    pub about: Option<BTreeMap<String, Fingerprint>>,
    pub fetch: Option<super::steam::Fetch>,
    pub git: Option<BTreeMap<String, String>>,
}

impl Snapshot {
    fn newer(&mut self, newer: Snapshot) {
        self.feed = newer.feed.or(self.feed.take());
        self.seen = newer.seen.or(self.seen.take());
        self.about = newer.about.or(self.about.take());
        self.fetch = newer.fetch.or(self.fetch.take());
        self.git = newer.git.or(self.git.take());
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
        if let Some(fetch) = self.fetch {
            put(dir, FETCH, &fetch)?;
        }
        if let Some(heads) = self.git {
            put(dir, GIT, &heads)?;
        }
        Ok(())
    }
}

/// One thread that writes snapshots in the order sent, only the newest of a burst. Dropping it
/// waits (a second at most) for what was sent to reach the disk.
pub struct Writer {
    tx: Option<Sender<Snapshot>>,
    said: Receiver<String>,
    finished: Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

/// The longest a `Writer` waits for its thread when dropped.
const FLUSH_WAIT: Duration = Duration::from_secs(1);

impl Writer {
    pub fn spawn(dir: PathBuf) -> Writer {
        let (tx, rx) = channel::<Snapshot>();
        let (say, said) = channel();
        let (done, finished) = channel();
        let thread = std::thread::spawn(move || {
            while let Ok(mut snapshot) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    snapshot.newer(newer);
                }
                if let Err(why) = snapshot.write(&dir) {
                    let _ = say.send(why);
                }
            }
            let _ = done.send(());
        });
        Writer {
            tx: Some(tx),
            said,
            finished,
            thread: Some(thread),
        }
    }

    pub fn send(&self, snapshot: Snapshot) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(snapshot);
        }
    }

    /// A write that failed, as a sentence for the status bar.
    pub fn failure(&self) -> Option<String> {
        self.said.try_recv().ok()
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.tx = None;
        // Past the wait the thread is left to finish on its own; the app is closing anyway.
        if self.finished.recv_timeout(FLUSH_WAIT).is_ok()
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}
