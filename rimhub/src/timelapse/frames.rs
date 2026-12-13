//! The pictures Progress Renderer took: found on disk, read from their names (the only metadata
//! they carry), and grouped per world (its seed) and map. **Read only: nothing here modifies,
//! moves or deletes a picture.** Only the small index of picture sizes is written, in RimHub's
//! own folder.
//!
//! Progress Renderer names a picture `rimworld-<seed>-<year>-<quadrum>-<day>-<hour>-<map>`,
//! with `-alt<n>` added when the name was taken (a reloaded save renders the same stamp again).
//! The suffix is *not* a reliable order (Progress Renderer reuses the number of a deleted one),
//! so the **newest modified time wins**, the higher suffix breaks a tie, and the others are
//! counted, never deleted. A picture of the run the player abandoned by reloading (its time is
//! older than a later day's) is left out unless asked for.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::language::tr;
use crate::mod_settings::write::sha256;

/// Pictures listed per colony, colonies listed, files looked at, sizes remembered.
pub const MAX_FRAMES: usize = 20_000;
pub const MAX_COLONIES: usize = 200;
const MAX_FILES: usize = 200_000;
const MAX_INDEX: usize = 50_000;
/// The index is never read past this size.
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;
/// A picture whose time is this much older than an earlier-dated one's is from an abandoned run
/// (copying tools round times to a second or two).
const SLACK_MS: u64 = 2_000;

/// A moment in the game. The quadrum is 1 to 4 (Aprimay, Jugust, Septober, Decembary).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GameDate {
    pub year: u32,
    pub quadrum: u8,
    pub day: u8,
    pub hour: u8,
}

pub fn quadrum_name(quadrum: u8) -> String {
    match quadrum {
        1 => tr("Aprimay"),
        2 => tr("Jugust"),
        3 => tr("Septober"),
        _ => tr("Decembary"),
    }
    .into()
}

impl GameDate {
    /// "5502 Jugust 7, 08h".
    pub fn said(&self) -> String {
        format!(
            "{} {} {}, {:02}h",
            self.year,
            quadrum_name(self.quadrum),
            self.day,
            self.hour
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The file's name in its colony's folder.
    pub file: String,
    pub date: Option<GameDate>,
    /// A `Numbered` picture's number.
    pub counter: Option<u32>,
    /// When the file was last modified, in milliseconds since 1970.
    pub modified: u64,
    pub bytes: u64,
    /// Pixels; 0 when the header couldn't be read.
    pub w: u32,
    pub h: u32,
    /// The `-alt<n>` suffix; 0 for the plain name.
    pub alt: u32,
    /// From a run the player reloaded away from.
    pub reloaded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Colony {
    /// Stable for the same folder, seed and map.
    pub id: String,
    pub seed: String,
    /// `Map-<n>` when Progress Renderer named maps, else the tile part of the name.
    pub map: String,
    /// The settlement's name, when the names carry it (`Map-0-Greenhaven`).
    pub name: Option<String>,
    /// The tile folder's name without `tile-`.
    pub tile: Option<String>,
    pub folder: PathBuf,
    /// In order, the pictures to use: one per stamp. Includes `reloaded` ones, which `shown`
    /// leaves out by default.
    pub frames: Vec<Frame>,
    /// Re-renders of a stamp that a newer one replaced.
    pub older: usize,
    /// Pictures whose names carry no game date.
    pub undated: usize,
    /// Pictures past [`MAX_FRAMES`], not listed.
    pub over_cap: usize,
}

impl Colony {
    /// The pictures to use: all, or without those of a reloaded run.
    pub fn shown(&self, keep_reloaded: bool) -> impl Iterator<Item = &Frame> {
        self.frames
            .iter()
            .filter(move |f| keep_reloaded || !f.reloaded)
    }

    pub fn reloaded(&self) -> usize {
        self.frames.iter().filter(|f| f.reloaded).count()
    }

    pub fn first(&self, keep_reloaded: bool) -> Option<GameDate> {
        self.shown(keep_reloaded).find_map(|f| f.date)
    }

    pub fn last(&self, keep_reloaded: bool) -> Option<GameDate> {
        self.shown(keep_reloaded).filter_map(|f| f.date).last()
    }

    pub fn bytes(&self, keep_reloaded: bool) -> u64 {
        self.shown(keep_reloaded).map(|f| f.bytes).sum()
    }

    /// What to call it: the settlement, else the seed.
    pub fn title(&self) -> String {
        match self.name.as_deref() {
            Some(name)
                if !name.trim().is_empty() && !name.trim().eq_ignore_ascii_case("PlayerHome") =>
            {
                name.to_owned()
            }
            _ => format!("{} / {}", self.seed, self.map),
        }
    }
}

/// What one scan found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub colonies: Vec<Colony>,
    /// The folders that were there to look in, and those that weren't.
    pub looked_in: Vec<PathBuf>,
    pub missing: Vec<PathBuf>,
    /// Colonies past [`MAX_COLONIES`], not listed.
    pub dropped: usize,
}

/// How much one scan lists; tests use smaller ones.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub frames: usize,
    pub colonies: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            frames: MAX_FRAMES,
            colonies: MAX_COLONIES,
        }
    }
}

