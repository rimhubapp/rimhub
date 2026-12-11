//! The assistant's reads of a mod's files. Everything here takes a folder or a made-up file
//! list, never the `App`, so a backend can call it off the window's thread (the rule: no file
//! I/O on the UI thread). A read stays inside the mod's folder: `..`, absolute paths, links and
//! junctions are refused, only text types are read, and one call returns at most 64 KB.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;

/// The most one `read_mod_file` call returns.
pub const MAX_READ: usize = 64 * 1024;
/// File types the model may read, as text.
const TEXT_TYPES: [&str; 5] = ["xml", "txt", "md", "json", "cs"];
/// A listing stops here, and says so.
pub const MAX_LISTED: usize = 500;
/// A walk gives up after this many entries, so a huge or looping tree can't stall a call.
const MAX_WALKED: usize = 20_000;
/// `find_def` looks at this many files of one mod, the first 64 KB of each.
const DEF_FILES: usize = 2_000;

/// Where a mod's files are: a folder on disk, or the made-up text of a made-up mod.
pub enum Files {
    Dir(PathBuf),
    Virtual(Vec<(String, String)>),
}

/// One page of a file.
#[derive(Debug, PartialEq, Serialize)]
pub struct Page {
    pub path: String,
    pub text: String,
    /// Byte offset the text starts at, and of the next page when the file goes on.
    pub from: u64,
    pub next_from: Option<u64>,
    pub size: u64,
}

/// Something that defines or patches a def.
#[derive(Debug, PartialEq, Serialize)]
pub struct DefHit {
    pub file: String,
    /// `"def"` for a `<defName>`, `"patch"` for a Patches file that names it.
    pub kind: &'static str,
    pub line: usize,
}

fn is_link(md: &std::fs::Metadata) -> bool {
    if md.file_type().is_symlink() {
        return true;
    }
    // A junction is a reparse point, which older std versions don't call a symlink.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        md.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    false
}

/// `rel` inside `root`, or why not. Every step is checked, so a link anywhere on the way out is
/// refused even when it points back in.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.starts_with(['/', '\\']) || rel.contains(':') || rel.contains('\0') {
        return Err("The path must be relative to the mod's folder".into());
    }
    let mut at = root.to_path_buf();
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return Err("`..` is not allowed in a mod path".into()),
            _ => at.push(part),
        }
        let md = std::fs::symlink_metadata(&at).map_err(|_| format!("No such file: {rel}"))?;
        if is_link(&md) {
            return Err("Links and junctions are not followed".into());
        }
    }
    let (root, at) = (
        root.canonicalize().map_err(|e| e.to_string())?,
        at.canonicalize().map_err(|e| e.to_string())?,
    );
    if !at.starts_with(&root) {
        return Err("That path leaves the mod's folder".into());
    }
    Ok(at)
}

fn allowed_type(rel: &str) -> bool {
    Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| TEXT_TYPES.contains(&e.to_ascii_lowercase().as_str()))
}

