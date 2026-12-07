//! The Logs panel's state: the game's log read, split into lines and its errors grouped, all off
//! the window's thread; then a filter and a selection over it.
//!
//! A `Player.log` can run to hundreds of thousands of lines, and RimStack's gpui screen slowed to
//! a crawl on one. So nothing here is proportional to the log on a frame: the text is kept as one
//! string with the offsets where lines start, the panel builds only the rows on screen, and a
//! filter is worked out once per edit (on a thread in a window) into a list of line numbers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use rimstack_core::mods::library::Installed;
use rimstack_core::rimworld::logs::{self, Level};
use rune::{TextEdit, Waker};

/// Lines longer than this are cut where they're listed; the detail strip shows them whole.
pub const LISTED_CHARS: usize = 240;

/// Where a log comes from.
pub enum Source {
    /// The newest log the game wrote, found under its settings folder.
    Game(PathBuf),
    File(PathBuf),
    /// A made-up log of about `lines` lines, for made-up mods, scenes and tests.
    Sample {
        lines: usize,
        mods: Vec<String>,
    },
}

/// Who owns which assembly, worked out on the reading thread: reading a mod's `Assemblies`
/// folder touches the disk.
pub enum Owners {
    /// Made-up mods: their assembly is their name without spaces.
    Named(Vec<String>),
    /// Installed mods in the load order, with the name each is shown by.
    Installed(Vec<(Installed, String)>),
}

impl Owners {
    /// Each assembly's owner, as an index into the names returned beside it.
    fn assemblies(self) -> (HashMap<String, usize>, Vec<String>) {
        let mut found = HashMap::new();
        let names = match self {
            Owners::Named(names) => {
                for (at, name) in names.iter().enumerate() {
                    found.entry(assembly_of(name)).or_insert(at);
                }
                names
            }
            Owners::Installed(mods) => {
                let mut names = Vec::with_capacity(mods.len());
                for (at, (installed, name)) in mods.into_iter().enumerate() {
                    for assembly in installed.assemblies() {
                        found.entry(assembly).or_insert(at);
                    }
                    names.push(name);
                }
                names
            }
        };
        (found, names)
    }
}

/// A made-up mod's assembly name: its name in lower case, letters and digits only.
pub fn assembly_of(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// One kind of error, as `rimstack-core` groups them.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub head: String,
    pub count: usize,
    /// 0-based, the first time it happened.
    pub line: usize,
    pub trace: Vec<String>,
    /// The mods its stack trace points at, by name.
    pub mods: Vec<String>,
}

/// A log read and grouped. Shared with filter threads, so it's never copied.
pub struct Loaded {
    /// What the log is: its path, or "Sample log".
    pub name: String,
    text: String,
    /// `text` in ASCII lower case, so a byte offset in one is the same in the other.
    lower: String,
    /// Where each line starts in `text`, plus one past the end.
    starts: Vec<usize>,
    pub levels: Vec<Option<Level>>,
    pub groups: Vec<Group>,
    pub errors: usize,
    pub warnings: usize,
    pub millis: u128,
}

impl Loaded {
    /// Blocks on the disk and on the whole log: call it off the window's thread.
    pub fn read(source: Source, owners: Owners) -> Result<Loaded, String> {
        let started = Instant::now();
        let (name, text) = match source {
            Source::Game(settings) => {
                let path = logs::files(&settings).into_iter().next().ok_or(
                    "The game hasn't written a log yet: start RimWorld once, then open it again",
                )?;
                let text = logs::read(&path).map_err(|e| e.to_string())?;
                (path.display().to_string(), text)
            }
            Source::File(path) => {
                if !path.is_file() {
                    return Err(format!("There's no log at {}", path.display()));
                }
                let text = logs::read(&path).map_err(|e| e.to_string())?;
                (path.display().to_string(), text)
            }
            Source::Sample { lines, mods } => ("Sample log".to_string(), sample(lines, &mods)),
        };
        let (assemblies, owners) = owners.assemblies();
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        if text.ends_with('\n') || text.is_empty() {
            starts.pop();
        }
        starts.push(text.len());
        let levels = logs::levels(&text);
        let mut groups: Vec<Group> = logs::errors(&text)
            .into_iter()
            .map(|g| Group {
                mods: logs::mods_in(&g, &assemblies)
                    .into_iter()
                    .map(|at| owners[at].clone())
                    .collect(),
                head: g.head,
                count: g.count,
                line: g.line.saturating_sub(1),
                trace: g.trace,
            })
            .collect();
        // The worst first; ties stay in the order they first happened.
        groups.sort_by_key(|g| std::cmp::Reverse(g.count));
        let errors = levels.iter().filter(|l| **l == Some(Level::Error)).count();
        let warnings = levels
            .iter()
            .filter(|l| **l == Some(Level::Warning))
            .count();
        Ok(Loaded {
            name,
            lower: text.to_ascii_lowercase(),
            text,
            starts,
            levels,
            groups,
            errors,
            warnings,
            millis: started.elapsed().as_millis(),
        })
    }