// Reading names.

/// What a picture's name says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub seed: String,
    pub stamp: Stamp,
    /// What follows the stamp: the tile, or `Map-<n>-<settlement>`.
    pub map: String,
    pub alt: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stamp {
    /// Year, quadrum as written (0 to 4), day, hour.
    Date(u32, u8, u8, u8),
    Counter(u32),
    /// A name that isn't Progress Renderer's: its own stamp, ordered by file time.
    Name(String),
}

fn digits(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit())
}

/// The date block at token `at` of `tokens`: year (4 digits or more), quadrum (0 to 4), day and
/// hour (2 digits each), with something after it.
fn date_at(tokens: &[&str], at: usize) -> Option<Stamp> {
    let [year, quadrum, day, hour, _, ..] = tokens.get(at..)? else {
        return None;
    };
    if !(digits(year) && year.len() >= 4 && digits(day) && day.len() == 2) {
        return None;
    }
    if !(digits(hour) && hour.len() == 2 && quadrum.len() == 1) {
        return None;
    }
    let quadrum: u8 = quadrum.parse().ok().filter(|q| *q <= 4)?;
    Some(Stamp::Date(
        year.parse().ok()?,
        quadrum,
        day.parse().ok()?,
        hour.parse().ok()?,
    ))
}

/// A picture's name read the way Progress Renderer wrote it. `seed_folder` is the name of the
/// folder the seed has when pictures are kept per world: it anchors the name, so a seed that
/// itself looks like a date can't confuse it. Without one the first date-shaped block counts
/// (seeds are words; map names such as `Map-0-…` come after the date).
pub fn parse_name(file: &str, seed_folder: Option<&str>) -> Option<Parsed> {
    let at = file.rfind('.')?;
    let (stem, extension) = (&file[..at], file[at + 1..].to_ascii_lowercase());
    if !["jpg", "jpeg", "png"].contains(&extension.as_str()) {
        return None;
    }
    let rest = stem.strip_prefix("rimworld-")?;
    // `-alt<n>` at the end.
    let (rest, alt) = match rest.rfind("-alt") {
        Some(at) if digits(&rest[at + 4..]) => (&rest[..at], rest[at + 4..].parse().ok()?),
        _ => (rest, 0),
    };
    let tokens: Vec<&str> = rest.split('-').collect();
    let anchored = seed_folder
        .filter(|seed| !seed.is_empty() && rest.starts_with(&format!("{seed}-")))
        .map(|seed| seed.split('-').count());
    // The anchored place first; a name that doesn't read there is looked at as a whole.
    let candidates: Vec<usize> = anchored.into_iter().chain(1..tokens.len()).collect();
    let found = candidates.iter().find_map(|&at| {
        date_at(&tokens, at)
            .map(|stamp| (at, 4, stamp))
            .or_else(|| {
                // `Numbered`: a counter of six or more digits, then the map.
                let counter = tokens.get(at)?;
                (digits(counter) && counter.len() >= 6 && tokens.len() > at + 1)
                    .then(|| counter.parse().ok().map(|n| (at, 1, Stamp::Counter(n))))
                    .flatten()
            })
    })?;
    let (at, width, stamp) = found;
    let seed = tokens[..at].join("-");
    let map = tokens[at + width..].join("-");
    (!seed.is_empty() && !map.is_empty()).then_some(Parsed {
        seed,
        stamp,
        map,
        alt,
    })
}

/// `Map-<n>` and the settlement name from a map part like `Map-0-Greenhaven`; any other part
/// is its own map, with no name.
fn map_of(part: &str) -> (String, Option<String>) {
    let mut tokens = part.splitn(3, '-');
    if let (Some("Map"), Some(n), name) = (tokens.next(), tokens.next(), tokens.next())
        && digits(n)
    {
        let name = name.filter(|n| !n.is_empty()).map(str::to_owned);
        return (format!("Map-{n}"), name);
    }
    (part.to_owned(), None)
}

// The index of sizes.

/// Picture sizes remembered between scans, so a header is read once per file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Index {
    version: u32,
    /// `[path, bytes, modified, width, height]`.
    files: Vec<(String, u64, u64, u32, u32)>,
    #[serde(skip)]
    by_path: HashMap<String, (u64, u64, u32, u32)>,
    #[serde(skip)]
    seen: Vec<(String, u64, u64, u32, u32)>,
}

pub fn index_file(own: &Path) -> PathBuf {
    own.join("timelapse").join("index.json")
}

