//! The queue kept across restarts: `downloads.json` in the app's own folder, a JSON array of
//! entries. A row that was running when the app closed comes back queued.

use crate::language::tr;
use std::path::{Path, PathBuf};

use super::{Entry, State};

/// `<config>/<brand::FOLDER>/downloads.json`.
pub fn default_file() -> Option<PathBuf> {
    Some(own_folder()?.join("downloads.json"))
}

/// The app's own folder under the system's config folder, as the layout's.
pub fn own_folder() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join(crate::brand::FOLDER))
}

/// A missing or damaged file is an empty queue: it never blocks the app.
pub fn read(file: &Path) -> Vec<Entry> {
    let Ok(json) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = serde_json::from_str(&json).unwrap_or_default();
    for e in &mut entries {
        if e.state.running() {
            e.state = State::Queued;
            e.note = tr("Interrupted when the app closed").into();
        }
        // A Workshop row asked about mid-flight is asked again.
        if e.state == State::Queued && e.kind == super::Kind::Workshop {
            e.note.clear();
        }
    }
    entries
}

/// One writer thread that waits for changes to settle, so a burst of finished downloads is one
/// write; written beside and renamed into place.
pub fn write_in_background(file: PathBuf, entries: &[Entry]) {
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Duration;
    static WRITER: OnceLock<std::sync::Mutex<Sender<(PathBuf, String)>>> = OnceLock::new();
    let json = serde_json::to_string_pretty(entries).unwrap_or_else(|_| "[]".into());
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = channel::<(PathBuf, String)>();
        std::thread::spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                while let Ok(newer) = rx.recv_timeout(Duration::from_millis(300)) {
                    latest = newer;
                }
                let (file, json) = latest;
                let _ = write_now(&file, &json);
            }
        });
        std::sync::Mutex::new(tx)
    });
    if let Ok(tx) = writer.lock() {
        let _ = tx.send((file, json));
    }
}

pub fn write_now(file: &Path, json: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = file.with_extension("json.partial");
    std::fs::write(&partial, json)?;
    std::fs::rename(&partial, file)
}
