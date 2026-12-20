//! What each texture file holds, known by its digest and kept against its size and time, so a
//! file is read again only when one of them changed: a re-download of the same bytes keeps it.

use crate::base::digest;
use crate::base::error::Error;
use crate::base::path_text;
use crate::base::zips;
use crate::rimworld::gametextures::Packed;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Size, modification time in nanoseconds, digest.
type Held = (u64, u64, u64);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Digests {
    by_key: BTreeMap<String, Held>,
}

fn stamp(path: &Path) -> std::io::Result<(u64, u64)> {
    let meta = std::fs::metadata(path)?;
    let time = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Ok((meta.len(), time.as_nanos() as u64))
}

impl Digests {
    /// A damaged file is nothing known.
    pub fn read(file: &Path) -> Self {
        let Some(Value::Object(entries)) = crate::base::atomic_file::read_json(file) else {
            return Self::default();
        };
        let held = |v: &Value| -> Option<Held> {
            let [len, time, digest] = v.as_array()?.as_slice() else {
                return None;
            };
            Some((len.as_u64()?, time.as_u64()?, digest.as_u64()?))
        };
        let by_key = entries
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), held(v)?)))
            .collect();
        Self { by_key }
    }

    pub fn write(&self, file: &Path) -> Result<(), Error> {
        let entries: serde_json::Map<String, Value> = self
            .by_key
            .iter()
            .map(|(k, (len, time, digest))| (k.clone(), json!([len, time, digest])))
            .collect();
        crate::base::atomic_file::write(file, Value::Object(entries).to_string())
    }

    fn known(
        &mut self,
        key: String,
        stamped: (u64, u64),
        read: impl FnOnce() -> std::io::Result<u64>,
    ) -> std::io::Result<u64> {
        if let Some(&(len, time, digest)) = self.by_key.get(&key)
            && (len, time) == stamped
        {
            return Ok(digest);
        }
        let digest = read()?;
        self.by_key.insert(key, (stamped.0, stamped.1, digest));
        Ok(digest)
    }

    pub fn of(&mut self, path: &Path) -> std::io::Result<u64> {
        let stamped = stamp(path)?;
        self.known(path_text::to_text(path), stamped, || digest::of_file(path))
    }

    /// Kept against the pack's own size and time.
    pub fn of_packed(&mut self, packed: &Packed) -> std::io::Result<u64> {
        let stamped = stamp(&packed.pack)?;
        let key = format!("{}#{}", path_text::to_text(&packed.pack), packed.entry.name);
        self.known(key, stamped, || {
            let bytes = zips::read(&mut std::fs::File::open(&packed.pack)?, &packed.entry)?;
            Ok(digest::of_bytes(&bytes))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    fn touched(file: &Path, bytes: &[u8], later: u64) {
        fs::write(file, bytes).unwrap();
        let when = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + later);
        File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(when)
            .unwrap();
    }

    #[test]
    fn a_file_touched_but_unchanged_keeps_its_digest() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.png");
        touched(&file, b"same", 0);
        let mut digests = Digests::default();
        let first = digests.of(&file).unwrap();
        touched(&file, b"same", 60);
        assert_eq!(digests.of(&file).unwrap(), first);
    }

    #[test]
    fn a_changed_file_gets_a_new_digest() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.png");
        touched(&file, b"one", 0);
        let mut digests = Digests::default();
        let first = digests.of(&file).unwrap();
        touched(&file, b"two", 60);
        assert_ne!(digests.of(&file).unwrap(), first);
    }

    #[test]
    fn a_digest_is_not_read_again_while_size_and_time_hold() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.png");
        touched(&file, b"one", 0);
        let mut digests = Digests::default();
        let first = digests.of(&file).unwrap();
        touched(&file, b"two", 0);
        assert_eq!(digests.of(&file).unwrap(), first);
    }

    #[test]
    fn digests_survive_a_write_and_read() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.png");
        touched(&file, b"one", 0);
        let mut digests = Digests::default();
        let first = digests.of(&file).unwrap();
        let kept = tmp.path().join("digests.json");
        digests.write(&kept).unwrap();
        let mut again = Digests::read(&kept);
        touched(&file, b"two", 0);
        assert_eq!(again.of(&file).unwrap(), first);
        assert_eq!(Digests::read(&tmp.path().join("none")), Digests::default());
    }
}
