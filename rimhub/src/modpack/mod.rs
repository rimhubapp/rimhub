//! `.rhml` modpacks: a load order, where each of its mods comes from, and the mods' settings
//! files, in one zip. Mods are referenced, never included. The zip is written and read whole in
//! memory and never extracted by entry name: a settings file's destination is worked out from
//! the pack's data and then checked by the write path's own name rule, so a hostile pack has no
//! way to name a path.
//!
//! ```text
//! manifest.json            { format, format_version, name, made_with, game_version, mods, settings }
//! list.xml                 ModsConfig form: <ModsConfigData><version/><activeMods><li>…
//! settings/Mod_<folder>_<Class>.xml
//! ```
//!
//! [`read`] runs every check before it returns anything (see its docs); this file is the only
//! one that uses the `zip` crate. `flow` is the app's side: the dialogs' state, the threads, the
//! actions.

use std::collections::HashSet;
use std::io::{Cursor, Read, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::language::tr;
use crate::mod_settings::write::{check_name, sha256};
use crate::tr;

pub mod flow;

pub const FORMAT: &str = "rimhub-modpack";
pub const VERSION: u32 = 1;
pub const EXTENSION: &str = "rhml";

/// One entry, uncompressed.
pub const MOST_ENTRY: u64 = 4 * 1024 * 1024;
/// All entries, uncompressed, and the file itself.
pub const MOST_TOTAL: u64 = 64 * 1024 * 1024;
pub const MOST_ENTRIES: usize = 2000;
/// Uncompressed over compressed. Small entries are exempt: a few lines of repeated XML
/// compress well and prove nothing.
pub const MOST_RATIO: u64 = 100;
const RATIO_FROM: u64 = 16 * 1024;

const MANIFEST: &str = "manifest.json";
const LIST: &str = "list.xml";
const SETTINGS: &str = "settings/";

/// Where a mod comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    Workshop {
        id: String,
    },
    Git {
        url: String,
    },
    /// Not published anywhere RimHub knows: the player gets it themselves.
    Local,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModEntry {
    pub package_id: String,
    pub name: String,
    pub source: Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub active_index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingEntry {
    /// The name in `settings/`, as the game's `Config` folder has it on the author's machine.
    pub file: String,
    pub package_id: String,
    /// The author's folder name for the mod (a Workshop id or a local folder), which import
    /// swaps for the folder the mod has here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub format_version: u32,
    pub name: String,
    pub made_with: String,
    pub game_version: String,
    pub mods: Vec<ModEntry>,
    pub settings: Vec<SettingEntry>,
}

/// A pack that passed every check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub manifest: Manifest,
    /// The load order, from `list.xml`; empty for a settings-only pack.
    pub ids: Vec<String>,
    /// The game version `list.xml` says.
    pub list_version: String,
    /// Each manifest settings file's bytes, in the manifest's order.
    pub files: Vec<Vec<u8>>,
}

impl Pack {
    /// A pack from what an export gathered. `files[i]` is `manifest.settings[i]`'s bytes.
    pub fn new(manifest: Manifest, files: Vec<Vec<u8>>, ids: Vec<String>) -> Pack {
        Pack {
            list_version: manifest.game_version.clone(),
            manifest,
            ids,
            files,
        }
    }
}

/// `list.xml`: what the game's `ModsConfig.xml` looks like, so other tools can read it.
pub fn list_xml(version: &str, ids: &[String]) -> String {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n");
    xml += &format!("\t<version>{}</version>\n\t<activeMods>\n", escape(version));
    for id in ids {
        xml += &format!("\t\t<li>{}</li>\n", escape(id));
    }
    xml += "\t</activeMods>\n</ModsConfigData>\n";
    xml
}

/// The ids of `list.xml` and its version. A DTD, or anything that isn't this shape, is refused.
pub fn parse_list(bytes: &[u8]) -> Result<(String, Vec<String>), String> {
    let bad = || tr("list.xml isn't a mod list").to_owned();
    if bytes.len() as u64 > MOST_ENTRY {
        return Err(tr("list.xml is too large").into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // roxmltree refuses a DTD by default; this makes the reason plain.
    if text.contains("<!DOCTYPE") || text.contains("<!ENTITY") {
        return Err(tr("list.xml has a DTD, which isn't allowed").into());
    }
    let doc = roxmltree::Document::parse(text).map_err(|_| bad())?;
    let root = doc.root_element();
    if root.tag_name().name() != "ModsConfigData" {
        return Err(bad());
    }
    fn child<'a, 'i>(
        parent: roxmltree::Node<'a, 'i>,
        name: &str,
    ) -> Option<roxmltree::Node<'a, 'i>> {
        parent
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == name)
    }
    let version = child(root, "version")
        .and_then(|n| n.text())
        .unwrap_or_default()
        .trim()
        .to_owned();
    let active = child(root, "activeMods").ok_or_else(bad)?;
    let ids = active
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "li")
        .filter_map(|n| n.text())
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();
    Ok((version, ids))
}

