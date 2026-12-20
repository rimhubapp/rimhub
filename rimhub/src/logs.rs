//! The Logs panel's state: the game's log read, split into lines and its errors grouped, all off
//! the window's thread; then a filter and a selection over it.
//!
//! A `Player.log` can run to hundreds of thousands of lines, and RimStack's gpui screen slowed to
//! a crawl on one. So nothing here is proportional to the log on a frame: the text is kept as one
//! string with the offsets where lines start, the panel builds only the rows on screen, and a
//! filter is worked out once per edit (on a thread in a window) into a list of line numbers.

use crate::language::tr;
use crate::{tr, tr_n};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use rimstack_core::kept::launches::{self, SinceClean};
use rimstack_core::mods::library::Installed;
use rimstack_core::rimworld::logs::{self, Level};
use rune::{TextEdit, Waker};

use crate::app::{Action, App};
use crate::launches::{History, Pick, Store};

/// Lines longer than this are cut where they're listed; the detail strip shows them whole.
pub const LISTED_CHARS: usize = 240;

/// Where a log comes from.
pub enum Source {
    /// One of the game's two logs, found under its settings folder: the newest, or with
    /// `previous` the one before it. With a `store` (an installed game in a real window), the
    /// launches are noted and both logs kept there; `active` is the load order now, the package
    /// IDs, to say what changed since each recorded launch.
    Game {
        settings: PathBuf,
        previous: bool,
        store: Option<Store>,
        /// Copies of the game's logs to keep.
        kept: usize,
        active: Vec<String>,
    },
    File(PathBuf),
    /// A made-up log of about `lines` lines, for made-up mods, scenes and tests.
    Sample {
        lines: usize,
        mods: Vec<String>,
        /// The load order now, which the made-up launches differ from.
        active: Vec<String>,
    },
}

/// What an error can be blamed on, worked out on the reading thread: reading a mod's
/// `Assemblies` folder touches the disk. RimStack's order of clues (`mods::blame`): a mod's code
/// in the stack trace first, then its package ID in the error's first line; never its name, as an
/// error uses the same words for other things.
pub struct Owner {
    /// The name the mod is shown by, which the panel and its actions use.
    pub name: String,
    pub package_id: String,
    /// Its Workshop ID, when it's a Workshop mod: an error that names its folder's path names it.
    pub workshop: Option<String>,
    /// The official game and DLCs are never blamed by their package ID: errors name them all the
    /// time about other mods' content.
    pub official: bool,
    code: Code,
}

enum Code {
    /// A made-up mod: its one assembly is its name without spaces.
    MadeUp,
    /// An installed mod in the load order: its `Assemblies` folder is read.
    Read(Box<Installed>),
    /// Not loaded, so its code can't be in a trace.
    None,
}

impl Owner {
    pub fn made_up(name: String) -> Owner {
        Owner {
            package_id: made_up_id(&name),
            workshop: Some(made_up_workshop(&name)),
            name,
            official: false,
            code: Code::MadeUp,
        }
    }

    /// An installed mod; `active` ones have their assemblies read.
    pub fn installed(installed: Installed, name: String, active: bool) -> Owner {
        let package_id = installed
            .about
            .as_ref()
            .map(|a| a.package_id.clone())
            .unwrap_or_default();
        use rimstack_core::rimworld::paths::Source;
        let official = installed.source == Source::Official;
        let workshop = (installed.source == Source::Workshop)
            .then(|| installed.folder.clone())
            .filter(|f| is_workshop_id(f));
        Owner {
            name,
            package_id,
            workshop,
            official,
            code: if active {
                Code::Read(Box::new(installed))
            } else {
                Code::None
            },
        }
    }
}

/// Every mod the log's errors could point at.
pub type Owners = Vec<Owner>;

/// A made-up mod's assembly name: its name in lower case, letters and digits only.
pub fn assembly_of(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// A made-up mod's package ID, which the sample log names in some errors.
pub fn made_up_id(name: &str) -> String {
    format!("madeup.{}", assembly_of(name))
}

/// A made-up mod's Workshop ID: ten digits from its name, the same each run.
pub fn made_up_workshop(name: &str) -> String {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("3{:09}", hash % 1_000_000_000)
}

/// Workshop IDs are long numbers; a short one would match any number in an error.
fn is_workshop_id(folder: &str) -> bool {
    folder.len() >= 6 && folder.bytes().all(|b| b.is_ascii_digit())
}

/// How many different errors `text` holds, as the Errors tab and the launches count them.
pub fn count_errors(text: &str) -> usize {
    blame(text, Owners::new()).0.len()
}

/// The errors' groups with the mods each points at, and the errors counted by mod, through
/// `rimstack-core`'s `mods::blame`. Mods are named by their shown names.
fn blame(text: &str, owners: Owners) -> (Vec<Group>, Vec<Culprit>) {
    use rimstack_core::mods::blame;
    use rimstack_core::mods::library::ModId;
    // Blame speaks in `ModId`s; one per owner, by place, maps back to the name.
    let id = |at: usize| ModId::new(0, at);
    let mut assemblies: HashMap<String, ModId> = HashMap::new();
    let mut ids: Vec<(String, ModId)> = Vec::new();
    let mut names: HashMap<ModId, String> = HashMap::with_capacity(owners.len());
    let mut package_ids: HashMap<ModId, String> = HashMap::with_capacity(owners.len());
    for (at, owner) in owners.into_iter().enumerate() {
        match owner.code {
            Code::MadeUp => {
                assemblies.entry(assembly_of(&owner.name)).or_insert(id(at));
            }
            Code::Read(installed) => {
                for assembly in installed.assemblies() {
                    assemblies.entry(assembly).or_insert(id(at));
                }
            }
            Code::None => {}
        }
        if !owner.official && !owner.package_id.is_empty() {
            ids.push((owner.package_id.clone(), id(at)));
        }
        // A Workshop mod's folder in a path (`…/294100/<its ID>/…`) names it as surely as its
        // package ID: core looks for both as whole words in the error's first line, after the
        // code in its trace.
        if let Some(workshop) = owner.workshop.filter(|w| is_workshop_id(w)) {
            ids.push((workshop, id(at)));
        }
        names.insert(id(at), owner.name);
        package_ids.insert(id(at), owner.package_id);
    }
    let groups = logs::errors(text);
    // A failed patch is named after its mod: the log's line begins with that mod's name.
    let by_name: HashMap<String, ModId> = names.iter().map(|(m, n)| (n.clone(), *m)).collect();
    let clues = blame::Clues {
        names: &by_name,
        assemblies: &assemblies,
        ids: &logs::Mentions::of(&ids),
    };
    let name_of = |m: ModId| names.get(&m).cloned().unwrap_or_default();
    let (pointed, blamed) = blame::of(&groups, &clues, &name_of);
    let groups = pointed
        .into_iter()
        .map(|p| Group {
            ids: p
                .mods
                .iter()
                .map(|n| package_ids.get(&n.mod_id).cloned().unwrap_or_default())
                .collect(),
            mods: p.mods.into_iter().map(|n| n.name).collect(),
            head: p.head,
            count: p.count,
            line: p.line.saturating_sub(1),
            trace: p.trace,
        })
        .collect();
    let culprits = blamed
        .into_iter()
        .map(|b| Culprit {
            name: (!b.name.is_empty()).then_some(b.name),
            kinds: b.kinds,
            times: b.times,
        })
        .collect();
    (groups, culprits)
}

/// The errors counted by the mod they point at (RimStack's "Mods" view of a log).
#[derive(Clone, Debug, PartialEq)]
pub struct Culprit {
    /// `None` for the errors that point at no mod.
    pub name: Option<String>,
    /// How many kinds of error, and how many times they were logged in all.
    pub kinds: usize,
    pub times: usize,
}

/// The left side of the panel: the error groups, or the errors counted by mod.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    #[default]
    Errors,
    Mods,
}