    pub fn lines(&self) -> usize {
        self.starts.len() - 1
    }

    /// Line `at` (0-based) without its line break; empty past the end.
    pub fn line(&self, at: usize) -> &str {
        match (self.starts.get(at), self.starts.get(at + 1)) {
            (Some(&from), Some(&to)) => self.text[from..to].trim_end_matches(['\n', '\r']),
            _ => "",
        }
    }

    pub fn level(&self, at: usize) -> Option<Level> {
        self.levels.get(at).copied().flatten()
    }

    /// The lines holding `needle`, case-blind. One search over the whole text, then each hit
    /// mapped to its line, so a rare word in a huge log costs little.
    pub fn matching(&self, needle: &str) -> Vec<u32> {
        let needle = needle.to_ascii_lowercase();
        let mut found: Vec<u32> = Vec::new();
        let mut from = 0;
        while let Some(at) = self.lower[from..].find(&needle) {
            let at = from + at;
            let line = self.starts.partition_point(|&s| s <= at) - 1;
            found.push(line as u32);
            // On to the next line: one hit is enough to show it.
            from = self.starts[line + 1].max(at + 1);
            if from >= self.lower.len() {
                break;
            }
        }
        found
    }
}

/// `text` cut to `most` characters, with an ellipsis when it was longer.
pub fn cut(text: &str, most: usize) -> std::borrow::Cow<'_, str> {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]).into(),
        None => text.into(),
    }
}

/// The panel's state.
#[derive(Default)]
pub struct Logs {
    pub loaded: Option<Arc<Loaded>>,
    pub filter: TextEdit,
    /// The lines the filter lets through; `None` shows every line.
    shown: Option<Arc<Vec<u32>>>,
    /// The selected line, 0-based.
    pub line: Option<usize>,
    pub group: Option<usize>,
    /// Bumped whenever the rows change, so the list re-keys only then.
    pub revision: u64,
    /// A line to bring into view on the next poll, which has the window's `Tx`.
    pub reveal: Option<usize>,
    reading: Option<Receiver<Result<Loaded, String>>>,
    filtering: Option<Receiver<(String, Vec<u32>)>>,
}