impl Index {
    pub fn load(own: &Path) -> Index {
        let file = index_file(own);
        let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= MAX_INDEX_BYTES);
        let mut index: Index = small
            .then(|| std::fs::read_to_string(&file).ok())
            .flatten()
            .and_then(|text| serde_json::from_str(&text).ok())
            .filter(|i: &Index| i.version == 1)
            .unwrap_or_default();
        index.by_path = index
            .files
            .drain(..)
            .map(|(p, b, m, w, h)| (p, (b, m, w, h)))
            .collect();
        index
    }

    /// Writes what this scan saw (and only that: files that are gone drop out), at most
    /// [`MAX_INDEX`] of them. Blocks on the disk.
    pub fn save(&mut self, own: &Path) {
        let file = index_file(own);
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        self.seen.truncate(MAX_INDEX);
        let out = Index {
            version: 1,
            files: std::mem::take(&mut self.seen),
            ..Index::default()
        };
        let Ok(json) = serde_json::to_string(&out) else {
            return;
        };
        let temp = file.with_extension("json.tmp");
        if std::fs::write(&temp, json).is_ok() {
            let _ = std::fs::rename(&temp, &file);
        }
    }

    /// The size of the picture at `path`, from the index or from its header.
    fn size(&mut self, path: &Path, bytes: u64, modified: u64) -> (u32, u32) {
        let key = path.display().to_string();
        let (w, h) = match self.by_path.get(&key) {
            Some(&(b, m, w, h)) if b == bytes && m == modified => (w, h),
            _ => header_size(path),
        };
        if self.seen.len() < MAX_INDEX {
            self.seen.push((key, bytes, modified, w, h));
        }
        (w, h)
    }
}

/// Pixels from the file's header alone; (0, 0) when it can't be read.
fn header_size(path: &Path) -> (u32, u32) {
    image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .unwrap_or((0, 0))
}

// Scanning.

/// A picture seen on disk, before the stamps are settled.
struct Seen {
    parsed: Option<Parsed>,
    file: String,
    path: PathBuf,
    modified: u64,
    bytes: u64,
}

#[derive(Default)]
struct Group {
    folder: PathBuf,
    tile: Option<String>,
    seed: String,
    map: String,
    seen: Vec<Seen>,
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The tile folders and the seed folder: `<root>/<seed>/tile-<a>,<b>`.
fn tile_of(dir: &Path) -> Option<String> {
    let name = dir.file_name()?.to_string_lossy();
    name.strip_prefix("tile-").map(str::to_owned)
}

/// The seed a folder names, for the pictures in it: the folder above a tile folder, or the
/// folder itself when it sits below the root.
fn seed_folder(dir: &Path, depth: usize) -> Option<String> {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    match (tile_of(dir), depth) {
        (Some(_), _) => dir.parent().and_then(name),
        (None, 0) => None,
        (None, _) => name(dir),
    }
}

/// Reads the pictures of `roots`, to two folders deep: `<root>/<seed>/tile-<a>,<b>/` and flat
/// files in any of them. `tmp/` is never read; `manually/` only when asked.
pub fn scan(roots: &[PathBuf], manual: bool, index: &mut Index, limits: Limits) -> Found {
    let mut found = Found::default();
    let mut groups: BTreeMap<(PathBuf, String, String), Group> = BTreeMap::new();
    let mut files = 0;
    let mut visited = Vec::new();
    for root in roots {
        if visited.contains(root) {
            continue;
        }
        visited.push(root.clone());
        if !root.is_dir() {
            found.missing.push(root.clone());
            continue;
        }
        found.looked_in.push(root.clone());
        let mut dirs = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = dirs.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            // A `manually/` folder belongs to the tile folder it is in.
            let inside = depth > 0
                && dir
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("manually"));
            let logical = match (inside, dir.parent()) {
                (true, Some(parent)) => parent.to_path_buf(),
                _ => dir.clone(),
            };
            let seed = seed_folder(&logical, depth - usize::from(inside));
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                if kind.is_dir() {
                    if name.eq_ignore_ascii_case("tmp") {
                        continue;
                    }
                    // `manually/` sits inside a tile folder, one level deeper than the rest.
                    let wanted = match name.eq_ignore_ascii_case("manually") {
                        true => manual && depth <= 2,
                        false => depth < 2,
                    };
                    if wanted {
                        dirs.push((entry.path(), depth + 1));
                    }
                    continue;
                }
                let lower = name.to_ascii_lowercase();
                if !kind.is_file()
                    || !(lower.ends_with(".jpg")
                        || lower.ends_with(".jpeg")
                        || lower.ends_with(".png"))
                {
                    continue;
                }
                files += 1;
                if files > MAX_FILES {
                    break;
                }
                let about = entry.metadata().ok();
                let parsed = parse_name(&name, seed.as_deref());
                let (seed_of, map_key) = match &parsed {
                    Some(p) => (p.seed.clone(), map_of(&p.map).0),
                    None => (seed.clone().unwrap_or_default(), String::new()),
                };
                let group = groups
                    .entry((dir.clone(), seed_of.clone(), map_key.clone()))
                    .or_insert_with(|| Group {
                        folder: dir.clone(),
                        tile: tile_of(&logical),
                        seed: seed_of,
                        map: map_key,
                        seen: Vec::new(),
                    });
                group.seen.push(Seen {
                    parsed,
                    path: entry.path(),
                    file: name,
                    modified: about
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .map_or(0, millis),
                    bytes: about.as_ref().map_or(0, |m| m.len()),
                });
            }
        }
    }
    let mut colonies: Vec<Colony> = groups
        .into_values()
        .map(|group| colony_of(group, index, limits))
        .collect();
    colonies.sort_by(|a, b| (&a.seed, &a.map, &a.folder).cmp(&(&b.seed, &b.map, &b.folder)));
    if colonies.len() > limits.colonies {
        found.dropped = colonies.len() - limits.colonies;
        colonies.truncate(limits.colonies);
    }
    found.colonies = colonies;
    found
}