/// One kind of error, as `rimstack-core` groups them.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub head: String,
    pub count: usize,
    /// 0-based, the first time it happened.
    pub line: usize,
    pub trace: Vec<String>,
    /// The mods it points at, by shown name: the surest first (its code in the trace, else its
    /// package ID or its Workshop folder in the first line).
    pub mods: Vec<String>,
    /// Their package IDs, in the same order; empty for one that has none.
    pub ids: Vec<String>,
}

/// An error whose first line has a colon this soon is titled by what's before it.
const LONGEST_TITLE: usize = 90;

impl Group {
    /// The error's title and the rest of its first line, as RimStack lists them: "Exception
    /// ticking X" over "System.NullReferenceException: …". With no short colon, all title.
    pub fn title_and_detail(&self) -> (&str, &str) {
        title_and_detail(&self.head)
    }
}

/// A problem as plain text, to paste to a mod's author or a forum: its title, how often and
/// where, the game's version and build, the mods it points at with their package IDs, the line
/// logged and its stack trace. Always in English, as RimStack's is, so its reader can read it.
/// `game` stands in when the log doesn't say its version.
pub fn report(group: &Group, version: Option<&str>, game: &str) -> String {
    use std::fmt::Write;
    let (title, _) = group.title_and_detail();
    let mut out = String::new();
    let times = if group.count == 1 { "time" } else { "times" };
    let _ = writeln!(out, "{title}");
    let _ = writeln!(
        out,
        "Logged {} {times}, first at line {} of the log.",
        group.count,
        group.line + 1
    );
    match version {
        Some(version) => {
            let _ = writeln!(out, "RimWorld {version}");
        }
        None if !game.is_empty() => {
            let _ = writeln!(out, "RimWorld {game}");
        }
        None => {}
    }
    for (at, name) in group.mods.iter().enumerate() {
        let id = group.ids.get(at).filter(|id| !id.is_empty());
        let named = match id {
            Some(id) => format!("{name} ({id})"),
            None => name.clone(),
        };
        let lead = if at == 0 { "Likely mod" } else { "Also in" };
        let _ = writeln!(out, "{lead}: {named}");
    }
    let _ = write!(out, "\nLogged:\n{}\n", group.head.trim_end());
    if !group.trace.is_empty() {
        let _ = write!(out, "\nStack trace:\n{}\n", group.trace.join("\n"));
    }
    out
}