impl Logs {
    /// The error group picked in the list, if any.
    pub fn selected_group(&self) -> Option<&Group> {
        self.loaded.as_ref()?.groups.get(self.group?)
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    pub fn is_filtering(&self) -> bool {
        self.filtering.is_some()
    }

    /// Reads `source` on a thread when there's a window to wake, in place otherwise (headless
    /// runs and tests stay synchronous, as saves do).
    pub fn open(
        &mut self,
        source: Source,
        owners: Owners,
        waker: Option<&Waker>,
    ) -> Result<String, String> {
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(Loaded::read(source, owners));
                    waker();
                });
                self.reading = Some(rx);
                Ok("Reading the log…".into())
            }
            None => {
                let loaded = Loaded::read(source, owners)?;
                Ok(self.landed(loaded, None))
            }
        }
    }

    fn landed(&mut self, loaded: Loaded, waker: Option<&Waker>) -> String {
        let said = format!(
            "Read {} lines of {} in {} ms: {} error group{}, {} errors, {} warnings",
            loaded.lines(),
            loaded.name,
            loaded.millis,
            loaded.groups.len(),
            crate::ui::plural(loaded.groups.len()),
            loaded.errors,
            loaded.warnings
        );
        self.loaded = Some(Arc::new(loaded));
        self.line = None;
        self.group = None;
        self.shown = None;
        self.revision += 1;
        let text = self.filter.text.clone();
        if !text.is_empty() {
            self.filter_by(&text, waker);
        }
        said
    }

    /// Lands a finished read or filter; the sentence for the status bar when something changed.
    pub fn poll(&mut self, waker: Option<&Waker>) -> Option<String> {
        let mut said = None;
        if let Some(rx) = &self.filtering
            && let Ok((needle, lines)) = rx.try_recv()
        {
            self.filtering = None;
            // A result for an older edit is dropped: a newer one is on its way.
            if needle == self.filter.text {
                said = Some(self.filtered(lines));
            }
        }
        if let Some(rx) = &self.reading
            && let Ok(result) = rx.try_recv()
        {
            self.reading = None;
            said = Some(match result {
                Ok(loaded) => self.landed(loaded, waker),
                Err(why) => format!("Log not read: {why}"),
            });
        }
        said
    }

    /// Filters to the lines holding `text`; on a thread when there's a window, so typing never
    /// waits on a huge log.
    pub fn filter_by(&mut self, text: &str, waker: Option<&Waker>) -> String {
        if self.filter.text != text {
            self.filter = TextEdit::new(text);
        }
        let Some(loaded) = self.loaded.clone() else {
            return "No log is open".into();
        };
        if text.is_empty() {
            self.filtering = None;
            self.shown = None;
            self.revision += 1;
            return format!("Every line shown: {}", loaded.lines());
        }
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let (waker, needle) = (waker.clone(), text.to_string());
                std::thread::spawn(move || {
                    let lines = loaded.matching(&needle);
                    let _ = tx.send((needle, lines));
                    waker();
                });
                self.filtering = Some(rx);
                "Filtering…".into()
            }
            None => {
                let lines = loaded.matching(text);
                self.filtered(lines)
            }
        }
    }

    fn filtered(&mut self, lines: Vec<u32>) -> String {
        let n = lines.len();
        self.shown = Some(Arc::new(lines));
        self.revision += 1;
        format!(
            "{n} line{} match {:?}",
            crate::ui::plural(n),
            self.filter.text
        )
    }

    /// How many rows the list shows.
    pub fn rows(&self) -> usize {
        match (&self.shown, &self.loaded) {
            (Some(shown), _) => shown.len(),
            (None, Some(loaded)) => loaded.lines(),
            (None, None) => 0,
        }
    }

    /// The line shown at row `row`.
    pub fn line_at(&self, row: usize) -> Option<usize> {
        match &self.shown {
            Some(shown) => shown.get(row).map(|&l| l as usize),
            None => (row < self.rows()).then_some(row),
        }
    }

    /// The row line `line` is shown at, if the filter lets it through.
    pub fn row_of(&self, line: usize) -> Option<usize> {
        match &self.shown {
            Some(shown) => shown.binary_search(&(line as u32)).ok(),
            None => (line < self.rows()).then_some(line),
        }
    }

    pub fn is_shown(&self, line: usize) -> bool {
        self.row_of(line).is_some()
    }

    /// Selects the `at`th group (0-based, as listed) and brings its first line into view,
    /// clearing a filter that hides it.
    pub fn select_group(&mut self, at: usize) -> Result<String, String> {
        let loaded = self.loaded.clone().ok_or("No log is open")?;
        let group = loaded.groups.get(at).ok_or_else(|| {
            format!(
                "There are {} error groups; {at} isn't one",
                loaded.groups.len()
            )
        })?;
        self.group = Some(at);
        self.show_line(group.line);
        Ok(format!(
            "{}× {} (first at line {})",
            group.count,
            cut(&group.head, 80),
            group.line + 1
        ))
    }

    /// Selects line `line` (1-based, as numbered) and brings it into view.
    pub fn select_line(&mut self, line: usize) -> Result<String, String> {
        let lines = self.loaded.as_ref().ok_or("No log is open")?.lines();
        if line == 0 || line > lines {
            return Err(format!("The log has lines 1 to {lines}"));
        }
        self.show_line(line - 1);
        Ok(format!("Line {line}"))
    }

    fn show_line(&mut self, line: usize) {
        if !self.is_shown(line) {
            self.filter = TextEdit::new("");
            self.filtering = None;
            self.shown = None;
            self.revision += 1;
        }
        self.line = Some(line);
        self.reveal = Some(line);
    }
}

const MESSAGES: [&str; 8] = [
    "Loaded {n} defs from Mods",
    "Initializing new game with mods",
    "[Harmony] Patched {n} methods",
    "Reloading content for {mod}",
    "Graphics: texture atlas rebuilt ({n} textures)",
    "Map generated in {n} ms",
    "Autosaving",
    "Pawn {n} finished a job",
];

