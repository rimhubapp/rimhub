//! What's on disk: the game's `Config/Mod_<folder>_<Class>.xml` files, and one file's text.
//! Everything here only reads. Call it off the window's thread.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::Path;

/// Files over this are listed but not shown.
pub const MOST_BYTES: u64 = 4 * 1024 * 1024;

/// A settings file as listed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    /// Its name in `Config`.
    pub name: String,
    pub bytes: u64,
    /// Seconds since 1970; 0 when unknown.
    pub modified: u64,
    /// A made-up file's text. `None` for a file on disk.
    pub made_up: Option<String>,
    /// The SHA-256 of the bytes read (`write::sha256`), the proof for a change that they are
    /// still what's on disk. `None` for a made-up file, or one over [`MOST_BYTES`].
    pub sha256: Option<String>,
}

/// Whether `name` is a mod's settings file. `Prefs.xml`, `KeyPrefs.xml`, `ModsConfig.xml` and
/// their like aren't.
pub fn is_settings(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.starts_with("mod_") && lower.ends_with(".xml")
}

/// The folder (lower case, a key of `folders`) a settings file `Mod_<folder>_<Class>.xml`
/// belongs to: the longest one that starts what follows `Mod_` (RimStack's rule).
pub fn folder_of<'a, T>(name: &str, folders: &'a HashMap<String, T>) -> Option<(&'a str, &'a T)> {
    let lower = name.to_lowercase();
    let rest = lower.strip_prefix("mod_")?.strip_suffix(".xml")?;
    rest.match_indices('_')
        .map(|(at, _)| at)
        .rev()
        .find_map(|end| folders.get_key_value(&rest[..end]))
        .map(|(folder, value)| (folder.as_str(), value))
}

/// A file name's folder and class as written. `folder` is the matched folder, which says which
/// underscore ends it; without one, the class is what follows the last underscore.
pub fn parts<'a>(name: &'a str, folder: Option<&str>) -> (&'a str, &'a str) {
    let rest = name
        .get(4..name.len().saturating_sub(4))
        .unwrap_or_default();
    // Lower-casing can change a letter's length, never an underscore, so count those.
    let end = match folder {
        Some(folder) => rest
            .match_indices('_')
            .nth(folder.matches('_').count())
            .map(|(at, _)| at),
        None => rest.rfind('_'),
    };
    match end {
        Some(at) => (&rest[..at], &rest[at + 1..]),
        None => (rest, ""),
    }
}

/// The settings files in `config`, by name. A folder that isn't there yet holds none.
pub fn list(config: &Path) -> Result<Vec<File>, String> {
    let entries = match std::fs::read_dir(config) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_settings(&name) {
            continue;
        }
        // Through links, as the game reads them; one that leads nowhere is left out.
        let Ok(about) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if !about.is_file() {
            continue;
        }
        let modified = about
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let sha256 = (about.len() <= MOST_BYTES)
            .then(|| std::fs::read(entry.path()).ok())
            .flatten()
            .map(|bytes| super::write::sha256(&bytes));
        files.push(File {
            name,
            bytes: about.len(),
            modified,
            made_up: None,
            sha256,
        });
    }
    files.sort_by_cached_key(|f| f.name.to_lowercase());
    Ok(files)
}

/// Why a file's text isn't shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    TooLarge,
    /// The system's reason.
    Unreadable(String),
}

/// A file's bytes, never reading more than [`MOST_BYTES`].
pub fn read(path: &Path) -> Result<Vec<u8>, Problem> {
    let unreadable = |e: std::io::Error| Problem::Unreadable(e.to_string());
    let mut bytes = Vec::new();
    // One past the limit, so a file that grew since it was listed is still caught.
    std::fs::File::open(path)
        .map_err(unreadable)?
        .take(MOST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err(Problem::TooLarge);
    }
    Ok(bytes)
}

/// `seen.json`: the names the last scan found, in RimHub's own folder.
pub fn seen_in(own: &Path) -> std::path::PathBuf {
    own.join("mod-settings").join("seen.json")
}

/// Compares the names `files` has with the ones the last scan saw (`own`'s `seen.json`), writes
/// the new set, and gives back the names that were seen and are gone now, along with the ones
/// that were already gone (`before`) and still are. Call it off the window's thread. A name that
/// shrank is not a name that went: this only looks at files that vanished.
pub fn note_seen(own: &Path, files: &[File], before: &[String]) -> Vec<String> {
    use rimstack_core::base::atomic_file;
    let now: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    let present = |name: &str| now.iter().any(|n| n.eq_ignore_ascii_case(name));
    let seen: Vec<String> = atomic_file::read_json(&seen_in(own))
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let mut gone: Vec<String> = Vec::new();
    for name in before.iter().chain(&seen) {
        if !present(name) && !gone.iter().any(|g| g.eq_ignore_ascii_case(name)) {
            gone.push(name.clone());
        }
    }
    if seen.len() != now.len() || seen.iter().zip(&now).any(|(a, b)| a != b) {
        // Housekeeping: a failure to write leaves the next scan to try again.
        let _ = atomic_file::write_json(&seen_in(own), &now);
    }
    gone
}

/// `text` as it's listed: no byte-order mark, tabs as two spaces.
pub fn lines(text: &str) -> Vec<String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(|line| line.replace('\t', "  "))
        .collect()
}