// The review screen and the actual load order must describe the same packages.
fn validate_order(manifest: &Manifest, ids: &[String]) -> Result<(), String> {
    use rimstack_core::rimworld::id::fold;
    let mut unique = std::collections::HashSet::new();
    let mut positions = std::collections::HashSet::new();
    if manifest.mods.len() != ids.len()
        || manifest.mods.iter().any(|m| {
            let id = fold(&m.package_id);
            id.is_empty()
                || !positions.insert(m.active_index)
                || !unique.insert(id.clone())
                || ids
                    .get(m.active_index)
                    .is_none_or(|listed| fold(listed) != id)
        })
    {
        return Err(tr("The modpack manifest and load order disagree").into());
    }
    Ok(())
}

/// Writes the pack. `files` and `manifest.settings` must pair up and be settings names the
/// write path accepts; nothing else can be put in.
pub fn write(pack: &Pack) -> Result<Vec<u8>, String> {
    let manifest = &pack.manifest;
    validate_order(manifest, &pack.ids)?;
    if manifest.settings.len() != pack.files.len() {
        return Err(tr("The modpack's files don't match its manifest").into());
    }
    let failed = |e: &dyn std::fmt::Display| tr!("The modpack couldn't be made: {}", e);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut put = |name: &str, bytes: &[u8]| -> Result<(), String> {
        zip.start_file(name, options).map_err(|e| failed(&e))?;
        zip.write_all(bytes).map_err(|e| failed(&e))
    };
    let json = serde_json::to_vec_pretty(manifest).map_err(|e| failed(&e))?;
    put(MANIFEST, &json)?;
    if !pack.ids.is_empty() {
        put(LIST, list_xml(&pack.list_version, &pack.ids).as_bytes())?;
    }
    for (entry, bytes) in manifest.settings.iter().zip(&pack.files) {
        check_name(&entry.file)?;
        put(&format!("{SETTINGS}{}", entry.file), bytes)?;
    }
    let cursor = zip.finish().map_err(|e| failed(&e))?;
    Ok(cursor.into_inner())
}

/// What a zip entry's name may be, once it has passed `entry_name`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    Manifest,
    List,
    Settings,
}

fn entry_name(name: &str) -> Result<Entry, String> {
    let unsafe_name = || {
        tr!(
            "The modpack has an entry named {} that isn't allowed",
            format!("{name:?}")
        )
    };
    if name.is_empty()
        || name.len() > 300
        || name.contains(['\\', ':', '\0'])
        || name.starts_with('/')
        || name.ends_with('/')
        || name
            .split('/')
            .any(|part| part == ".." || part == "." || part.is_empty())
    {
        return Err(unsafe_name());
    }
    match name {
        MANIFEST => Ok(Entry::Manifest),
        LIST => Ok(Entry::List),
        _ => match name.strip_prefix(SETTINGS) {
            Some(rest) if !rest.contains('/') && check_name(rest).is_ok() => Ok(Entry::Settings),
            _ => Err(unsafe_name()),
        },
    }
}

