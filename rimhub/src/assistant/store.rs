//! Saved chat transcripts. The assistant keeps its recent chats on disk, redacted, so history
//! survives closing RimHub. Nothing here touches the window's thread: reads and writes run on
//! threads of their own and the window only sends and receives the snapshot.
//!
//! **Where it lives.** `<data>/RimHub/assistant/chats/chats.json`, inside the app's own folder.
//! Headless runs, tests and made-up mods keep chats in memory for the run only.
//!
//! **What is kept.** Archived chats (newest first) and the conversation still on screen. Both
//! are bounded by count and bytes; an individual transcript is capped too, so one long answer
//! cannot push every other chat out.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Chats kept on disk, at most (archived ones, not counting the active conversation).
pub const KEPT: usize = 30;
/// Total size of the archived chats on disk, at most.
pub const BYTES: usize = 512 * 1024;
/// One transcript's size, at most.
pub const ONE_BYTES: usize = 64 * 1024;

/// What `chats.json` holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// Newest first.
    #[serde(default)]
    pub archived: Vec<String>,
    /// The conversation that was open when the file was last written; on the next start it
    /// becomes the newest saved chat, because no model context is restored with it.
    #[serde(default)]
    pub current: String,
}

/// `<data>/RimHub/assistant/chats/chats.json`.
pub fn default_file() -> Option<PathBuf> {
    crate::mod_updates::remote::data_dir()
        .map(|d| d.join("assistant").join("chats").join("chats.json"))
}

/// Cuts `text` to `max` bytes at a character boundary, ending it with an ellipsis.
fn capped(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    text.truncate(text.floor_char_boundary(max));
    text.push('…');
}

/// Keeps each transcript within [`ONE_BYTES`], and the archived list within [`KEPT`] and
/// [`BYTES`], dropping the oldest.
pub fn bound(mut kept: Kept) -> Kept {
    capped(&mut kept.current, ONE_BYTES);
    for chat in &mut kept.archived {
        capped(chat, ONE_BYTES);
    }
    if kept.archived.len() > KEPT {
        kept.archived.truncate(KEPT);
    }
    let mut total: usize = kept.archived.iter().map(|c| c.len() + 1).sum();
    let mut keep = kept.archived.len();
    while total > BYTES && keep > 0 {
        keep -= 1;
        total -= kept.archived[keep].len() + 1;
    }
    kept.archived.truncate(keep);
    kept
}

/// Reads the file on a worker thread's side: a missing or damaged file is simply empty.
pub fn read_file(path: &Path) -> Kept {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Kept::default();
    };
    let kept: Kept = serde_json::from_str(&text).unwrap_or_default();
    bound(kept)
}

/// Writes the file atomically, making the folder first.
pub fn write_file(path: &Path, kept: &Kept) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string(kept).map_err(|e| e.to_string())?;
    rimstack_core::base::atomic_file::write(path, text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_is_bounded_by_count_and_bytes() {
        let kept = Kept {
            current: "x".repeat(ONE_BYTES + 100),
            archived: (0..KEPT + 5)
                .map(|i| format!("{i}:{}", "y".repeat(1000)))
                .collect(),
        };
        let kept = bound(kept);
        assert!(kept.current.len() <= ONE_BYTES + 4);
        assert_eq!(kept.archived.len(), KEPT);
        assert!(
            kept.archived.iter().map(|c| c.len() + 1).sum::<usize>() <= BYTES,
            "fits the byte cap"
        );
    }

    #[test]
    fn a_damaged_file_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chats.json");
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(read_file(&path), Kept::default());
    }
}