fn colony_of(mut group: Group, index: &mut Index, limits: Limits) -> Colony {
    // Quadrum 0 is an older Progress Renderer's: 0 to 3, unless a 4 shows it counts 1 to 4.
    let quadrums = group
        .seen
        .iter()
        .filter_map(|s| match s.parsed.as_ref()?.stamp {
            Stamp::Date(_, q, ..) => Some(q),
            _ => None,
        });
    let (zero, four) = quadrums.fold((false, false), |(z, f), q| (z || q == 0, f || q == 4));
    let shift = u8::from(zero && !four);
    // Pictures of one stamp compete; the newest file wins, the higher suffix breaks a tie.
    let mut stamps: BTreeMap<Stamp, Vec<Seen>> = BTreeMap::new();
    let mut older = 0;
    let mut name = None;
    let mut names: Vec<(Stamp, String)> = Vec::new();
    for seen in group.seen.drain(..) {
        let stamp = match &seen.parsed {
            Some(p) => match p.stamp {
                Stamp::Date(y, q, d, h) => Stamp::Date(y, (q + shift).clamp(1, 4), d, h),
                ref other => other.clone(),
            },
            None => Stamp::Name(seen.file.clone()),
        };
        if let Some(p) = &seen.parsed
            && let Some(n) = map_of(&p.map).1
        {
            names.push((stamp.clone(), n));
        }
        stamps.entry(stamp).or_default().push(seen);
    }
    // The settlement is named as of the latest picture that names it.
    if let Some((_, n)) = names.into_iter().max_by(|a, b| a.0.cmp(&b.0)) {
        name = Some(n);
    }
    let mut listed: Vec<(Frame, PathBuf)> = Vec::new();
    let mut undated = 0;
    for (stamp, candidates) in stamps {
        older += candidates.len() - 1;
        let best = candidates
            .into_iter()
            .max_by_key(|s| (s.modified, s.parsed.as_ref().map_or(0, |p| p.alt)))
            .expect("a stamp has a picture");
        let (date, counter) = match stamp {
            Stamp::Date(year, quadrum, day, hour) => (
                Some(GameDate {
                    year,
                    quadrum,
                    day,
                    hour,
                }),
                None,
            ),
            Stamp::Counter(n) => (None, Some(n)),
            Stamp::Name(_) => (None, None),
        };
        if date.is_none() {
            undated += 1;
        }
        let frame = Frame {
            alt: best.parsed.as_ref().map_or(0, |p| p.alt),
            file: best.file,
            date,
            counter,
            modified: best.modified,
            bytes: best.bytes,
            w: 0,
            h: 0,
            reloaded: false,
        };
        listed.push((frame, best.path));
    }
    // In game order; pictures that carry neither a date nor a number go by file time, last.
    let loose = |f: &Frame| f.date.is_none() && f.counter.is_none();
    listed.sort_by_key(|(f, _)| {
        (
            loose(f),
            f.date,
            f.counter,
            if loose(f) { f.modified } else { 0 },
        )
    });
    let over_cap = listed.len().saturating_sub(limits.frames);
    listed.truncate(limits.frames);
    // Headers are read only for the pictures that are listed.
    let mut frames: Vec<Frame> = listed
        .into_iter()
        .map(|(mut f, path)| {
            (f.w, f.h) = index.size(&path, f.bytes, f.modified);
            f
        })
        .collect();
    // An abandoned run: a picture whose file is older than an earlier-dated one's.
    let mut newest = 0;
    for frame in frames
        .iter_mut()
        .filter(|f| f.date.is_some() || f.counter.is_some())
    {
        if frame.modified + SLACK_MS < newest {
            frame.reloaded = true;
        } else {
            newest = newest.max(frame.modified);
        }
    }
    let id = sha256(format!("{}|{}|{}", group.folder.display(), group.seed, group.map).as_bytes())
        [..12]
        .to_owned();
    Colony {
        id,
        seed: group.seed,
        map: group.map,
        name,
        tile: group.tile,
        folder: group.folder,
        frames,
        older,
        undated,
        over_cap,
    }
}

/// The median size of the newest `n` pictures of every colony, and their height, for the
/// disk estimate; `None` without pictures.
pub fn newest(colonies: &[Colony], n: usize) -> Option<(u64, u32, f32)> {
    let mut all: Vec<&Frame> = colonies.iter().flat_map(|c| &c.frames).collect();
    all.sort_by_key(|f| Reverse(f.modified));
    all.truncate(n);
    let last = all.first()?;
    let mut sizes: Vec<u64> = all.iter().map(|f| f.bytes).collect();
    sizes.sort_unstable();
    let aspect = if last.h > 0 {
        last.w as f32 / last.h as f32
    } else {
        1.0
    };
    Some((sizes[sizes.len() / 2], last.h, aspect))
}