pub fn title_and_detail(head: &str) -> (&str, &str) {
    // A colon that ends a word: never a drive's (`D:/…`) or a time's.
    let colon = head.match_indices(':').map(|(at, _)| at).find(|&at| {
        head[at + 1..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    });
    match colon {
        Some(at) if (1..=LONGEST_TITLE).contains(&head[..at].chars().count()) => {
            (head[..at].trim_end(), head[at + 1..].trim())
        }
        _ => (head.trim_end(), ""),
    }
}

// Pin only digests of exact group headers. Never retain a second log or its file path.
type Signatures = Arc<Vec<[u8; 32]>>;
fn signatures(groups: &[Group]) -> Option<Signatures> {
    use sha2::{Digest, Sha256};
    if groups.len() > 50_000 {
        return None;
    }
    Some(Arc::new(
        groups
            .iter()
            .map(|g| Sha256::digest(g.head.as_bytes()).into())
            .collect(),
    ))
}

pub struct Baseline {
    keys: Signatures,
    pub label: String,
    pub delta: Option<Delta>,
}
pub struct Delta {
    pub added: Vec<usize>,
    pub gone: usize,
    pub shared: usize,
}

impl Baseline {
    fn compare(&mut self, loaded: &Loaded) {
        self.delta = loaded.signatures.as_ref().map(|current| {
            let mut previous: std::collections::HashSet<_> = self.keys.iter().collect();
            let mut added = Vec::new();
            for (at, key) in current.iter().enumerate() {
                if !previous.remove(key) {
                    added.push(at);
                }
            }
            Delta {
                shared: current.len() - added.len(),
                added,
                gone: previous.len(),
            }
        });
    }
}

/// A log read and grouped. Shared with filter threads, so it's never copied.
pub struct Loaded {
    /// What the log is: its path, or "Sample log".
    pub name: String,
    /// The file it was read from; `None` for a made-up log.
    pub file: Option<PathBuf>,
    /// For each group, where its run of look-alikes starts (itself when it's in none).
    run_of: Vec<usize>,
    /// For a run's first group, how many later ones are like it.
    more_like: Vec<usize>,
    /// The game's version and build as the log says it: "1.7.5028 rev893".
    pub version: Option<String>,
    /// When the file was written, in seconds since 1970.
    pub written: u64,
    /// The launches column, read beside a game log (and made up beside a sample); `None`
    /// leaves the one shown as it is.
    pub history: Option<History>,
    text: String,
    /// `text` in ASCII lower case, so a byte offset in one is the same in the other.
    lower: String,
    /// Where each line starts in `text`, plus one past the end.
    starts: Vec<usize>,
    pub levels: Vec<Option<Level>>,
    pub groups: Vec<Group>,
    signatures: Option<Arc<Vec<[u8; 32]>>>,
    /// The errors counted by mod: the ones pointing at no mod first, then the most logged.
    pub culprits: Vec<Culprit>,
    pub errors: usize,
    pub warnings: usize,
    pub millis: u128,
}

impl Loaded {
    pub fn signatures_available(&self) -> bool {
        self.signatures.is_some()
    }
    /// Blocks on the disk and on the whole log: call it off the window's thread.
    pub fn read(source: Source, owners: Owners) -> Result<Loaded, String> {
        let started = Instant::now();
        // A game log reads the launches too, and notes its errors once they're counted.
        let mut game = None;
        let mut file = None;
        let (name, text, written, mut history) = match source {
            Source::Game {
                settings,
                previous,
                store,
                kept,
                active,
            } => {
                let found = crate::launches::game_logs(&settings);
                let path = found.get(usize::from(previous)).cloned().ok_or_else(|| {
                    if previous {
                        tr("The game has kept no log of an earlier launch")
                    } else {
                        tr("The game hasn't written a log yet: start RimWorld once, then open it again")
                    }
                })?;
                let text = logs::read(&path).map_err(|e| e.to_string())?;
                let written = file_written(&path);
                let name = path.display().to_string();
                file = Some(path.clone());
                game = Some((found, path, store, kept, active, previous));
                (name, text, written, None)
            }
            Source::File(path) => {
                if !path.is_file() {
                    return Err(tr!("There's no log at {}", path.display()));
                }
                let text = logs::read(&path).map_err(|e| e.to_string())?;
                let written = file_written(&path);
                file = Some(path.clone());
                (path.display().to_string(), text, written, None)
            }
            Source::Sample {
                lines,
                mods,
                active,
            } => {
                let history = History::sample(&active);
                let written = history.last.map_or(0, |l| l.written);
                let text = sample(lines, &mods);
                (tr("Sample log").into(), text, written, Some(history))
            }
        };
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        if text.ends_with('\n') || text.is_empty() {
            starts.pop();
        }
        starts.push(text.len());
        let levels = logs::levels(&text);
        let (mut groups, culprits) = blame(&text, owners);
        // The worst first; ties stay in the order they first happened.
        groups.sort_by_key(|g| std::cmp::Reverse(g.count));
        if let Some((found, path, store, kept, active, previous)) = game {
            if let Some(store) = &store {
                let read = (!previous).then_some((path.as_path(), groups.len()));
                crate::launches::note_and_keep(store, &found, read, kept);
            }
            history = Some(History::read(&found, store.as_ref(), &active));
        }
        // Core folds runs of look-alikes; it needs only each group's first line.
        let heads: Vec<logs::ErrorGroup> = groups
            .iter()
            .map(|g| logs::ErrorGroup {
                head: g.head.clone(),
                trace: Vec::new(),
                count: g.count,
                line: g.line + 1,
            })
            .collect();
        let run_of = logs::runs(&heads);
        let mut more_like = vec![0; groups.len()];
        for (at, &start) in run_of.iter().enumerate() {
            if at != start {
                more_like[start] += 1;
            }
        }
        let errors = levels.iter().filter(|l| **l == Some(Level::Error)).count();
        let warnings = levels
            .iter()
            .filter(|l| **l == Some(Level::Warning))
            .count();
        Ok(Loaded {
            name,
            file,
            run_of,
            more_like,
            version: logs::game_version(&text),
            written,
            history,
            lower: text.to_ascii_lowercase(),
            text,
            starts,
            levels,
            signatures: signatures(&groups),
            groups,
            culprits,
            errors,
            warnings,
            millis: started.elapsed().as_millis(),
        })
    }

    pub fn lines(&self) -> usize {
        self.starts.len() - 1
    }

    /// How many different errors it holds: one that repeats counts once. The number the
    /// launches, the Errors tab and the screen's tab all show.
    pub fn distinct(&self) -> usize {
        self.groups.len()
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

fn file_written(path: &std::path::Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// `text` with a place to break after each `.`, `/`, `\`, `(` and `,`, as RimStack's trace has:
/// a path or a long type name has no spaces to wrap at.
pub fn breakable(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for c in text.chars() {
        out.push(c);
        if matches!(c, '.' | '/' | '\\' | '(' | ',') {
            out.push('\u{200b}');
        }
    }
    out
}

/// `text` cut to `most` characters, with an ellipsis when it was longer.
pub fn cut(text: &str, most: usize) -> std::borrow::Cow<'_, str> {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]).into(),
        None => text.into(),
    }
}

/// The since-clean card's contents, and the load order and launches it was worked out for.
type SinceCache = ((u64, u64), Rc<SinceClean>);

/// The panel's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    #[default]
    Overview,
    Errors,
    Raw,
}

#[derive(Default)]
pub struct Logs {
    pub page: Page,
    /// The player's choice for the launch history; `None` leaves it to the window: beside the
    /// report where there is room, folded away where it would take the page.
    pub history_open: Option<bool>,
    pub baseline: Option<Baseline>,
    pub return_filter: Option<String>,
    pub loaded: Option<Arc<Loaded>>,
    pub filter: TextEdit,
    /// The lines the filter lets through; `None` shows every line.
    shown: Option<Arc<Vec<u32>>>,
    /// The selected line, 0-based.
    pub line: Option<usize>,
    selection: BTreeSet<usize>,
    anchor: Option<usize>,
    pub group: Option<usize>,
    /// Bumped whenever the rows change, so the list re-keys only then.
    pub revision: u64,
    /// A line to bring into view on the next poll, which has the window's `Tx`.
    pub reveal: Option<usize>,
    /// What the left side lists: error groups, or the errors counted by mod.
    pub view: View,
    /// The error groups narrowed to one mod's (`Some(None)`: to those pointing at no mod).
    pub only: Option<Option<String>>,
    /// The groups listed, by their place in `Loaded::groups`.
    listed: Vec<usize>,
    /// Bumped whenever the listed groups or culprits change.
    pub groups_revision: u64,
    reading: Option<Receiver<Result<Loaded, String>>>,
    filtering: Option<Receiver<(String, Vec<u32>)>>,
    /// The launches column: the game's two logs and the launches recorded.
    pub history: History,
    /// Which launch is shown; `None` for a log opened by its path.
    pub picked: Option<Pick>,
    /// The launch whose log is being read, shown as picked once it lands.
    pub reading_pick: Option<Pick>,
    /// Where RimHub keeps launches and logs: only for an installed game in a real window.
    pub store: Option<Store>,
    /// Whether the selected problem's stack trace wraps its long lines.
    pub wrap_trace: bool,
    /// Whether long lines in the log wrap.
    pub wrap_lines: bool,
    /// Narrows the error groups to those whose line or mods hold this.
    pub group_filter: TextEdit,
    /// The runs of look-alike errors opened out, by their first group.
    open_runs: BTreeSet<usize>,
    /// The mod highlighted in the Mods view, by its place in the culprits.
    pub culprit: Option<usize>,
    /// In a narrow window, whether the error list is folded to its header so the reader has the
    /// page.
    pub list_folded: bool,
    /// Whether the since-the-last-clean-launch card lists the mods.
    pub since_open: bool,
    since: RefCell<Option<SinceCache>>,
    /// Bumped when the launches are read again.
    history_revision: u64,
    /// How long the last made-up log was, so picking it again makes the same one.
    pub sample_lines: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineSelection {
    #[default]
    Only,
    Range,
    Toggle,
}

impl LineSelection {
    pub fn is_only(&self) -> bool {
        *self == Self::Only
    }
}

impl Logs {
    pub fn pin(&mut self, on: bool) -> Result<String, String> {
        if !on {
            self.baseline = None;
            return Ok(String::new());
        }
        let loaded = self
            .loaded
            .as_ref()
            .filter(|_| self.record_shown().is_none())
            .ok_or_else(|| tr("No log is open"))?;
        let keys = loaded
            .signatures
            .clone()
            .ok_or_else(|| tr("Too many error groups to compare"))?;
        let time = self
            .picked
            .and_then(|p| self.history.time(p))
            .unwrap_or(loaded.written);
        let label = if time > 0 {
            crate::launches::moment(time)
        } else {
            loaded.name.clone()
        };
        self.baseline = Some(Baseline {
            keys,
            label,
            delta: None,
        });
        self.history_open = Some(true);
        Ok(tr("Choose another launch to compare").into())
    }

    pub fn selection_count(&self) -> usize {
        self.selection.len()
    }

    pub fn is_selected(&self, line: usize) -> bool {
        self.selection.contains(&line)
    }

    fn clear_selection(&mut self) {
        self.selection.clear();
        self.selection.extend(self.line);
        self.anchor = self.line;
    }

    /// The error group picked in the list, if any.
    pub fn selected_group(&self) -> Option<&Group> {
        self.loaded.as_ref()?.groups.get(self.group?)
    }

    /// The errors counted by mod; empty with no log.
    pub fn culprits(&self) -> &[Culprit] {
        self.loaded.as_ref().map_or(&[], |l| &l.culprits)
    }

    /// The groups listed on the left, by their place in `Loaded::groups`.
    pub fn listed(&self) -> &[usize] {
        &self.listed
    }

    fn list_groups(&mut self) {
        let Some(loaded) = &self.loaded else {
            self.listed.clear();
            return;
        };
        let wanted = self.group_filter.text.trim().to_lowercase();
        // Look-alikes fold only in the whole list: a filter or one mod's errors shows each.
        let whole = wanted.is_empty() && self.only.is_none();
        let holds = |said: &str| said.to_lowercase().contains(&wanted);
        self.listed = (0..loaded.groups.len())
            .filter(|&at| {
                let group = &loaded.groups[at];
                let start = loaded.run_of[at];
                if whole {
                    return start == at || self.open_runs.contains(&start);
                }
                self.only
                    .as_ref()
                    .is_none_or(|only| group.mods.first() == only.as_ref())
                    && (wanted.is_empty()
                        || holds(&group.head)
                        || group.mods.iter().any(|m| holds(m)))
            })
            .collect();
        self.groups_revision += 1;
    }

    /// Lists only the errors that point first at `name` (with `None`, at no mod) and shows the
    /// error groups, as RimStack's "Show its errors" does.
    pub fn only_mod(&mut self, name: Option<String>) -> Result<String, String> {
        let culprit = self
            .culprits()
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .ok_or_else(|| match &name {
                Some(name) => tr!("No error in this log points at {}", name),
                None => tr("Every error in this log points at a mod").into(),
            })?;
        self.only = Some(name);
        self.view = View::Errors;
        self.list_groups();
        if self.group.is_some_and(|g| !self.listed.contains(&g)) {
            self.group = None;
        }
        let what = culprit.name.as_deref().unwrap_or_else(|| tr("no mod"));
        Ok(tr_n!(
            culprit.kinds,
            "{} kind of error points at {}, logged {}",
            "{} kinds of error point at {}, logged {}",
            what,
            tr_n!(culprit.times, "{} time", "{} times")
        ))
    }

    /// How many later errors fold under group `at`, and whether they're shown; `None` when
    /// it heads no run or the list is narrowed.
    pub fn run(&self, at: usize) -> Option<(usize, bool)> {
        let more = *self.loaded.as_ref()?.more_like.get(at)?;
        let whole = self.group_filter.text.trim().is_empty() && self.only.is_none();
        (whole && more > 0).then(|| (more, self.open_runs.contains(&at)))
    }

    /// Opens out or folds the look-alikes under group `at`.
    pub fn toggle_run(&mut self, at: usize) -> Result<String, String> {
        let (more, open) = self
            .run(at)
            .ok_or_else(|| tr("No look-alike errors fold under that one"))?;
        if open {
            self.open_runs.remove(&at);
            // A folded-away selection moves to the line it folded under.
            if let (Some(group), Some(loaded)) = (self.group, &self.loaded)
                && loaded.run_of.get(group) == Some(&at)
            {
                self.group = Some(at);
            }
        } else {
            self.open_runs.insert(at);
        }
        self.list_groups();
        Ok(if open {
            tr_n!(
                more,
                "Folded {} look-alike error",
                "Folded {} look-alike errors"
            )
        } else {
            tr_n!(more, "Showing {} more like it", "Showing {} more like it")
        })
    }

    /// Narrows the error groups to those whose first line or mods hold `text`.
    pub fn filter_groups(&mut self, text: &str) -> Result<String, String> {
        self.loaded.as_ref().ok_or_else(|| tr("No log is open"))?;
        if self.group_filter.text != text {
            self.group_filter = TextEdit::new(text);
        }
        self.view = View::Errors;
        self.list_groups();
        Ok(tr_n!(
            self.listed.len(),
            "{} error group shown",
            "{} error groups shown"
        ))
    }

    /// Highlights the `at`th mod of the Mods view.
    pub fn select_culprit(&mut self, at: usize) -> Result<String, String> {
        let culprit = self.culprits().get(at).ok_or_else(|| {
            tr!(
                "The errors point at {} mods; {} isn't one",
                self.culprits().len(),
                at
            )
        })?;
        let name = culprit
            .name
            .clone()
            .unwrap_or_else(|| tr("No mod recognised").into());
        self.culprit = Some(at);
        self.view = View::Mods;
        Ok(name)
    }

    /// What differs between the last launch with no errors and `active`, kept until either
    /// changes: `revision` is the load order's.
    fn since_clean(
        &self,
        revision: u64,
        active: impl FnOnce() -> Vec<String>,
        name_of: &dyn Fn(&str) -> String,
    ) -> Option<Rc<SinceClean>> {
        let clean = self.history.clean.as_ref()?;
        let key = (revision, self.history_revision);
        if let Some((kept, since)) = self.since.borrow().as_ref()
            && *kept == key
        {
            return Some(since.clone());
        }
        let since = Rc::new(launches::since_clean(
            std::slice::from_ref(clean),
            &active(),
            name_of,
        )?);
        *self.since.borrow_mut() = Some((key, since.clone()));
        Some(since)
    }

    /// Lists every error group again.
    pub fn every_mod(&mut self) -> String {
        self.only = None;
        self.list_groups();
        tr("Every error group shown").into()
    }

    pub fn set_view(&mut self, view: View) -> Result<String, String> {
        self.loaded.as_ref().ok_or_else(|| tr("No log is open"))?;
        self.view = view;
        self.groups_revision += 1;
        Ok(match view {
            View::Errors => tr("Error groups").into(),
            View::Mods => {
                let n = self.culprits().iter().filter(|c| c.name.is_some()).count();
                tr_n!(
                    n,
                    "Errors by mod: {} mod pointed at",
                    "Errors by mod: {} mods pointed at"
                )
            }
        })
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
                let locale = crate::language::current_locale();
                std::thread::spawn(move || {
                    crate::language::install(Some(locale));
                    let _ = tx.send(Loaded::read(source, owners));
                    waker();
                });
                self.reading = Some(rx);
                Ok(tr("Reading the log…").into())
            }
            None => match Loaded::read(source, owners) {
                Ok(loaded) => Ok(self.landed(loaded, None)),
                Err(why) => {
                    self.reading_pick = None;
                    Err(why)
                }
            },
        }
    }

    /// The recorded launch at `at` whose log wasn't kept: the right side shows what RimHub
    /// recorded of it instead of a log.
    pub fn show_record(&mut self, at: usize) -> Result<String, String> {
        let launch = self.history.recorded.get(at).ok_or_else(|| {
            tr!(
                "There are {} recorded launches; {} isn't one",
                self.history.recorded.len(),
                at
            )
        })?;
        let when = crate::launches::moment(launch.time);
        self.picked = Some(Pick::Recorded(at));
        self.groups_revision += 1;
        Ok(tr!(
            "The launch of {}: its log wasn't kept, only its load order",
            when
        ))
    }

    /// The recorded launch shown without a log, if one is.
    pub fn record_shown(&self) -> Option<&crate::launches::Recorded> {
        match self.picked? {
            Pick::Recorded(at) => self
                .history
                .recorded
                .get(at)
                .filter(|r| r.opens == crate::launches::Opens::Nothing),
            _ => None,
        }
    }

    pub fn set_wrap_lines(&mut self, on: bool) -> String {
        self.wrap_lines = on;
        // Heights measured the other way are wrong: new rows.
        self.revision += 1;
        self.reveal = self.line;
        if on {
            tr("Long lines in the log wrap").into()
        } else {
            tr("Long lines in the log stay on one line").into()
        }
    }

    pub fn set_wrap_trace(&mut self, on: bool) -> String {
        self.wrap_trace = on;
        if on {
            tr("Long lines in the stack trace wrap").into()
        } else {
            tr("Long lines in the stack trace stay on one line").into()
        }
    }

    fn landed(&mut self, mut loaded: Loaded, waker: Option<&Waker>) -> String {
        let said = tr!(
            "Read {} lines of {} in {} ms: {}, logged {}; {}",
            loaded.lines(),
            loaded.name,
            loaded.millis,
            tr_n!(
                loaded.distinct(),
                "{} different error",
                "{} different errors"
            ),
            tr_n!(loaded.errors, "{} time", "{} times"),
            tr_n!(loaded.warnings, "{} warning", "{} warnings")
        );
        if let Some(history) = loaded.history.take() {
            self.history = self.history.renewed(history);
            self.history_revision += 1;
        }
        self.picked = self.reading_pick.take();
        if let Some(pick) = self.picked {
            self.history.read_as(pick, loaded.distinct());
        }
        if let Some(query) = self.return_filter.take() {
            self.filter = TextEdit::new(&query);
        }
        if let Some(base) = &mut self.baseline {
            base.compare(&loaded);
        }
        self.reveal = None;
        self.filtering = None;
        self.loaded = Some(Arc::new(loaded));
        self.line = None;
        self.clear_selection();
        self.group = None;
        self.culprit = None;
        self.open_runs.clear();
        self.shown = None;
        self.revision += 1;
        // A mod narrowed to in the last log may have no errors in this one.
        if let Some(Some(name)) = &self.only
            && !self
                .culprits()
                .iter()
                .any(|c| c.name.as_ref() == Some(name))
        {
            self.only = None;
        }
        self.list_groups();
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
                Err(why) => {
                    self.reading_pick = None;
                    tr!("Log not read: {}", why)
                }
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
            return tr("No log is open").into();
        };
        if text.is_empty() {
            self.filtering = None;
            self.shown = None;
            self.revision += 1;
            return tr!("Every line shown: {}", loaded.lines());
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
                tr("Filtering…").into()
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
        tr_n!(
            n,
            "{} line matches {}",
            "{} lines match {}",
            format!("{:?}", self.filter.text)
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
        let loaded = self.loaded.clone().ok_or_else(|| tr("No log is open"))?;
        let group = loaded.groups.get(at).ok_or_else(|| {
            tr!(
                "There are {} error groups; {} isn't one",
                loaded.groups.len(),
                at
            )
        })?;
        // A group that isn't listed is brought back: out of its run, or by dropping what
        // narrows the list.
        if !self.listed.contains(&at) {
            self.only = None;
            self.group_filter = TextEdit::new("");
            self.open_runs.insert(loaded.run_of[at]);
            self.list_groups();
        }
        self.group = Some(at);
        self.page = Page::Errors;
        Ok(tr!(
            "{}× {} (first at line {})",
            group.count,
            cut(&group.head, 80),
            group.line + 1
        ))
    }

    /// Selects line `line` (1-based, as numbered) and brings it into view.
    pub fn select_line(&mut self, line: usize) -> Result<String, String> {
        self.select_line_with(line, LineSelection::Only)
    }

    fn checked_line(&self, line: usize) -> Result<usize, String> {
        let lines = self
            .loaded
            .as_ref()
            .ok_or_else(|| tr("No log is open"))?
            .lines();
        if line == 0 || line > lines {
            return Err(tr!("The log has lines 1 to {}", lines));
        }
        Ok(line - 1)
    }

    pub fn select_range(&mut self, from: usize, to: usize) -> Result<String, String> {
        let from = self.checked_line(from)?;
        let to = self.checked_line(to)?;
        if !self.is_shown(from) {
            self.reveal_line(from);
        } else if !self.is_shown(to) {
            self.reveal_line(to);
        }
        self.reveal = None;
        self.set_range(Some(from), to);
        Ok(tr!("Line {}", to + 1))
    }

    fn set_range(&mut self, from: Option<usize>, to: usize) {
        let row = self.row_of(to).expect("visible line");
        let anchor = from.and_then(|line| self.row_of(line)).unwrap_or(row);
        self.selection = (anchor.min(row)..=anchor.max(row))
            .filter_map(|row| self.line_at(row))
            .collect();
        self.anchor = self.line_at(anchor);
        self.line = Some(to);
    }

    pub fn select_line_with(&mut self, line: usize, how: LineSelection) -> Result<String, String> {
        let at = self.checked_line(line)?;
        match how {
            LineSelection::Only => self.show_line(at),
            LineSelection::Range => {
                self.reveal_line(at);
                self.set_range(self.anchor, at);
            }
            LineSelection::Toggle => {
                if self.selection.remove(&at) {
                    if self.line == Some(at) {
                        self.line = self.selection.first().copied();
                    }
                    self.anchor = self.line;
                    self.reveal = self.line;
                } else {
                    self.reveal_line(at);
                    self.selection.insert(at);
                    self.line = Some(at);
                    self.anchor = Some(at);
                }
            }
        }
        Ok(match self.line {
            Some(line) => tr!("Line {}", line + 1),
            None => tr("Select a line or an error group to read it whole").into(),
        })
    }

    fn show_line(&mut self, line: usize) {
        self.reveal_line(line);
        self.line = Some(line);
        self.clear_selection();
    }

    fn reveal_line(&mut self, line: usize) {
        if !self.is_shown(line) {
            self.filter = TextEdit::new("");
            self.filtering = None;
            self.shown = None;
            self.revision += 1;
        }
        self.reveal = Some(line);
    }
}

/// The load order as launches are compared with it. Made-up mods have no package ID, so
/// they go by the one lists give them.
pub fn ids_now(app: &App) -> Vec<String> {
    app.mods
        .list(crate::model::Side::Active)
        .iter()
        .filter_map(|&u| app.mods.get(u))
        .map(crate::lists::id_of)
        .collect()
}

/// What changed since the last launch with no errors, by the mods' names.
pub fn since(app: &App) -> Option<Rc<SinceClean>> {
    app.logs
        .since_clean(app.mods.revision(), || ids_now(app), &|id| {
            crate::saves::installed_order(app, std::slice::from_ref(&id.to_string()))
                .0
                .first()
                .and_then(|&uid| app.mods.get(uid))
                .map_or_else(|| app.mods.missing_name(id), |m| m.name.clone())
        })
}

/// The Logs actions beyond reading, filtering and selecting.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::LogsUseList { launch } => use_list(app, *launch),
        Action::LogsReread => reread(app),
        Action::LogsOpenFile => {
            let path = file(app)?;
            let said = tr!("Opened {}", path.display());
            app.opening.push(crate::info::Opening::Folder(path));
            Ok(said)
        }
        Action::LogsCopyPath => {
            let path = file(app)?;
            app.clipboard = Some(path.display().to_string());
            Ok(tr("Copied the log's path").into())
        }
        Action::LogsCopyLine { line } => {
            let at = line_of(app, *line)?;
            app.clipboard = app.logs.loaded.as_ref().map(|l| l.line(at).to_string());
            Ok(tr!("Copied line {}", at + 1))
        }
        Action::LogsLineMenu { line } => {
            let at = line_of(app, *line)?;
            app.logs.select_line(at + 1)?;
            app.mod_menu.wanted = Some(crate::mod_menu::Wanted::LogLine(at));
            Ok(tr!("Opened the menu of line {}", at + 1))
        }
        Action::LogsCopySelection => {
            let at = line_of(app, None)?;
            let loaded = app.logs.loaded.as_ref().expect("selected log line");
            let count = app.logs.selection_count();
            if count <= 1 {
                app.clipboard = Some(loaded.line(at).to_owned());
                return Ok(tr!("Copied line {}", at + 1));
            }
            let mut copied = String::new();
            for (i, &line) in app.logs.selection.iter().enumerate() {
                if i > 0 {
                    copied.push('\n');
                }
                copied.push_str(loaded.line(line));
            }
            app.clipboard = Some(copied);
            Ok(tr!("Copied {} lines", count))
        }
        Action::LogsClearSelection => {
            let at = line_of(app, None)?;
            app.logs.clear_selection();
            Ok(tr!("Line {}", at + 1))
        }
        Action::LogsWrapLines { on } => {
            app.settings.prefs.logs_wrap_lines = *on;
            app.settings.changed();
            Ok(app.logs.set_wrap_lines(*on))
        }
        Action::LogsWrapTrace { on } => {
            app.settings.prefs.logs_wrap_trace = *on;
            app.settings.changed();
            Ok(app.logs.set_wrap_trace(*on))
        }
        Action::LogsFilterErrors { text } => app.logs.filter_groups(text),
        Action::LogsToggleRun { at } => app.logs.toggle_run(*at),
        Action::LogsSelectMod { at } => app.logs.select_culprit(*at),
        Action::LogsSinceList { on } => {
            app.logs.since_open = *on;
            Ok(if *on {
                tr("Listing what changed since the last clean launch").into()
            } else {
                tr("Showing only the counts since the last clean launch").into()
            })
        }
        Action::LogsListFold { on } => {
            app.logs.list_folded = *on;
            let said = if *on {
                tr("Error list hidden")
            } else {
                tr("Error list shown")
            };
            Ok(said.into())
        }
        _ => Err(tr("Not a Logs action").into()),
    }
}