/// A made-up 1.7-style log: timestamps and levels, mostly chatter, warnings now and then, and
/// errors with stack traces that point at `mods`. The same `lines` always give the same log.
pub fn sample(lines: usize, mods: &[String]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(lines * 90);
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let fallback = ["Sample Mod".to_string()];
    let mods = if mods.is_empty() { &fallback[..] } else { mods };
    let mut written = 0;
    while written < lines {
        let r = next();
        let (h, m, s, ms) = (
            written / 36000 % 24,
            written / 600 % 60,
            written / 10 % 60,
            r % 1000,
        );
        let stamp = format!("2026-12-07 {h:02}:{m:02}:{s:02}.{ms:03}");
        let n = r % 5000;
        let a_mod = &mods[(r >> 20) as usize % mods.len().min(24)];
        match r % 100 {
            0..=2 => {
                let ns = mods_namespace(a_mod);
                let what = ["NullReferenceException", "ArgumentOutOfRangeException"]
                    [(r >> 8) as usize % 2];
                let _ = writeln!(
                    out,
                    "{stamp} ERROR [Verse] Exception ticking {ns}: System.{what}: Object reference not set to an instance of an object"
                );
                let _ = writeln!(
                    out,
                    "  at {ns}.Comps.CompTick.Tick () [0x00012] in <{n:x}>:0"
                );
                let _ = writeln!(
                    out,
                    "  at Verse.ThingWithComps.Tick () [0x00010] in <1f2e>:0"
                );
                let _ = writeln!(
                    out,
                    "  at Verse.TickManager.DoSingleTick () [0x00157] in <1f2e>:0"
                );
                written += 4;
            }
            3..=4 => {
                let _ = writeln!(
                    out,
                    "{stamp} ERROR Could not resolve cross-reference to Verse.ThingDef named Steel{n} (wanter=thingDef)"
                );
                written += 1;
            }
            5..=12 => {
                let _ = writeln!(
                    out,
                    "{stamp} WARN  {a_mod}: texture {n} is not a power of two; it will look blurry. A very long warning that keeps going so the row has to cut it off well before its end, as real mods' warnings often do when they dump a whole def or a path to a file somewhere deep in the Workshop folder."
                );
                written += 1;
            }
            _ => {
                let said = MESSAGES[(r >> 12) as usize % MESSAGES.len()]
                    .replace("{n}", &n.to_string())
                    .replace("{mod}", a_mod);
                let _ = writeln!(out, "{stamp} INFO  {said}");
                written += 1;
            }
        }
    }
    out
}

fn mods_namespace(name: &str) -> String {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<String> {
        vec!["Fluffy Weapons 3".into(), "Better Trees 7".into()]
    }

    fn loaded(lines: usize) -> Loaded {
        Loaded::read(
            Source::Sample {
                lines,
                mods: names(),
            },
            Owners::Named(names()),
        )
        .unwrap()
    }

    #[test]
    fn a_sample_log_splits_into_lines_with_levels_and_groups_pointing_at_mods() {
        let log = loaded(5_000);
        assert!((5_000..5_004).contains(&log.lines()), "{}", log.lines());
        assert!(log.errors > 0 && log.warnings > 0);
        assert!(!log.line(0).ends_with('\n') && log.line(0).starts_with("2026-12-07"));
        assert_eq!(log.line(log.lines()), "");
        let ticking: Vec<_> = log
            .groups
            .iter()
            .filter(|g| g.head.starts_with("Exception ticking"))
            .collect();
        assert!(!ticking.is_empty());
        assert!(
            ticking.iter().all(|g| g.mods.len() == 1),
            "each trace names its mod: {ticking:?}"
        );
        assert!(log.groups.windows(2).all(|w| w[0].count >= w[1].count));
        let g = &log.groups[0];
        assert_eq!(log.level(g.line), Some(Level::Error));
    }

    #[test]
    fn matching_finds_each_line_once_case_blind() {
        let log = loaded(2_000);
        let hits = log.matching("STEEL");
        assert!(!hits.is_empty());
        assert!(hits.windows(2).all(|w| w[0] < w[1]), "in order, no repeats");
        assert!(
            hits.iter()
                .all(|&l| log.line(l as usize).to_lowercase().contains("steel"))
        );
        let every = (0..log.lines())
            .filter(|&l| log.line(l).to_lowercase().contains("steel"))
            .count();
        assert_eq!(hits.len(), every);
        assert!(log.matching("no such words anywhere").is_empty());
    }

    #[test]
    fn selecting_a_group_clears_a_filter_that_hides_its_line() {
        let mut logs = Logs::default();
        logs.open(
            Source::Sample {
                lines: 3_000,
                mods: names(),
            },
            Owners::Named(names()),
            None,
        )
        .unwrap();
        logs.filter_by("INFO", None);
        let first = logs.loaded.as_ref().unwrap().groups[0].line;
        assert!(!logs.is_shown(first));
        logs.select_group(0).unwrap();
        assert!(logs.filter.text.is_empty());
        assert_eq!((logs.line, logs.reveal), (Some(first), Some(first)));
        assert!(logs.select_group(10_000).is_err());
    }

    #[test]
    fn a_missing_file_is_refused_in_words() {
        let dir = std::env::temp_dir().join(format!("rimhub-nolog-{}", std::process::id()));
        let err = Loaded::read(Source::File(dir.join("Player.log")), Owners::Named(vec![]))
            .err()
            .unwrap();
        assert!(err.contains("no log"), "{err}");
    }

    #[test]
    fn long_lines_are_cut_with_an_ellipsis() {
        assert_eq!(cut("abcdef", 3), "abc…");
        assert_eq!(cut("abc", 3), "abc");
    }
}