/// Up to `len` bytes of `source` from `from`, as text cut at a character boundary.
fn page_of(
    mut source: impl Read + Seek,
    size: u64,
    rel: &str,
    from: u64,
    len: usize,
) -> Result<Page, String> {
    if len == 0 || len > MAX_READ {
        return Err(format!("`len` must be 1 to {MAX_READ} bytes"));
    }
    if from > size {
        return Err(format!("`from` is past the end of the file ({size} bytes)"));
    }
    source
        .seek(SeekFrom::Start(from))
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::with_capacity(len);
    source
        .take(len as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.contains(&0) {
        return Err("That file is binary".into());
    }
    // A page may start in the middle of a character: skip its tail bytes.
    let skip = bytes
        .iter()
        .take(3)
        .take_while(|b| (**b & 0xC0) == 0x80)
        .count();
    bytes.drain(..skip);
    let from = from + skip as u64;
    let text = match std::str::from_utf8(&bytes) {
        Ok(t) => t.to_owned(),
        // A character cut by the end of the page: the next page starts with it.
        Err(e) if e.error_len().is_none() => {
            String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned()
        }
        Err(_) => return Err("That file is not UTF-8 text".into()),
    };
    let end = from + text.len() as u64;
    Ok(Page {
        path: rel.to_owned(),
        text,
        from,
        next_from: (end < size).then_some(end),
        size,
    })
}

/// A page of a file in a real folder.
pub fn read_page(root: &Path, rel: &str, from: u64, len: usize) -> Result<Page, String> {
    if !allowed_type(rel) {
        return Err(format!(
            "Only {} files are read",
            TEXT_TYPES.map(|t| format!(".{t}")).join(", ")
        ));
    }
    let path = resolve(root, rel)?;
    let md = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !md.is_file() {
        return Err("That is not a file".into());
    }
    let file = File::open(&path).map_err(|e| e.to_string())?;
    page_of(file, md.len(), rel, from, len)
}

/// `*` (not across `/`), `**` (across), `?`, case-blind.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some(b'*') if p.get(1) == Some(&b'*') => {
                let rest = &p[2..];
                let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                (0..=t.len()).any(|i| go(rest, &t[i..]))
            }
            Some(b'*') => {
                let mut i = 0;
                loop {
                    if go(&p[1..], &t[i..]) {
                        return true;
                    }
                    if i == t.len() || t[i] == b'/' {
                        return false;
                    }
                    i += 1;
                }
            }
            Some(b'?') => t.first().is_some_and(|c| *c != b'/') && go(&p[1..], &t[1..]),
            Some(c) => t.first() == Some(c) && go(&p[1..], &t[1..]),
        }
    }
    go(
        pattern.to_ascii_lowercase().as_bytes(),
        text.to_ascii_lowercase().as_bytes(),
    )
}

/// Paths (with `/`) under `root` matching `glob`, and whether the list was cut short.
fn walk(root: &Path, glob: &str) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    let mut seen = 0;
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            seen += 1;
            if seen > MAX_WALKED || out.len() >= MAX_LISTED {
                return (out, true);
            }
            let Ok(md) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if is_link(&md) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = format!("{prefix}{name}");
            if md.is_dir() {
                stack.push((entry.path(), format!("{rel}/")));
            } else if glob_match(glob, &rel) {
                out.push(rel);
            }
        }
    }
    (out, false)
}

impl Files {
    /// Files matching `glob`, sorted, and whether more were left out.
    pub fn list(&self, glob: &str) -> (Vec<String>, bool) {
        let (mut found, cut) = match self {
            Files::Dir(root) => walk(root, glob),
            Files::Virtual(files) => {
                let all: Vec<_> = files
                    .iter()
                    .filter(|(p, _)| glob_match(glob, p))
                    .map(|(p, _)| p.clone())
                    .collect();
                let cut = all.len() > MAX_LISTED;
                (all.into_iter().take(MAX_LISTED).collect(), cut)
            }
        };
        found.sort();
        (found, cut)
    }

    pub fn read(&self, rel: &str, from: u64, len: usize) -> Result<Page, String> {
        match self {
            Files::Dir(root) => read_page(root, rel, from, len),
            Files::Virtual(files) => {
                if !allowed_type(rel) || rel.contains("..") {
                    return Err("That path is not readable".into());
                }
                let text = files
                    .iter()
                    .find(|(p, _)| p == rel)
                    .map(|(_, t)| t)
                    .ok_or_else(|| format!("No such file: {rel}"))?;
                let size = text.len() as u64;
                page_of(std::io::Cursor::new(text.as_bytes()), size, rel, from, len)
            }
        }
    }

    /// Where this mod defines `def`, or patches it: XML files whose `<defName>` is it, and
    /// Patches files that name it.
    pub fn find_def(&self, def: &str) -> Vec<DefHit> {
        let (files, _) = self.list("**/*.xml");
        let tag = format!("<defName>{def}</defName>");
        let mut hits = Vec::new();
        for file in files.into_iter().take(DEF_FILES) {
            let Ok(page) = self.read(&file, 0, MAX_READ) else {
                continue;
            };
            let patch = file
                .split('/')
                .any(|part| part.eq_ignore_ascii_case("patches"));
            let found = page.text.lines().enumerate().find_map(|(i, line)| {
                let defines = line.replace(char::is_whitespace, "").contains(&tag);
                match (patch, defines, line.contains(def)) {
                    (false, true, _) => Some(("def", i + 1)),
                    (true, _, true) => Some(("patch", i + 1)),
                    _ => None,
                }
            });
            if let Some((kind, line)) = found {
                hits.push(DefHit { file, kind, line });
            }
        }
        hits
    }
}