/// `line` (1-based) or the selected one, as a 0-based place in the log.
fn line_of(app: &App, line: Option<usize>) -> Result<usize, String> {
    let lines = app
        .logs
        .loaded
        .as_ref()
        .ok_or_else(|| tr("No log is open"))?
        .lines();
    match line {
        Some(line) if (1..=lines).contains(&line) => Ok(line - 1),
        Some(_) => Err(tr!("The log has lines 1 to {}", lines)),
        None => app
            .logs
            .line
            .ok_or_else(|| tr("Select a line first").into()),
    }
}

/// The file of the log shown.
fn file(app: &App) -> Result<PathBuf, String> {
    let loaded = app
        .logs
        .loaded
        .as_ref()
        .ok_or_else(|| tr("No log is open"))?;
    if app.logs.record_shown().is_some() {
        return Err(tr("No log was kept for this launch").into());
    }
    loaded
        .file
        .clone()
        .ok_or_else(|| tr("The sample log is made up: it has no file").into())
}

/// Reads what's shown again: the same launch, or the same file.
fn reread(app: &mut App) -> Result<String, String> {
    if app.logs.loaded.is_none() {
        return Err(tr("No log is open").into());
    }
    match (app.logs.picked, file(app)) {
        (Some(pick), _) => app.pick_log(pick),
        (None, Ok(path)) => app.open_log(Source::File(path), None),
        (None, Err(why)) => Err(why),
    }
}