/// Made-up colonies for scenes and for a window without an installed game: nothing on disk.
pub fn made_up() -> Found {
    let frame = |date: GameDate, bytes: u64| Frame {
        file: format!(
            "rimworld-Greenseed-{}-{}-{:02}-{:02}-Map-0-Greenhaven.jpg",
            date.year, date.quadrum, date.day, date.hour
        ),
        date: Some(date),
        counter: None,
        modified: 1_700_000_000_000 + u64::from(date.year) * 100_000 + u64::from(date.day) * 1000,
        bytes,
        w: 1080,
        h: 1080,
        alt: 0,
        reloaded: false,
    };
    let days = |from: u32, to: u32| {
        (from..=to).flat_map(|year| {
            (1..=4u8).flat_map(move |quadrum| {
                (1..=15u8).map(move |day| GameDate {
                    year,
                    quadrum,
                    day,
                    hour: 8,
                })
            })
        })
    };
    let mut greenhaven: Vec<Frame> = days(5500, 5506).map(|d| frame(d, 380_000)).collect();
    for f in greenhaven.iter_mut().rev().take(9) {
        f.reloaded = true;
    }
    let ridge: Vec<Frame> = days(5502, 5503)
        .map(|d| {
            let mut f = frame(d, 410_000);
            f.file = f
                .file
                .replace("Greenseed", "Windfall")
                .replace("Map-0-Greenhaven", "12345");
            f
        })
        .collect();
    let colony =
        |seed: &str, map: &str, name: Option<&str>, tile: &str, frames: Vec<Frame>, older| Colony {
            id: sha256(format!("{seed}|{map}").as_bytes())[..12].to_owned(),
            seed: seed.into(),
            map: map.into(),
            name: name.map(str::to_owned),
            tile: Some(tile.into()),
            folder: PathBuf::from(seed).join(format!("tile-{tile}")),
            frames,
            older,
            undated: 0,
            over_cap: 0,
        };
    Found {
        colonies: vec![
            colony(
                "Greenseed",
                "Map-0",
                Some("Greenhaven"),
                "0,1234",
                greenhaven,
                75,
            ),
            colony("Windfall", "12345", None, "0,5678", ridge, 0),
        ],
        looked_in: vec![PathBuf::from("RimHub").join("timelapse").join("frames")],
        missing: Vec::new(),
        dropped: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::Duration;

    fn parse(name: &str) -> Parsed {
        parse_name(name, None).unwrap_or_else(|| panic!("{name} should read"))
    }

    fn date(year: u32, quadrum: u8, day: u8, hour: u8) -> Stamp {
        Stamp::Date(year, quadrum, day, hour)
    }

    #[test]
    fn a_name_is_read_the_way_progress_renderer_wrote_it() {
        let p = parse("rimworld-Greenseed-5501-2-07-08-Map-0-Greenhaven-alt2.jpg");
        assert_eq!(p.seed, "Greenseed");
        assert_eq!(p.stamp, date(5501, 2, 7, 8));
        assert_eq!(p.map, "Map-0-Greenhaven");
        assert_eq!(p.alt, 2);
        assert_eq!(map_of(&p.map), ("Map-0".into(), Some("Greenhaven".into())));
        // A settlement with dashes and spaces in its name keeps both.
        let p = parse("rimworld-Greenseed-5501-2-07-08-Map-1-New Green-haven.JPG");
        assert_eq!(
            map_of(&p.map),
            ("Map-1".into(), Some("New Green-haven".into()))
        );
        // A tile in place of a map name; PNG; no suffix.
        let p = parse("rimworld-Greenseed-5500-1-01-00-12345.png");
        assert_eq!((p.map.as_str(), p.alt), ("12345", 0));
        assert_eq!(p.stamp, date(5500, 1, 1, 0));
        assert_eq!(map_of(&p.map), ("12345".into(), None));
        // Numbered.
        let p = parse("rimworld-Greenseed-000123-12345.jpg");
        assert_eq!(p.stamp, Stamp::Counter(123));
        assert_eq!(p.map, "12345");
        // Not Progress Renderer's.
        for no in [
            "holiday.jpg",
            "rimworld-Greenseed.jpg",
            "rimworld-Greenseed-5501-2-07-08-Map.txt",
            "rimworld--5501-2-07-08-12345.jpg",
            "rimworld-Greenseed-5501-9-07-08-12345.jpg",
        ] {
            assert!(parse_name(no, None).is_none(), "{no}");
        }
    }

    #[test]
    fn the_seed_folder_anchors_the_name_and_a_seed_may_have_dashes() {
        let name = "rimworld-Green-seed-5501-2-07-08-Map-0-Greenhaven.jpg";
        // Without the folder the first date-shaped block is the date, and the seed is what's before.
        assert_eq!(parse(name).seed, "Green-seed");
        assert_eq!(
            parse_name(name, Some("Green-seed")).unwrap().seed,
            "Green-seed"
        );
        // A seed that looks like a date is the seed when its folder says so.
        let odd = "rimworld-5500-1-01-01-5501-2-07-08-12345.jpg";
        let p = parse_name(odd, Some("5500-1-01-01")).unwrap();
        assert_eq!(
            (p.seed.as_str(), &p.stamp),
            ("5500-1-01-01", &date(5501, 2, 7, 8))
        );
        // A folder that isn't the seed falls back to the first block.
        assert_eq!(
            parse_name(name, Some("Elsewhere")).unwrap().seed,
            "Green-seed"
        );
    }

    #[test]
    fn quadrums_have_names_in_every_language() {
        for locale in [
            None,
            Some("de"),
            Some("es"),
            Some("fr"),
            Some("it"),
            Some("pl"),
            Some("pt"),
            Some("ru"),
            Some("ko"),
        ] {
            crate::language::install(locale);
            let names: Vec<String> = (1..=4).map(quadrum_name).collect();
            assert!(names.iter().all(|n| !n.is_empty()), "{locale:?}");
            let mut unique = names.clone();
            unique.dedup();
            assert_eq!(unique.len(), 4, "{locale:?}");
            let said = GameDate {
                year: 5502,
                quadrum: 2,
                day: 7,
                hour: 8,
            }
            .said();
            assert!(
                said.starts_with("5502 ") && said.ends_with(" 7, 08h"),
                "{said}"
            );
        }
        crate::language::install(None);
    }

    // Folders on disk.

    struct Place {
        dir: tempfile::TempDir,
    }

    impl Place {
        fn new() -> Place {
            Place {
                dir: tempfile::tempdir().unwrap(),
            }
        }

        fn root(&self) -> PathBuf {
            self.dir.path().join("frames")
        }

        /// A picture file `secs` seconds after an arbitrary start.
        fn put(&self, folder: &str, name: &str, secs: u64) -> PathBuf {
            let dir = self.root().join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            let file = File::create(&path).unwrap();
            std::io::Write::write_all(&mut &file, b"not really a picture").unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + secs))
                .unwrap();
            path
        }
    }

    fn scan_one(p: &Place) -> Found {
        scan(&[p.root()], false, &mut Index::default(), Limits::default())
    }

    fn name(day: u8, alt: u32) -> String {
        let suffix = if alt == 0 {
            String::new()
        } else {
            format!("-alt{alt}")
        };
        format!("rimworld-Greenseed-5501-1-{day:02}-08-12345{suffix}.jpg")
    }

    fn days(found: &Found) -> Vec<u8> {
        found.colonies[0]
            .frames
            .iter()
            .map(|f| f.date.unwrap().day)
            .collect()
    }

    #[test]
    fn per_colony_folders_flat_folders_and_old_layouts_are_grouped_per_world_and_map() {
        let p = Place::new();
        // One world in a tile folder with a comma (1.6 layers), another in an old `tile-<n>`.
        p.put(
            "Greenseed/tile-0,1234",
            "rimworld-Greenseed-5500-1-01-08-Map-0-Greenhaven.jpg",
            1,
        );
        p.put(
            "Greenseed/tile-0,1234",
            "rimworld-Greenseed-5500-1-02-08-Map-0-Greenhaven.jpg",
            2,
        );
        p.put(
            "Windfall/tile-99",
            "rimworld-Windfall-5500-1-01-08-99.png",
            3,
        );
        // A flat folder shared by two worlds and two maps.
        p.put("", "rimworld-Ashseed-5500-1-01-08-Map-0-Ashford.jpg", 4);
        p.put("", "rimworld-Ashseed-5500-1-01-08-Map-1-Outpost.jpg", 5);
        p.put("", "rimworld-Emberseed-5500-1-01-08-777.jpg", 6);
        // Left out: tmp, manually (unless asked), things that aren't pictures.
        p.put(
            "Greenseed/tile-0,1234/tmp",
            "rimworld-Greenseed-000001-Map-0-Greenhaven.jpg",
            7,
        );
        p.put(
            "Greenseed/tile-0,1234/manually",
            "rimworld-Greenseed-5500-1-03-08-Map-0-Greenhaven.jpg",
            8,
        );
        p.put("Greenseed/tile-0,1234", "notes.txt", 9);
        let found = scan_one(&p);
        let by = |seed: &str, map: &str| {
            found
                .colonies
                .iter()
                .find(|c| c.seed == seed && c.map == map)
        };
        assert_eq!(
            found.colonies.len(),
            5,
            "{:?}",
            found
                .colonies
                .iter()
                .map(|c| (&c.seed, &c.map))
                .collect::<Vec<_>>()
        );
        let green = by("Greenseed", "Map-0").unwrap();
        assert_eq!(green.frames.len(), 2);
        assert_eq!(green.name.as_deref(), Some("Greenhaven"));
        assert_eq!(green.tile.as_deref(), Some("0,1234"));
        assert_eq!(by("Windfall", "99").unwrap().tile.as_deref(), Some("99"));
        assert_eq!(
            by("Ashseed", "Map-0").unwrap().name.as_deref(),
            Some("Ashford")
        );
        assert_eq!(
            by("Ashseed", "Map-1").unwrap().name.as_deref(),
            Some("Outpost")
        );
        assert!(by("Emberseed", "777").unwrap().tile.is_none());
        // Colonies in a flat folder share its folder but not an id.
        let ids: std::collections::HashSet<_> = found.colonies.iter().map(|c| &c.id).collect();
        assert_eq!(ids.len(), 5);
        // `manually/` joins when asked; `tmp/` never does.
        let more = scan(&[p.root()], true, &mut Index::default(), Limits::default());
        let green = more
            .colonies
            .iter()
            .find(|c| c.seed == "Greenseed" && c.folder.ends_with("manually"))
            .unwrap();
        assert_eq!(green.frames.len(), 1);
        assert!(more.colonies.iter().all(|c| !c.folder.ends_with("tmp")));
    }

    #[test]
    fn quadrums_run_one_to_four_and_an_older_build_zero_to_three() {
        let p = Place::new();
        for (q, secs) in [(1, 1), (4, 2)] {
            p.put("a", &format!("rimworld-Newseed-5500-{q}-01-08-1.jpg"), secs);
        }
        for (q, secs) in [(0, 1), (3, 2)] {
            p.put("b", &format!("rimworld-Oldseed-5500-{q}-01-08-1.jpg"), secs);
        }
        let found = scan_one(&p);
        let quadrums = |seed: &str| -> Vec<u8> {
            let c = found.colonies.iter().find(|c| c.seed == seed).unwrap();
            c.frames.iter().map(|f| f.date.unwrap().quadrum).collect()
        };
        assert_eq!(quadrums("Newseed"), [1, 4]);
        assert_eq!(quadrums("Oldseed"), [1, 4], "0 to 3 counted as 1 to 4");
    }

    #[test]
    fn numbered_png_and_unparsable_names_are_kept_and_counted() {
        let p = Place::new();
        p.put("w/tile-1", "rimworld-Numseed-000002-1.png", 2);
        p.put("w/tile-1", "rimworld-Numseed-000001-1.png", 1);
        p.put("w/tile-1", "holiday.jpg", 3);
        p.put("w/tile-1", "other.png", 4);
        let found = scan_one(&p);
        let num = found.colonies.iter().find(|c| c.seed == "Numseed").unwrap();
        assert_eq!(
            num.frames.iter().map(|f| f.counter).collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );
        assert_eq!(num.undated, 2, "numbered pictures have no game date");
        // The rest fall back to the folder and file time, and are counted.
        let rest = found.colonies.iter().find(|c| c.seed == "w").unwrap();
        assert_eq!(rest.frames.len(), 2);
        assert_eq!(rest.undated, 2);
        assert_eq!(rest.frames[0].file, "holiday.jpg");
    }

    #[test]
    fn a_scan_stops_at_its_limits_and_says_so() {
        let p = Place::new();
        for day in 1..=9 {
            p.put("a", &name(day, 0), u64::from(day));
        }
        for seed in ["s1", "s2", "s3"] {
            p.put("b", &format!("rimworld-{seed}-5500-1-01-08-1.jpg"), 1);
        }
        let limits = Limits {
            frames: 5,
            colonies: 2,
        };
        let found = scan(&[p.root()], false, &mut Index::default(), limits);
        assert_eq!(found.colonies.len(), 2);
        assert_eq!(found.dropped, 2);
        let first = &found.colonies[0];
        assert_eq!(first.frames.len(), 5);
        assert_eq!(first.over_cap, 4);
        // The defaults are the design's.
        assert_eq!((MAX_FRAMES, MAX_COLONIES), (20_000, 200));
    }

    // The alt rules.

    #[test]
    fn plain_alt1_alt2_the_newest_file_is_kept_and_the_rest_counted() {
        let p = Place::new();
        p.put("w/tile-1", &name(1, 0), 10);
        p.put("w/tile-1", &name(1, 1), 30);
        p.put("w/tile-1", &name(1, 2), 20);
        let found = scan_one(&p);
        let c = &found.colonies[0];
        assert_eq!(c.frames.len(), 1);
        assert_eq!(c.frames[0].file, name(1, 1), "alt1 is the newest");
        assert_eq!(c.older, 2);
        // Nothing was touched.
        assert_eq!(
            std::fs::read_dir(p.root().join("w/tile-1"))
                .unwrap()
                .count(),
            3
        );
    }

    #[test]
    fn a_reused_lower_suffix_with_the_newest_time_beats_a_higher_one() {
        let p = Place::new();
        // alt2 was deleted, and its number was taken by a later render than alt3.
        p.put("w/tile-1", &name(1, 3), 20);
        p.put("w/tile-1", &name(1, 2), 40);
        p.put("w/tile-1", &name(1, 1), 10);
        let c = scan_one(&p).colonies.remove(0);
        assert_eq!(c.frames[0].file, name(1, 2));
        assert_eq!(c.older, 2);
    }

    #[test]
    fn equal_times_go_to_the_highest_suffix_and_the_plain_name_counts_as_zero() {
        let p = Place::new();
        p.put("w/tile-1", &name(1, 0), 10);
        p.put("w/tile-1", &name(1, 1), 10);
        p.put("w/tile-1", &name(1, 4), 10);
        p.put("w/tile-1", &name(1, 2), 10);
        let c = scan_one(&p).colonies.remove(0);
        assert_eq!(c.frames[0].file, name(1, 4));
        // A copy that reset the times leaves the plain name and one alt: the alt wins.
        let q = Place::new();
        q.put("w/tile-1", &name(2, 0), 5);
        q.put("w/tile-1", &name(2, 1), 5);
        assert_eq!(scan_one(&q).colonies[0].frames[0].file, name(2, 1));
    }

    #[test]
    fn a_plain_name_taken_again_after_its_deletion_and_newest_is_kept() {
        let p = Place::new();
        // alt1 is from the first run; the plain name was deleted and then rendered again.
        p.put("w/tile-1", &name(1, 1), 10);
        p.put("w/tile-1", &name(1, 0), 50);
        let c = scan_one(&p).colonies.remove(0);
        assert_eq!(c.frames[0].file, name(1, 0));
        assert_eq!(c.older, 1);
    }

    #[test]
    fn frames_of_an_abandoned_run_are_left_out_unless_asked_for() {
        let p = Place::new();
        // Days 1 to 10 in a first run (times 1 to 10), then a reload to day 5 and a replay to
        // day 7 (times 101 to 107, re-rendered as alts): days 8 to 10 are the old run's.
        for day in 1..=10u8 {
            p.put("w/tile-1", &name(day, 0), u64::from(day));
        }
        for day in 6..=7u8 {
            p.put("w/tile-1", &name(day, 1), 100 + u64::from(day));
        }
        let found = scan_one(&p);
        let c = &found.colonies[0];
        assert_eq!(days(&found), (1..=10).collect::<Vec<_>>());
        assert_eq!(c.older, 2);
        assert_eq!(c.reloaded(), 3);
        let shown = |keep| {
            c.shown(keep)
                .map(|f| f.date.unwrap().day)
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(false), [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(shown(true), (1..=10).collect::<Vec<_>>());
        assert_eq!(c.last(false).unwrap().day, 7);
        assert_eq!(c.last(true).unwrap().day, 10);
        assert!(c.bytes(true) > c.bytes(false));
        // Equal times (a copy that reset them) never read as a reload.
        let q = Place::new();
        for day in 1..=4u8 {
            q.put("w/tile-1", &name(day, 0), 7);
        }
        assert_eq!(scan_one(&q).colonies[0].reloaded(), 0);
    }

    #[test]
    fn sizes_come_from_headers_and_are_remembered_in_a_bounded_index() {
        let p = Place::new();
        let path = p.put("w/tile-1", &name(1, 0), 1);
        image::RgbImage::new(12, 8).save(&path).unwrap();
        let own = p.dir.path().join("RimHub");
        let mut index = Index::load(&own);
        let found = scan(&[p.root()], false, &mut index, Limits::default());
        let frame = &found.colonies[0].frames[0];
        assert_eq!((frame.w, frame.h), (12, 8));
        index.save(&own);
        // The next scan finds it in the index: a changed file is read again.
        let mut again = Index::load(&own);
        assert_eq!(again.by_path.len(), 1);
        let (w, h) = again.size(&path, frame.bytes, frame.modified);
        assert_eq!((w, h), (12, 8));
        again.by_path.values_mut().for_each(|v| v.2 = 99);
        assert_eq!(again.size(&path, frame.bytes, frame.modified), (12, 8));
        // The index is under RimHub's own folder and holds no more than its bound.
        assert!(index_file(&own).starts_with(&own));
        let mut big = Index::default();
        for n in 0..MAX_INDEX + 10 {
            big.seen.push((n.to_string(), 0, 0, 0, 0));
        }
        big.save(&own);
        assert_eq!(Index::load(&own).by_path.len(), MAX_INDEX);
    }

    #[test]
    fn the_newest_pictures_say_how_big_a_picture_is() {
        let p = Place::new();
        for day in 1..=3u8 {
            let path = p.put("w/tile-1", &name(day, 0), u64::from(day));
            image::RgbImage::new(20, 10).save(path).unwrap();
        }
        let found = scan_one(&p);
        let (bytes, height, aspect) = newest(&found.colonies, 20).unwrap();
        assert!(bytes > 0);
        assert_eq!(height, 10);
        assert!((aspect - 2.0).abs() < 0.01);
        assert!(newest(&[], 20).is_none());
    }

    /// A manual check on a real folder: `RIMHUB_FRAMES_DIR=<folder> cargo test real_folder --
    /// --ignored --nocapture`. Prints counts only.
    #[test]
    #[ignore]
    fn real_folder_counts() {
        let Some(dir) = std::env::var_os("RIMHUB_FRAMES_DIR") else {
            return;
        };
        let found = scan(
            &[PathBuf::from(dir)],
            false,
            &mut Index::default(),
            Limits::default(),
        );
        for c in &found.colonies {
            println!(
                "colony: kept {} older {} reloaded {} undated {} named {} tile {} sizes {}",
                c.frames.len(),
                c.older,
                c.reloaded(),
                c.undated,
                c.name.is_some(),
                c.tile.is_some(),
                c.frames
                    .iter()
                    .map(|f| (f.w, f.h))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
            );
        }
        println!("colonies {}", found.colonies.len());
    }
}