/// Reads and checks a pack. Nothing is returned unless all of this holds:
/// the file is at most 64 MiB and has at most 2,000 entries; every entry's name is
/// `manifest.json`, `list.xml` or `settings/Mod_*.xml` (no `..`, absolute path, backslash,
/// drive letter, directory or link, and no two names alike ignoring case); no entry is
/// encrypted, over 4 MiB, or (when it is big enough to matter) compressed more than 100:1,
/// all measured while inflating and not only as declared; the total is at most 64 MiB;
/// `format_version` is 1; the manifest's settings files are exactly the `settings/` entries,
/// with the hashes and sizes it says; `list.xml` has no DTD.
pub fn read(bytes: &[u8]) -> Result<Pack, String> {
    if bytes.len() as u64 > MOST_TOTAL {
        return Err(tr("The modpack is too large").into());
    }
    let not_a_pack = |e: &dyn std::fmt::Display| tr!("That isn't a modpack: {}", e);
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| not_a_pack(&e))?;
    if zip.len() > MOST_ENTRIES {
        return Err(tr!("The modpack has too many entries ({})", zip.len()));
    }
    // Pass one: names and declared sizes, without inflating anything.
    let mut kinds = Vec::with_capacity(zip.len());
    let mut seen = HashSet::new();
    let mut declared = 0u64;
    for at in 0..zip.len() {
        let file = zip.by_index_raw(at).map_err(|e| not_a_pack(&e))?;
        let name = file.name().map_err(|e| not_a_pack(&e))?.into_owned();
        if file.is_symlink() || file.is_dir() {
            return Err(tr!(
                "The modpack has an entry that isn't a plain file: {}",
                name
            ));
        }
        let kind = entry_name(&name)?;
        if !seen.insert(name.to_lowercase()) {
            return Err(tr!("The modpack has two entries named {}", name));
        }
        if file.encrypted() {
            return Err(tr!("{} is encrypted", name));
        }
        if !matches!(
            file.compression(),
            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
        ) {
            return Err(tr!("{} is compressed in a way RimHub doesn't read", name));
        }
        let (size, packed) = (file.size(), file.compressed_size());
        if size > MOST_ENTRY {
            return Err(tr!("{} is too large", name));
        }
        if size >= RATIO_FROM && size / packed.max(1) > MOST_RATIO {
            return Err(tr!(
                "{} is compressed far more than a real file would be",
                name
            ));
        }
        declared += size;
        if declared > MOST_TOTAL {
            return Err(tr("The modpack is too large when unpacked").into());
        }
        kinds.push((name, kind));
    }
    // Pass two: inflate, counting what actually comes out.
    let mut manifest: Option<Vec<u8>> = None;
    let mut list: Option<Vec<u8>> = None;
    let mut settings: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total = 0u64;
    for (at, (name, kind)) in kinds.iter().enumerate() {
        let mut file = zip.by_index(at).map_err(|e| not_a_pack(&e))?;
        let mut body = Vec::new();
        (&mut file)
            .take(MOST_ENTRY + 1)
            .read_to_end(&mut body)
            .map_err(|e| tr!("{} couldn't be unpacked: {}", name, e))?;
        if body.len() as u64 > MOST_ENTRY {
            return Err(tr!("{} is too large", name));
        }
        total += body.len() as u64;
        if total > MOST_TOTAL {
            return Err(tr("The modpack is too large when unpacked").into());
        }
        match kind {
            Entry::Manifest => manifest = Some(body),
            Entry::List => list = Some(body),
            Entry::Settings => settings.push((name[SETTINGS.len()..].to_owned(), body)),
        }
    }
    let manifest = manifest.ok_or_else(|| tr("The modpack has no manifest.json"))?;
    let manifest = read_manifest(&manifest)?;
    // The manifest and the files must agree, both ways.
    let mut files = Vec::with_capacity(manifest.settings.len());
    let mut listed = HashSet::new();
    for entry in &manifest.settings {
        check_name(&entry.file)?;
        if !listed.insert(entry.file.to_lowercase()) {
            return Err(tr!("The manifest names {} twice", entry.file));
        }
        let Some((_, body)) = settings
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&entry.file))
        else {
            return Err(tr!(
                "The modpack lacks {}, which its manifest lists",
                entry.file
            ));
        };
        if body.len() as u64 != entry.bytes || !sha256(body).eq_ignore_ascii_case(&entry.sha256) {
            return Err(tr!("{} isn't what the manifest says it is", entry.file));
        }
        files.push(body.clone());
    }
    if let Some((name, _)) = settings
        .iter()
        .find(|(name, _)| !listed.contains(&name.to_lowercase()))
    {
        return Err(tr!(
            "The modpack has {}, which its manifest doesn't list",
            name
        ));
    }
    let (list_version, ids) = match list {
        Some(bytes) => parse_list(&bytes)?,
        None if manifest.mods.is_empty() => (String::new(), Vec::new()),
        None => return Err(tr("The modpack has no list.xml").into()),
    };
    validate_order(&manifest, &ids)?;
    Ok(Pack {
        manifest,
        ids,
        list_version,
        files,
    })
}

fn read_manifest(bytes: &[u8]) -> Result<Manifest, String> {
    let bad = |e: &dyn std::fmt::Display| tr!("manifest.json can't be read: {}", e);
    let value: Value = serde_json::from_slice(bytes).map_err(|e| bad(&e))?;
    if value.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(tr("This isn't a RimHub modpack").into());
    }
    // Before the rest is parsed: a newer version may have another shape.
    match value.get("format_version").and_then(Value::as_u64) {
        Some(v) if v > u64::from(VERSION) => {
            return Err(
                tr("This modpack was made by a newer RimHub. Update RimHub to open it").into(),
            );
        }
        Some(v) if v == u64::from(VERSION) => {}
        _ => return Err(tr("This modpack has no usable format version").into()),
    }
    serde_json::from_value(value).map_err(|e| bad(&e))
}

#[cfg(test)]
mod tests;