/// Makes the load order of a recorded launch (`None`: the last clean one) the list on the
/// Mods screen, as an edit that undo takes back and only Save writes.
fn use_list(app: &mut App, launch: Option<usize>) -> Result<String, String> {
    let history = &app.logs.history;
    let (time, ids) = match launch {
        Some(at) => history
            .recorded
            .get(at)
            .map(|r| (r.time, r.ids.clone()))
            .ok_or_else(|| {
                tr!(
                    "There are {} recorded launches; {} isn't one",
                    history.recorded.len(),
                    at
                )
            })?,
        None => history
            .clean
            .as_ref()
            .map(|c| (c.time, c.ids.clone()))
            .ok_or_else(|| tr("No launch without errors has been recorded"))?,
    };
    let when = crate::launches::moment(time);
    let (order, left_out) = crate::saves::installed_order(app, &ids);
    if order.is_empty() {
        return Err(tr!("None of that launch's mods is installed ({})", when));
    }
    if !left_out.is_empty() {
        let names: Vec<String> = left_out
            .iter()
            .take(3)
            .map(|id| app.mods.missing_name(id))
            .collect();
        return Err(tr_n!(
            left_out.len(),
            "Load order unchanged. {} missing mod: {}",
            "Load order unchanged. {} missing mods: {}",
            names.join(", ")
        ));
    }
    if !app.mods.replace_active(order.clone()) {
        return Ok(tr!("The load order already matches the launch of {}", when));
    }
    app.sort = None;
    app.dep_prompt = None;
    // The load order, its Save and its undo are on the Mods screen, as in RimStack.
    app.show(crate::layout::Screen::Mods);
    app.selected = order.first().copied();
    let said = tr!(
        "Load order set to the launch of {} (undo takes it back; Save writes it)",
        when
    );
    Ok(said)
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
    // The game says its version and build near the top, as a real log does.
    let _ = writeln!(
        out,
        "2026-12-07 00:00:00.000 INFO  [Verse] RimWorld 1.7.4321 rev123"
    );
    let mut written = 1;
    // A run of errors alike but for their last word, which the list folds: once, halfway.
    let mut run = lines >= 100;
    while written < lines {
        if run && written >= lines / 2 {
            run = false;
            for part in ["north", "south", "east", "west", "up"] {
                let _ = writeln!(
                    out,
                    "2026-12-07 00:00:00.000 ERROR Could not load the made-up animal graphic Things/Pawn/Muffalo_{part}"
                );
                written += 1;
            }
            continue;
        }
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
            // An error with no trace that names a mod by its package ID, as a def error does.
            13 => {
                let _ = writeln!(
                    out,
                    "{stamp} ERROR Mod {} has a def with a missing texture: Things/Item/Thing{n}",
                    made_up_id(a_mod)
                );
                written += 1;
            }
            // An error that names a mod only by its Workshop folder, in a made-up path.
            14 => {
                let _ = writeln!(
                    out,
                    "{stamp} ERROR Failed to load texture at D:/Games/Steam/steamapps/workshop/content/294100/{}/Textures/Item{n}.png: the file is damaged",
                    made_up_workshop(a_mod)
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

/// Why part of a launch comparison can't be told, so the screen says so rather than guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// No recorded launch has had a log read with no errors yet.
    NoCleanLaunch,
    /// The picked log's errors haven't been counted: it hasn't been read.
    NotRead,
    /// The picked log is a game log RimHub didn't start (from Steam, or the one before last),
    /// so its load order wasn't recorded.
    OrderNotRecorded,
}

/// What differs between the load orders of the picked launch and the last clean one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderChange {
    /// In the clean launch, gone from the picked one: by name.
    pub removed: Vec<String>,
    /// New in the picked launch since the clean one: by name.
    pub added: Vec<String>,
    pub reordered: bool,
}

impl OrderChange {
    pub fn is_none(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty() && !self.reordered
    }
}

/// The picked launch set beside the last launch with no errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    /// When the picked launch was, in seconds since 1970; `None` when unknown.
    pub time: Option<u64>,
    /// The picked log's distinct errors, or why they're unknown.
    pub errors: Result<usize, Unknown>,
    /// When the last clean launch was, or why there's none to compare with.
    pub clean_time: Result<u64, Unknown>,
    /// The picked launch is the clean one itself.
    pub is_clean: bool,
    /// What changed in the load order from the clean launch to the picked one, or why that
    /// can't be told.
    pub order: Result<OrderChange, Unknown>,
}

#[cfg(test)]
impl Comparison {
    /// More errors than the clean launch's none: `None` when either side is unknown.
    pub fn new_errors(&self) -> Option<usize> {
        self.clean_time.ok()?;
        self.errors.ok()
    }
}

/// The load order a pick was launched with, when RimHub recorded it. The newest game log is the
/// newest recorded launch's unless the game was started some other way since.
pub fn sources(g: &Group) -> Vec<&str> {
    let mut names = Vec::new();
    for line in &g.trace {
        if let Some(name) = line
            .trim()
            .strip_prefix("[Source:")
            .and_then(|s| s.strip_suffix(']'))
            .map(str::trim)
            && !name.is_empty()
            && name.len() <= 160
            && !name.contains(['/', '\\'])
            && !names.contains(&name)
        {
            names.push(name);
            if names.len() == 12 {
                break;
            }
        }
    }
    names
}

pub(crate) fn order_of(history: &History, pick: Pick) -> Option<&[String]> {
    let at = match pick {
        Pick::Last if !history.outside => 0,
        Pick::Last | Pick::Previous => return None,
        Pick::Recorded(at) => at,
    };
    history.recorded.get(at).map(|r| r.ids.as_slice())
}

/// Only link package IDs actually present in the selected error's evidence.
pub fn added_evidence<'a>(logs: &Logs, g: &'a Group) -> Option<&'a str> {
    use rimstack_core::rimworld::id::fold;
    let clean = logs.history.clean.as_ref()?;
    let current = order_of(&logs.history, logs.picked?)?;
    g.ids
        .iter()
        .find(|id| {
            let id = fold(id);
            !id.is_empty()
                && current.iter().any(|m| m.eq_ignore_ascii_case(&id))
                && !clean.ids.iter().any(|m| m.eq_ignore_ascii_case(&id))
        })
        .map(String::as_str)
}

/// Compares the launch `pick` shows with the last clean one, naming mods with `name_of`.
pub fn compare_launch(
    history: &History,
    pick: Pick,
    name_of: &dyn Fn(&str) -> String,
) -> Comparison {
    let errors = history.errors(pick).ok_or(Unknown::NotRead);
    let order = order_of(history, pick);
    let Some(clean) = history.clean.as_ref() else {
        return Comparison {
            time: history.time(pick),
            errors,
            clean_time: Err(Unknown::NoCleanLaunch),
            is_clean: false,
            order: Err(Unknown::NoCleanLaunch),
        };
    };
    let is_clean = order.is_some()
        && match pick {
            Pick::Recorded(at) => history
                .recorded
                .get(at)
                .is_some_and(|r| r.time == clean.time),
            _ => history
                .recorded
                .first()
                .is_some_and(|r| r.time == clean.time),
        };
    let order = order.ok_or(Unknown::OrderNotRecorded).map(|ids| {
        let difference = rimstack_core::rimworld::saves::compare(&clean.ids, ids);
        let named = |of: &[String], places: &[usize]| -> Vec<String> {
            places.iter().map(|&i| name_of(&of[i])).collect()
        };
        OrderChange {
            removed: named(&clean.ids, &difference.missing),
            added: named(ids, &difference.added),
            reordered: difference.reordered,
        }
    });
    Comparison {
        time: history.time(pick),
        errors,
        clean_time: Ok(clean.time),
        is_clean,
        order,
    }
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
                active: Vec::new(),
            },
            names().into_iter().map(Owner::made_up).collect(),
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
    fn comparing_logs_counts_headers_once_and_tracks_source_groups() {
        let mut logs = Logs::default();
        logs.landed(loaded(3000), None);
        logs.pin(true).unwrap();
        logs.landed(loaded(3000), None);
        let delta = logs.baseline.as_ref().unwrap().delta.as_ref().unwrap();
        assert_eq!((delta.added.len(), delta.gone), (0, 0));
        assert!(delta.shared > 0);
        let mut next = loaded(3000);
        next.groups[0].head = "A different problem".into();
        next.signatures = signatures(&next.groups);
        logs.landed(next, None);
        let delta = logs.baseline.as_ref().unwrap().delta.as_ref().unwrap();
        assert_eq!(delta.added, [0]);
        assert_eq!(delta.gone, 1);
        logs.pin(false).unwrap();
        assert!(logs.baseline.is_none());
    }

    #[test]
    fn selecting_a_group_keeps_raw_search() {
        let mut logs = Logs::default();
        logs.open(
            Source::Sample {
                lines: 3_000,
                mods: names(),
                active: Vec::new(),
            },
            names().into_iter().map(Owner::made_up).collect(),
            None,
        )
        .unwrap();
        logs.filter_by("INFO", None);
        let first = logs.loaded.as_ref().unwrap().groups[0].line;
        assert!(!logs.is_shown(first));
        logs.select_group(0).unwrap();
        assert_eq!(logs.filter.text, "INFO");
        assert!(!logs.is_shown(first));
        assert!(logs.select_group(10_000).is_err());
    }

    #[test]
    fn a_missing_file_is_refused_in_words() {
        let dir = std::env::temp_dir().join(format!("rimhub-nolog-{}", std::process::id()));
        let err = Loaded::read(Source::File(dir.join("Player.log")), Vec::new())
            .err()
            .unwrap();
        assert!(err.contains("no log"), "{err}");
    }

    #[test]
    fn a_title_is_the_first_line_before_a_short_colon() {
        assert_eq!(
            title_and_detail(
                "Tried loading mod with the same packageId multiple times: Ann.Lib. Ignoring the duplicates."
            ),
            (
                "Tried loading mod with the same packageId multiple times",
                "Ann.Lib. Ignoring the duplicates."
            )
        );
        assert_eq!(title_and_detail("XML error"), ("XML error", ""));
        assert_eq!(
            title_and_detail("Failed to load D:/Mods/a.png: damaged"),
            ("Failed to load D:/Mods/a.png", "damaged")
        );
        assert_eq!(title_and_detail(": none"), (": none", ""));
        let long = format!("{}: tail", "x".repeat(91));
        assert_eq!(title_and_detail(&long), (long.as_str(), ""));
    }

    #[test]
    fn the_version_is_read_and_an_error_naming_a_workshop_folder_points_at_its_mod() {
        let log = loaded(20_000);
        assert_eq!(log.version.as_deref(), Some("1.7.4321 rev123"));
        let path = log
            .groups
            .iter()
            .find(|g| g.head.contains("/294100/"))
            .expect("the sample has a path error");
        assert_eq!(path.mods.len(), 1, "{path:?}");
        let owner = &path.mods[0];
        assert!(path.head.contains(&made_up_workshop(owner)), "{path:?}");
        assert_eq!(path.ids, [made_up_id(owner)]);
        assert!(
            log.culprits
                .iter()
                .any(|c| c.name.as_ref() == Some(owner) && c.times >= path.count),
            "counted against it in the Mods view too"
        );
        assert!(log.history.as_ref().is_some_and(|h| h.len() > 2));
    }

    #[test]
    fn a_report_holds_the_title_count_game_mods_message_and_trace() {
        let group = Group {
            head: "Exception ticking Ann.Roads: System.NullReferenceException: Object reference not set".into(),
            count: 3,
            line: 41,
            trace: vec![
                "  at Ann.Roads.Tick () [0x0001] in <1f>:0".into(),
                "  at Verse.TickManager.DoSingleTick () [0x0002] in <1f>:0".into(),
            ],
            mods: vec!["Better Roads".into(), "Hats Galore".into()],
            ids: vec!["ann.roads".into(), String::new()],
        };
        let text = report(&group, Some("1.7.4321 rev123"), "1.6");
        assert_eq!(
            text,
            "Exception ticking Ann.Roads\n\
             Logged 3 times, first at line 42 of the log.\n\
             RimWorld 1.7.4321 rev123\n\
             Likely mod: Better Roads (ann.roads)\n\
             Also in: Hats Galore\n\
             \n\
             Logged:\n\
             Exception ticking Ann.Roads: System.NullReferenceException: Object reference not set\n\
             \n\
             Stack trace:\n  at Ann.Roads.Tick () [0x0001] in <1f>:0\n  at Verse.TickManager.DoSingleTick () [0x0002] in <1f>:0\n"
        );
        let bare = Group {
            trace: Vec::new(),
            mods: Vec::new(),
            ids: Vec::new(),
            count: 1,
            ..group
        };
        let text = report(&bare, None, "1.6");
        assert!(text.contains("Logged 1 time,"), "{text}");
        assert!(text.contains("RimWorld 1.6\n"), "{text}");
        assert!(!text.contains("Stack trace") && !text.contains("Likely mod"));
    }

    #[test]
    fn long_lines_are_cut_with_an_ellipsis() {
        assert_eq!(cut("abcdef", 3), "abc…");
        assert_eq!(cut("abc", 3), "abc");
    }
    fn ids() -> Vec<String> {
        (0..6).map(|n| format!("madeup.mod{n}")).collect()
    }

    #[test]
    fn changed_mod_evidence_requires_a_recorded_order_and_matching_package() {
        let mut logs = Logs {
            history: History::sample(&ids()),
            picked: Some(Pick::Recorded(0)),
            ..Default::default()
        };
        let mut group = Group {
            head: String::new(),
            count: 1,
            line: 0,
            trace: vec![],
            mods: vec![],
            ids: vec!["MADEUP.mod4".into()],
        };
        assert_eq!(added_evidence(&logs, &group), Some("MADEUP.mod4"));
        group.ids = vec!["madeup.mod0".into()];
        assert_eq!(added_evidence(&logs, &group), None);
        group.ids = vec!["madeup.mod4".into()];
        logs.picked = Some(Pick::Previous);
        assert_eq!(added_evidence(&logs, &group), None);
    }

    fn named(id: &str) -> String {
        format!("<{id}>")
    }

    #[test]
    fn the_clean_launch_compares_with_itself_as_unchanged() {
        let history = History::sample(&ids());
        let it = compare_launch(&history, Pick::Recorded(2), &named);
        assert!(it.is_clean);
        assert_eq!(it.errors, Ok(0));
        assert_eq!(it.clean_time, Ok(history.recorded[2].time));
        assert!(it.order.unwrap().is_none());
        assert_eq!(it.time, Some(history.recorded[2].time));
    }

    #[test]
    fn a_later_launch_names_what_changed_since_the_clean_one() {
        let history = History::sample(&ids());
        let it = compare_launch(&history, Pick::Recorded(0), &named);
        assert!(!it.is_clean);
        assert_eq!(it.errors, Ok(12));
        assert_eq!(it.new_errors(), Some(12));
        let order = it.order.unwrap();
        assert_eq!(order.removed, vec!["<madeup.retired0>".to_string()]);
        assert_eq!(
            order.added,
            vec!["<madeup.mod4>".to_string(), "<madeup.mod5>".into()]
        );
        assert!(order.reordered);
    }

    #[test]
    fn an_unread_launch_says_its_errors_are_unknown_but_still_compares_its_order() {
        let history = History::sample(&ids());
        let it = compare_launch(&history, Pick::Recorded(1), &named);
        assert_eq!(it.errors, Err(Unknown::NotRead));
        assert_eq!(it.new_errors(), None);
        assert!(
            !it.is_clean,
            "same order as the clean launch, but a different launch"
        );
        assert!(it.order.unwrap().is_none());
    }

    #[test]
    fn game_logs_started_elsewhere_have_no_recorded_order() {
        let mut history = History::sample(&ids());
        for pick in [Pick::Last, Pick::Previous] {
            let it = compare_launch(&history, pick, &named);
            assert_eq!(it.order, Err(Unknown::OrderNotRecorded), "{pick:?}");
            assert_eq!(it.errors, Err(Unknown::NotRead));
            assert!(!it.is_clean);
        }
        // Started from RimHub: the newest log is the newest recorded launch's.
        history.outside = false;
        history.read_as(Pick::Last, 3);
        let it = compare_launch(&history, Pick::Last, &named);
        assert_eq!(it.errors, Ok(3));
        assert_eq!(it.order.unwrap().added.len(), 2);
        let it = compare_launch(&history, Pick::Previous, &named);
        assert_eq!(it.order, Err(Unknown::OrderNotRecorded));
    }

    #[test]
    fn with_no_clean_launch_nothing_is_compared() {
        let mut history = History::sample(&ids());
        history.clean = None;
        let it = compare_launch(&history, Pick::Recorded(0), &named);
        assert_eq!(it.clean_time, Err(Unknown::NoCleanLaunch));
        assert_eq!(it.order, Err(Unknown::NoCleanLaunch));
        assert_eq!(it.errors, Ok(12));
        assert_eq!(it.new_errors(), None);
        assert!(!it.is_clean);
        let empty = compare_launch(&History::default(), Pick::Last, &named);
        assert_eq!(empty.time, None);
        assert_eq!(empty.errors, Err(Unknown::NotRead));
    }
}
