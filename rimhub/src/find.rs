//! The Find in files screen's state: a word or pattern looked for in the text of mods' files,
//! the matches grouped by mod and file with the lines around them, and a preview of the file a
//! match is in. The search is `rimstack-core`'s (`mods::find`), as RimStack's Search screen runs it.
//!
//! Searching reads every file of hundreds of mods, so it never runs on the window's thread: a
//! search is one thread (core fans it out over rayon) that sends batches of files with matches as
//! it finds them and wakes the window; `poll` lands them, so results stream in while it runs, and
//! Stop sets the flag every file checks. Headless runs (no waker) search in place, so tests and
//! `--snap` stay synchronous, as saves and logs do.
//!
//! Made-up mods have no folders, so they get made-up files, generated per mod from its name and
//! searched in memory with the same `Pattern`; nothing touches the disk for them.
//!
//! **Recent searches** are kept as RimStack keeps them (`kept::searches`: the last ten, newest
//! first, each with its options) in `searches.json` in `<data>/RimHub` (`brand::FOLDER`). Until
//! RimHub has its own, RimStack's `<data>/RimStack/searches.json` is read, never written. Only a
//! real window with an installed game keeps them; headless runs and made-up mods keep them for the
//! run only. "Show these mods" hands the mods with matches to the Mods screen's `in:search`
//! filter, RimStack's word for it.

use crate::language::tr;
use crate::{tr, tr_n};
use rimstack_core::base::translate::named;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use rimstack_core::base::pattern::{Pattern, Switches};
use rimstack_core::kept::searches::{Search, Searches};
use rimstack_core::mods::find::{
    Batch, FileHits, FileLists, FileTypes, FolderSettings, Hit, Line, Offer, Progress, Summary,
    Target, lines_of, preview, suggest,
};
use rune::TextEdit;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::Side;

/// Hits kept; a hit holds up to seven lines of about 300 characters, so this bounds the results
/// to some tens of megabytes. Files with hits past it are still counted.
pub const MOST_HITS: usize = 20_000;
/// Lines of context core keeps either side of a match; the made-up search keeps as many.
const CONTEXT: usize = 3;
/// Lines either side of a match the preview shows.
const PREVIEW_AROUND: usize = 40;

/// Which mods' files a search reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    #[default]
    Active,
    Inactive,
    Installed,
    Selected,
    Local,
    Workshop,
    /// The game's `Config/Mod_<folder>_<Class>.xml` files: what each mod's settings hold.
    Settings,
}

impl Place {
    pub const ALL: [Place; 7] = [
        Place::Active,
        Place::Inactive,
        Place::Installed,
        Place::Selected,
        Place::Local,
        Place::Workshop,
        Place::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Place::Active => named("Active mods"),
            Place::Inactive => named("Inactive mods"),
            Place::Installed => named("All installed mods"),
            Place::Selected => named("The selected mod"),
            Place::Local => named("Local mods"),
            Place::Workshop => named("Workshop mods"),
            Place::Settings => named("Mod settings"),
        }
    }

    /// The place a kept search names, by RimStack's id (the same as `key`).
    pub fn of(key: &str) -> Option<Place> {
        Place::ALL.into_iter().find(|place| place.key() == key)
    }

    pub fn key(self) -> &'static str {
        match self {
            Place::Active => "active",
            Place::Inactive => "inactive",
            Place::Installed => "installed",
            Place::Selected => "selected",
            Place::Local => "local",
            Place::Workshop => "workshop",
            Place::Settings => "settings",
        }
    }
}

/// An on/off option: how the text matches, and which folders are left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    Case,
    Word,
    Regex,
    Languages,
    Source,
    Textures,
    Git,
}

impl Switch {
    pub const MATCH: [Switch; 3] = [Switch::Case, Switch::Word, Switch::Regex];
    pub const LEAVE_OUT: [Switch; 4] = [
        Switch::Languages,
        Switch::Source,
        Switch::Textures,
        Switch::Git,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Switch::Case => named("Match case"),
            Switch::Word => named("Whole word"),
            Switch::Regex => named("Regular expression"),
            Switch::Languages => named("Languages"),
            Switch::Source => named("Source"),
            Switch::Textures => named("Textures"),
            Switch::Git => ".git",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Switch::Case => "case",
            Switch::Word => "word",
            Switch::Regex => "regex",
            Switch::Languages => "languages",
            Switch::Source => "source",
            Switch::Textures => "textures",
            Switch::Git => "git",
        }
    }
}

/// What a search asks, less its text and file types (kept in their boxes).
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub switches: Switches,
    pub place: Place,
    /// Which folders are left out; its `types` is unused (the types box says them).
    pub folders: FolderSettings,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            switches: Switches::default(),
            place: Place::Active,
            folders: FolderSettings::default(),
        }
    }
}

impl Options {
    pub fn is_on(&self, switch: Switch) -> bool {
        let (s, f) = (&self.switches, &self.folders);
        match switch {
            Switch::Case => s.case,
            Switch::Word => s.whole_word,
            Switch::Regex => s.regex,
            Switch::Languages => f.languages,
            Switch::Source => f.source,
            Switch::Textures => f.textures,
            Switch::Git => f.git,
        }
    }

    fn set(&mut self, switch: Switch, on: bool) {
        let (s, f) = (&mut self.switches, &mut self.folders);
        *match switch {
            Switch::Case => &mut s.case,
            Switch::Word => &mut s.whole_word,
            Switch::Regex => &mut s.regex,
            Switch::Languages => &mut f.languages,
            Switch::Source => &mut f.source,
            Switch::Textures => &mut f.textures,
            Switch::Git => &mut f.git,
        } = on;
    }
}

// ---------------------------------------------------------------------------------------------
// Results: mods, their files, and each file's lines, as rows.

const NONE: u32 = u32::MAX;

/// A row of the results: a mod's heading, a file's, or a line of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowRef {
    group: u32,
    file: u32,
    line: u32,
}

impl RowRef {
    fn of_mod(group: usize) -> Self {
        RowRef {
            group: group as u32,
            file: NONE,
            line: NONE,
        }
    }

    fn of_file(group: usize, file: usize) -> Self {
        RowRef {
            file: file as u32,
            ..Self::of_mod(group)
        }
    }

    fn of_line(group: usize, file: usize, line: u32) -> Self {
        RowRef {
            line,
            ..Self::of_file(group, file)
        }
    }

    pub fn is_mod(self) -> bool {
        self.file == NONE
    }

    pub fn is_file(self) -> bool {
        self.file != NONE && self.line == NONE
    }

    fn same_file(self, other: Self) -> bool {
        self.group == other.group && self.file == other.file
    }
}

struct FileGroup {
    path: PathBuf,
    shown: String,
    hits: Vec<Hit>,
    visible: Vec<u32>,
    lines: Vec<Line>,
    collapsed: bool,
}

impl FileGroup {
    fn refilter(&mut self, group_name: &str, filter: &str) {
        let everything = filter.is_empty()
            || group_name.contains(filter)
            || self.shown.to_lowercase().contains(filter);
        self.visible = (0..self.hits.len() as u32)
            .filter(|&at| everything || self.hits[at as usize].text.to_lowercase().contains(filter))
            .collect();
        self.lines = lines_of(self.visible.iter().map(|&at| &self.hits[at as usize]));
    }

    fn rows(&self) -> usize {
        match (self.visible.is_empty(), self.collapsed) {
            (true, _) => 0,
            (false, true) => 1,
            (false, false) => 1 + self.lines.len(),
        }
    }
}

struct Group {
    uid: Option<u32>,
    name: String,
    lower: String,
    files: Vec<FileGroup>,
    collapsed: bool,
    hidden: bool,
    rows: usize,
    matches: usize,
    shown_files: usize,
}

impl Group {
    fn recount(&mut self) {
        self.matches = self.files.iter().map(|f| f.visible.len()).sum();
        self.shown_files = self.files.iter().filter(|f| !f.visible.is_empty()).count();
        self.rows = match (self.shown_files, self.collapsed) {
            (0, _) => 0,
            _ if self.hidden => 0,
            (_, true) => 1,
            _ => 1 + self.files.iter().map(FileGroup::rows).sum::<usize>(),
        };
    }
}

/// What a row shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Mod {
        name: String,
        matches: usize,
        files: usize,
        collapsed: bool,
    },
    File {
        path: String,
        matches: usize,
        collapsed: bool,
    },
    /// A gap's `number` is that of the line after it.
    Line {
        number: usize,
        matched: bool,
        gap: bool,
        text: String,
        marks: Vec<Range<usize>>,
    },
}

/// A mod with matches, for the list that narrows the results to one.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FoundMod {
    pub at: usize,
    pub name: String,
    pub matches: usize,
    pub chosen: bool,
}

/// Where a file or line row points.
#[derive(Clone, Debug, PartialEq)]
pub struct Located {
    pub uid: Option<u32>,
    pub name: String,
    pub file: PathBuf,
    pub shown: String,
    pub line: usize,
    pub text: String,
}

/// Every match found, grouped, with a filter and a mod picked over them. The logic is RimStack's
/// (`workspace/find/results.rs`), keyed by RimHub's `uid`.
#[derive(Default)]
pub struct Results {
    groups: Vec<Group>,
    by_key: HashMap<Option<u32>, usize>,
    filter: String,
    stored: usize,
    capped: bool,
    files_found: usize,
    picked: Option<usize>,
}

impl Results {
    pub fn capped(&self) -> bool {
        self.capped
    }

    pub fn files_found(&self) -> usize {
        self.files_found
    }

    pub fn mods_found(&self) -> usize {
        self.groups.len()
    }

    pub fn matches_shown(&self) -> usize {
        self.groups.iter().map(|g| g.matches).sum()
    }

    pub fn picked(&self) -> Option<usize> {
        self.picked
    }

    fn add(
        &mut self,
        mut found: FileHits<Option<u32>>,
        shown: String,
        name: impl FnOnce() -> String,
    ) {
        self.files_found += 1;
        let room = MOST_HITS.saturating_sub(self.stored);
        if found.hits.len() > room {
            found.hits.truncate(room);
            self.capped = true;
        }
        self.capped |= found.unkept > 0;
        if found.hits.is_empty() {
            return;
        }
        self.stored += found.hits.len();
        let at = match self.by_key.get(&found.key) {
            Some(&at) => at,
            None => {
                let name = name();
                let hidden = self.picked.is_some_and(|p| p != self.groups.len());
                self.groups.push(Group {
                    uid: found.key,
                    lower: name.to_lowercase(),
                    name,
                    files: Vec::new(),
                    collapsed: false,
                    hidden,
                    rows: 0,
                    matches: 0,
                    shown_files: 0,
                });
                self.by_key.insert(found.key, self.groups.len() - 1);
                self.groups.len() - 1
            }
        };
        let group = &mut self.groups[at];
        let mut file = FileGroup {
            path: found.file,
            shown,
            hits: found.hits,
            visible: Vec::new(),
            lines: Vec::new(),
            collapsed: false,
        };
        file.refilter(&group.lower, &self.filter);
        group.files.push(file);
        group.recount();
    }

    /// Every row shown, in order.
    pub fn refs(&self) -> Vec<RowRef> {
        let mut rows = Vec::new();
        for (g, group) in self.groups.iter().enumerate() {
            if group.rows == 0 {
                continue;
            }
            rows.push(RowRef::of_mod(g));
            if group.collapsed {
                continue;
            }
            for (f, file) in group.files.iter().enumerate() {
                if file.visible.is_empty() {
                    continue;
                }
                rows.push(RowRef::of_file(g, f));
                if !file.collapsed {
                    rows.extend((0..file.lines.len() as u32).map(|l| RowRef::of_line(g, f, l)));
                }
            }
        }
        rows
    }

    fn set_filter(&mut self, text: &str) {
        self.filter = text.trim().to_lowercase();
        for group in &mut self.groups {
            for file in &mut group.files {
                file.refilter(&group.lower, &self.filter);
            }
            group.recount();
        }
    }

    fn set_pick(&mut self, group: Option<usize>) {
        self.picked = group.filter(|&at| at < self.groups.len());
        for (at, one) in self.groups.iter_mut().enumerate() {
            one.hidden = self.picked.is_some_and(|p| p != at);
            one.recount();
        }
    }

    /// The mods with matches the filter lets through, in the order they were found.
    pub fn found_mods(&self) -> Vec<FoundMod> {
        (self.groups.iter().enumerate())
            .filter(|(_, g)| g.matches > 0)
            .map(|(at, g)| FoundMod {
                at,
                name: g.name.clone(),
                matches: g.matches,
                chosen: self.picked == Some(at),
            })
            .collect()
    }

    /// Every installed mod with matches (the filter and pick aside), as RimStack's `in:search` keeps.
    pub fn uids(&self) -> HashSet<u32> {
        self.groups.iter().filter_map(|g| g.uid).collect()
    }

    /// The group named `name` (case-blind), for an action naming a mod.
    fn group_named(&self, name: &str) -> Option<usize> {
        let name = name.trim().to_lowercase();
        self.groups.iter().position(|g| g.lower == name)
    }

    fn toggle(&mut self, at: RowRef) -> bool {
        let Some(group) = self.groups.get_mut(at.group as usize) else {
            return false;
        };
        if at.is_mod() {
            group.collapsed = !group.collapsed;
        } else if at.is_file() {
            let Some(file) = group.files.get_mut(at.file as usize) else {
                return false;
            };
            file.collapsed = !file.collapsed;
        } else {
            return false;
        }
        group.recount();
        true
    }

    pub fn is_folded(&self, at: RowRef) -> bool {
        self.groups
            .get(at.group as usize)
            .and_then(|g| g.files.get(at.file as usize))
            .is_some_and(|f| f.collapsed)
    }

    pub fn shown(&self, at: RowRef) -> Option<Shown> {
        let group = self.groups.get(at.group as usize)?;
        if at.is_mod() {
            return Some(Shown::Mod {
                name: group.name.clone(),
                matches: group.matches,
                files: group.shown_files,
                collapsed: group.collapsed,
            });
        }
        let file = group.files.get(at.file as usize)?;
        if at.is_file() {
            return Some(Shown::File {
                path: file.shown.clone(),
                matches: file.visible.len(),
                collapsed: file.collapsed,
            });
        }
        let line = file.lines.get(at.line as usize)?;
        Some(Shown::Line {
            number: line.number,
            matched: line.is_match(),
            gap: line.gap,
            text: line.text.clone(),
            marks: line.marks.clone(),
        })
    }

    /// A file row points at its first match; a line row at its line. A mod's heading and a gap
    /// point nowhere.
    pub fn locate(&self, at: RowRef) -> Option<Located> {
        let group = self.groups.get(at.group as usize)?;
        let file = group.files.get(at.file as usize)?;
        let line = match at.is_file() {
            true => file.lines.iter().find(|l| l.is_match())?,
            false => file.lines.get(at.line as usize).filter(|l| !l.gap)?,
        };
        Some(Located {
            uid: group.uid,
            name: group.name.clone(),
            file: file.path.clone(),
            shown: file.shown.clone(),
            line: line.number,
            text: line.text.clone(),
        })
    }

    fn selectable(&self, at: RowRef) -> bool {
        !at.is_mod() && !matches!(self.shown(at), Some(Shown::Line { gap: true, .. }))
    }

    /// The row `by` file or line rows from `from` in `rows`, none past the ends; with no `from`,
    /// the first or the last.
    fn step(&self, rows: &[RowRef], from: Option<usize>, by: isize) -> Option<usize> {
        let down = by > 0;
        let mut at = from.map_or(if down { -1 } else { rows.len() as isize }, |a| a as isize);
        let mut left = by.unsigned_abs();
        let mut found = None;
        while left > 0 {
            at += if down { 1 } else { -1 };
            let Some(row) = usize::try_from(at).ok().and_then(|a| rows.get(a)) else {
                break;
            };
            if self.selectable(*row) {
                found = Some(at as usize);
                left -= 1;
            }
        }
        found
    }
}

// ---------------------------------------------------------------------------------------------
// Where a search reads: the disk, or made-up files.

/// What a search reads.
pub enum Corpus {
    /// Installed mods' folders (and the game's settings folder), through core's search.
    Disk(Vec<Target<Option<u32>>>),
    /// Made-up mods, by `uid` and name; with `settings`, made-up settings files instead.
    MadeUp {
        mods: Vec<(u32, String)>,
        settings: bool,
    },
}

/// A made-up mod's files: `(path inside the mod, text)`. The same mod always gives the same.
pub fn made_up_files(uid: u32, name: &str) -> Vec<(String, String)> {
    let slug: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let id = slug.to_ascii_lowercase();
    let metals = ["Steel", "Plasteel", "Uranium", "Silver", "Gold", "Jade"];
    let metal = metals[uid as usize % metals.len()];
    let other = metals[(uid as usize / 3 + 1) % metals.len()];
    let work = 800 + (uid % 40) * 50;
    let mut files = vec![
        (
            "About/About.xml".to_string(),
            format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<ModMetaData>
  <name>{name}</name>
  <author>Made-up author</author>
  <packageId>madeup.{id}</packageId>
  <supportedVersions>
    <li>1.5</li>
    <li>1.6</li>
  </supportedVersions>
  <description>{name} is made up for RimHub's demo: none of it exists.</description>
</ModMetaData>
"#
            ),
        ),
        (
            format!("Defs/ThingDefs/{slug}_Things.xml"),
            format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<Defs>
  <ThingDef ParentName="BuildingBase">
    <defName>{slug}_Workbench</defName>
    <label>{name} workbench</label>
    <description>A bench to make the things {name} adds.</description>
    <thingClass>Building_WorkTable</thingClass>
    <graphicData>
      <texPath>Things/Building/{slug}/Workbench</texPath>
      <graphicClass>Graphic_Multi</graphicClass>
    </graphicData>
    <costList>
      <{metal}>{cost}</{metal}>
      <ComponentIndustrial>2</ComponentIndustrial>
    </costList>
    <statBases>
      <WorkToBuild>{work}</WorkToBuild>
      <MaxHitPoints>180</MaxHitPoints>
    </statBases>
  </ThingDef>
  <ThingDef ParentName="ResourceBase">
    <defName>{slug}_Ingot</defName>
    <label>{name} ingot</label>
    <stuffProps>
      <categories>
        <li>Metallic</li>
      </categories>
    </stuffProps>
    <costList>
      <{other}>{cost2}</{other}>
    </costList>
  </ThingDef>
</Defs>
"#,
                cost = 50 + uid % 150,
                cost2 = 5 + uid % 20,
            ),
        ),
        (
            format!("Languages/English/Keyed/{slug}.xml"),
            format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<LanguageData>
  <{slug}_Ready>{name} is ready.</{slug}_Ready>
  <{slug}_NeedsSteel>Needs more Steel to finish.</{slug}_NeedsSteel>
</LanguageData>
"#
            ),
        ),
    ];
    if uid.is_multiple_of(3) {
        files.push((
            format!("Patches/{slug}.xml"),
            format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<Patch>
  <Operation Class="PatchOperationReplace">
    <xpath>Defs/ThingDef[defName="Steel"]/statBases/MarketValue</xpath>
    <value>
      <MarketValue>{value}</MarketValue>
    </value>
  </Operation>
</Patch>
"#,
                value = 1.5 + f64::from(uid % 10) / 10.0
            ),
        ));
    }
    if uid.is_multiple_of(4) {
        files.push((
            format!("Source/{slug}/{slug}Mod.cs"),
            format!(
                r#"using Verse;

namespace {slug}
{{
    public class {slug}Mod : Mod
    {{
        public {slug}Mod(ModContentPack content) : base(content)
        {{
            Log.Message("{name} loaded: Steel costs patched");
        }}
    }}
}}
"#
            ),
        ));
    }
    files
}

/// A made-up mod's settings file name and text, as the game writes them under `Config`.
fn made_up_settings(name: &str) -> (String, String) {
    let slug: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    (
        format!("Mod_{slug}_{slug}Settings.xml"),
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<SettingsBlock>
  <ModSettings Class="{slug}.{slug}Settings">
    <steelCostFactor>1.25</steelCostFactor>
    <showLetters>True</showLetters>
  </ModSettings>
</SettingsBlock>
"#
        ),
    )
}

/// The made-up file at `shown` of mod `uid`, as made-up searches list it.
fn made_up_text(uid: u32, name: &str, shown: &str, settings: bool) -> Option<String> {
    if settings {
        let (file, text) = made_up_settings(name);
        return (file == shown).then_some(text);
    }
    made_up_files(uid, name)
        .into_iter()
        .find(|(path, _)| path == shown)
        .map(|(_, text)| text)
}

/// Whether a made-up file is in a folder the options leave out, or isn't of a type asked for.
fn made_up_takes(path: &str, settings: &FolderSettings) -> bool {
    let first = path.split('/').next().unwrap_or("");
    let left = (settings.languages && first == "Languages")
        || (settings.source && first == "Source")
        || (settings.textures && first == "Textures");
    !left && settings.types.takes(Path::new(path))
}

/// `text`'s matches as core makes them (the line, three either side, the bytes marked), taking
/// from `room` and counting those past it.
fn hits_in(text: &str, pattern: &Pattern, room: &mut usize) -> (Vec<Hit>, usize) {
    let mut found = pattern.find_in(text).peekable();
    if found.peek().is_none() {
        return (Vec::new(), 0);
    }
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let lines = starts.len() - usize::from(text.ends_with('\n'));
    let line_text = |index: usize| {
        let end = starts.get(index + 1).map_or(text.len(), |&next| next - 1);
        text[starts[index]..end].trim_end_matches('\r').to_string()
    };
    let (mut hits, mut matches) = (Vec::new(), 0);
    for range in found {
        matches += 1;
        if *room == 0 {
            continue;
        }
        *room -= 1;
        let index = starts.partition_point(|&s| s <= range.start) - 1;
        let line = line_text(index);
        let from = range.start - starts[index];
        let to = (range.end - starts[index]).min(line.len());
        hits.push(Hit {
            line: index + 1,
            before: (index.saturating_sub(CONTEXT)..index)
                .map(line_text)
                .collect(),
            text: line,
            marked: from..to,
            after: (index + 1..(index + 1 + CONTEXT).min(lines))
                .map(line_text)
                .collect(),
        });
    }
    (hits, matches)
}

/// Runs a search to its end or until `cancel` is set, handing each batch of files with matches
/// to `on_batch` as found. Blocks: call it off the window's thread.
pub fn search(
    corpus: &Corpus,
    pattern: &Pattern,
    settings: &FolderSettings,
    lists: &FileLists,
    cancel: &AtomicBool,
    on_batch: impl Fn(Batch<Option<u32>>) + Sync,
) -> Summary {
    let (mods, as_settings) = match corpus {
        Corpus::Disk(targets) => {
            return rimstack_core::mods::find::search(
                targets, pattern, settings, lists, cancel, MOST_HITS, on_batch,
            );
        }
        Corpus::MadeUp { mods, settings } => (mods, *settings),
    };
    let mut summary = Summary {
        targets: mods.len(),
        ..Summary::default()
    };
    let mut room = MOST_HITS;
    for (done, (uid, name)) in mods.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        let files = match as_settings {
            true => vec![made_up_settings(name)],
            false => made_up_files(*uid, name),
        };
        let mut found = Vec::new();
        for (path, text) in files {
            if !as_settings && !made_up_takes(&path, settings) {
                continue;
            }
            summary.files += 1;
            let (hits, matches) = hits_in(&text, pattern, &mut room);
            summary.matches += matches;
            if matches > 0 {
                found.push(FileHits {
                    key: Some(*uid),
                    unkept: matches - hits.len(),
                    file: PathBuf::from(path),
                    hits,
                });
            }
        }
        if !found.is_empty() {
            on_batch(Batch {
                found,
                progress: Progress {
                    done: done + 1,
                    total: mods.len(),
                },
            });
        }
    }
    summary
}

/// The mod a settings file `Mod_<folder>_<Class>.xml` belongs to: the longest folder name that
/// starts what follows `Mod_` (RimStack's rule).
fn mod_of_settings(name: &str, folders: &HashMap<String, u32>) -> Option<u32> {
    let lower = name.to_lowercase();
    let rest = lower.strip_prefix("mod_")?.strip_suffix(".xml")?;
    rest.match_indices('_')
        .map(|(at, _)| at)
        .rev()
        .find_map(|end| folders.get(&rest[..end]))
        .copied()
}

/// The mods `place` names, by `uid`, in list order.
fn uids_of(s: &App, place: Place) -> Result<Vec<u32>, String> {
    let all = || {
        Side::ALL
            .into_iter()
            .flat_map(|side| s.mods.list(side).iter().copied())
    };
    let flagged = |want: fn(&rimstack_core::mods::list::Mod) -> bool| {
        all()
            .filter(|&u| s.mods.get(u).is_some_and(want))
            .collect::<Vec<_>>()
    };
    Ok(match place {
        Place::Active | Place::Settings => s.mods.list(Side::Active).to_vec(),
        Place::Inactive => s.mods.list(Side::Inactive).to_vec(),
        Place::Installed => all().collect(),
        Place::Selected => vec![
            s.selected
                .ok_or_else(|| tr("Select a mod first, or look in more places"))?,
        ],
        Place::Local => flagged(|m| m.local),
        Place::Workshop => flagged(|m| m.workshop),
    })
}

/// What a search of `place` reads, and each searched mod's folder (to show paths inside it).
fn corpus(s: &App, place: Place) -> Result<(Corpus, HashMap<u32, PathBuf>), String> {
    let uids = uids_of(s, place)?;
    let Some(game) = &s.game else {
        let mods: Vec<(u32, String)> = uids
            .into_iter()
            .filter(|u| place != Place::Settings || u.is_multiple_of(7))
            .filter_map(|u| Some((u, s.mods.get(u)?.name.clone())))
            .collect();
        let settings = place == Place::Settings;
        return Ok((Corpus::MadeUp { mods, settings }, HashMap::new()));
    };
    let library = &game.library;
    let installed = |u: u32| {
        let m = s.mods.get(u)?;
        library.get(m.installed?)
    };
    if place == Place::Settings {
        let folders: HashMap<String, u32> = Side::ALL
            .into_iter()
            .flat_map(|side| s.mods.list(side).iter().copied())
            .filter_map(|u| Some((installed(u)?.folder.to_lowercase(), u)))
            .collect();
        let config = game
            .config
            .parent()
            .ok_or_else(|| tr("The game's settings folder was not found"))?
            .to_path_buf();
        let target = Target::Settings {
            folder: config,
            key_of: Box::new(move |name| mod_of_settings(name, &folders)),
        };
        return Ok((Corpus::Disk(vec![target]), HashMap::new()));
    }
    let mut folders = HashMap::new();
    let targets = uids
        .into_iter()
        .filter_map(|u| {
            let folder = installed(u)?.path.clone();
            folders.insert(u, folder.clone());
            Some(Target::Mod {
                key: Some(u),
                folder,
            })
        })
        .collect();
    Ok((Corpus::Disk(targets), folders))
}

// ---------------------------------------------------------------------------------------------
// The screen's state.

/// A file around the line a selected result points at.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub at: Located,
    /// Of `lines[0]`, from 1.
    pub first_line: usize,
    pub lines: Vec<String>,
    pub problem: Option<String>,
}

impl Preview {
    /// Where the line asked for is in `lines`.
    pub fn marked(&self) -> Option<usize> {
        self.at
            .line
            .checked_sub(self.first_line)
            .filter(|&at| at < self.lines.len())
    }
}

#[derive(PartialEq)]
struct CountScope {
    place: Place,
    uids: Vec<u32>,
    config: Option<PathBuf>,
    folders: FolderSettings,
}

type TypeCounts = Vec<(String, usize)>;

fn count_types(corpus: Corpus, mut folders: FolderSettings) -> TypeCounts {
    folders.types = FileTypes::Any;
    match corpus {
        Corpus::Disk(targets) => {
            let mut paths = Vec::new();
            for target in targets {
                match target {
                    Target::Mod { folder, .. } => paths.push(folder),
                    Target::Settings { folder, .. } => {
                        let count = std::fs::read_dir(folder)
                            .into_iter()
                            .flatten()
                            .flatten()
                            .filter(|entry| {
                                let name = entry.file_name().to_string_lossy().to_lowercase();
                                name.starts_with("mod_") && name.ends_with(".xml")
                            })
                            .count();
                        return if count == 0 {
                            Vec::new()
                        } else {
                            vec![("xml".into(), count)]
                        };
                    }
                }
            }
            FileLists::default().extensions(&paths, &folders)
        }
        Corpus::MadeUp { mods, settings } => {
            let mut counts = HashMap::new();
            for (uid, name) in mods {
                let files = if settings {
                    vec![made_up_settings(&name)]
                } else {
                    made_up_files(uid, &name)
                };
                for (path, _) in files {
                    if made_up_takes(&path, &folders)
                        && let Some(ext) = Path::new(&path).extension().and_then(|ext| ext.to_str())
                    {
                        *counts.entry(ext.to_lowercase()).or_insert(0) += 1;
                    }
                }
            }
            let mut counts: TypeCounts = counts.into_iter().collect();
            counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            counts
        }
    }
}

/// Reuse one scope's counts across keystrokes. A scope change during a scan waits for
/// that scan to finish, so rapid option changes cannot pile up filesystem workers.
fn poll_types(s: &mut App) -> bool {
    if s.screen != Screen::Find {
        return false;
    }
    let place = s.find.options.place;
    let mut uids = uids_of(s, place).unwrap_or_default();
    uids.sort_unstable();
    let scope = CountScope {
        place,
        uids,
        config: s.game.as_ref().map(|game| game.config.clone()),
        folders: s.find.options.folders.clone(),
    };
    let f = &mut s.find;
    if let Some((requested, rx)) = &f.counting_types {
        match rx.try_recv() {
            Ok(counts) if *requested == scope => {
                f.type_counts = counts;
                f.count_scope = Some(scope);
                f.counting_types = None;
                return true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            _ => f.counting_types = None,
        }
    }
    if f.count_scope.as_ref() == Some(&scope) {
        return false;
    }
    f.type_counts.clear();
    f.count_scope = None;
    let Ok((corpus, _)) = corpus(s, place) else {
        s.find.count_scope = Some(scope);
        return true;
    };
    if let Some(wake) = s.waker.clone() {
        let (tx, rx) = channel();
        let folders = scope.folders.clone();
        s.find.counting_types = Some((scope, rx));
        std::thread::spawn(move || {
            let _ = tx.send(count_types(corpus, folders));
            wake();
        });
    } else {
        s.find.type_counts = count_types(corpus, scope.folders.clone());
        s.find.count_scope = Some(scope);
    }
    true
}

enum Heard {
    Batch(Batch<Option<u32>>),
    Done(Summary),
}

struct Running {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Heard>,
}

pub struct Find {
    pub query: TextEdit,
    /// File types to read: `xml, cs`, or `.` for every text file.
    pub types: TextEdit,
    pub options: Options,
    /// Why the query or the types can't be searched, said under the box.
    pub problem: Option<String>,
    pub filter: TextEdit,
    pub results: Results,
    /// The rows shown, rebuilt when results land, fold or are filtered.
    pub rows: Vec<RowRef>,
    /// Bumped whenever `rows` change, so the list re-keys only then.
    pub revision: u64,
    pub current: Option<RowRef>,
    pub progress: Progress,
    /// The finished search's summary: matches, files, mods, skipped, stopped.
    pub said: Option<String>,
    /// What `said` was made from, so the status line can say it in the language on screen.
    pub finished: Option<Finished>,
    /// The text of the search on show; `None` before the first.
    pub searched: Option<String>,
    /// Whether the results on show are made up (no folders to open).
    pub made_up: bool,
    pub preview: Option<Preview>,
    pub preview_query: TextEdit,
    pub preview_pattern: Option<Pattern>,
    /// The line of the preview stepped to, and the match whose preview it's in.
    stepped: Option<(Located, usize)>,
    /// Long lines of the preview run onto the next rather than being cut.
    pub preview_wrap: bool,
    type_counts: TypeCounts,
    count_scope: Option<CountScope>,
    counting_types: Option<(CountScope, Receiver<TypeCounts>)>,
    /// A row or the preview's marked line to bring into view on the next poll.
    pub reveal: bool,
    pub reveal_preview: bool,
    /// Moves the caret into the query box on the next poll (Ctrl+Shift+F).
    pub focus: bool,
    running: Option<Running>,
    previewing: Option<Receiver<Preview>>,
    /// Each mod's file list, kept while its folder is unchanged; shared with search threads.
    lists: Arc<FileLists>,
    /// Where each searched mod lives, to show a file's path inside it.
    folders: HashMap<u32, PathBuf>,
    skipped: usize,
    /// The searches made before, newest first.
    pub recent: Searches,
    /// RimHub's `searches.json`; `None` keeps them for this run only.
    pub recent_file: Option<PathBuf>,
    /// Writes off the window's thread, newest wins; `None` writes in place (tests).
    recent_writer: Option<Sender<Searches>>,
}

impl Find {
    pub fn type_offers(&self) -> Vec<Offer> {
        let text = &self.types.text;
        let token = text.rsplit([',', ';', '|', ' ', '\t']).next().unwrap_or("");
        let ext = token.trim_start_matches(['*', '.']).to_lowercase();
        let mut offers = suggest(&self.type_counts, text);
        if let Some((ext, count)) = self.type_counts.iter().find(|(name, _)| *name == ext) {
            offers.insert(
                0,
                Offer {
                    ext: ext.clone(),
                    count: *count,
                },
            );
        }
        offers
    }
}

impl Default for Find {
    fn default() -> Self {
        Find {
            query: TextEdit::new(""),
            types: TextEdit::new("xml"),
            options: Options::default(),
            problem: None,
            filter: TextEdit::new(""),
            results: Results::default(),
            rows: Vec::new(),
            revision: 0,
            current: None,
            progress: Progress::default(),
            said: None,
            finished: None,
            searched: None,
            made_up: false,
            preview: None,
            preview_query: TextEdit::new(""),
            preview_pattern: None,
            stepped: None,
            preview_wrap: false,
            type_counts: Vec::new(),
            count_scope: None,
            counting_types: None,
            reveal: false,
            reveal_preview: false,
            focus: false,
            running: None,
            previewing: None,
            lists: Arc::default(),
            folders: HashMap::new(),
            skipped: 0,
            recent: Searches::default(),
            recent_file: None,
            recent_writer: None,
        }
    }
}

/// RimHub's recent searches and RimStack's, under the system's data folder.
pub fn default_files() -> (Option<PathBuf>, Option<PathBuf>) {
    let (own, rimstack) = crate::lists::default_dirs();
    let file = |lists: Option<PathBuf>| Some(lists?.parent()?.join("searches.json"));
    (file(own), file(rimstack))
}

/// Reads the installed game's recent searches: RimHub's, or RimStack's until RimHub has its own.
/// Small, and read once before the window opens, as `settings.json` is.
pub fn attach(s: &mut App, headless: bool) {
    if headless || s.game.is_none() {
        return;
    }
    let (Some(own), rimstack) = default_files() else {
        return;
    };
    s.find.keep_recent_at(own, rimstack.as_deref());
}

impl Find {
    /// Keeps recent searches in `own`, starting from it or, when it doesn't exist, `rimstack`.
    pub fn keep_recent_at(&mut self, own: PathBuf, rimstack: Option<&Path>) {
        self.recent = match rimstack {
            Some(theirs) if !own.is_file() => Searches::read(theirs),
            _ => Searches::read(&own),
        };
        self.recent_file = Some(own);
    }

    /// Writes recent searches on a thread of their own, so the window never waits on the disk.
    pub fn keep_recent_in_background(&mut self) {
        let Some(file) = self.recent_file.clone() else {
            return;
        };
        let (tx, rx) = channel::<Searches>();
        std::thread::spawn(move || {
            while let Ok(mut searches) = rx.recv() {
                // Only the newest of a burst is worth writing.
                while let Ok(newer) = rx.try_recv() {
                    searches = newer;
                }
                if let Err(why) = searches.write(&file) {
                    eprintln!("rimhub: recent searches weren't kept: {why}");
                }
            }
        });
        self.recent_writer = Some(tx);
    }

    /// The search on show as RimStack keeps it.
    fn kept(&self) -> Search {
        let (s, f) = (&self.options.switches, &self.options.folders);
        Search {
            text: self.query.text.clone(),
            case: s.case,
            regex: s.regex,
            whole_word: s.whole_word,
            place: self.options.place.key().to_string(),
            types: self.types.text.clone(),
            languages: f.languages,
            source: f.source,
            textures: f.textures,
            git: f.git,
        }
    }

    /// Puts the search just started first in Recent; `revised` when only its options changed,
    /// so it replaces the one before rather than adding to the list (as RimStack does).
    fn remember(&mut self, revised: bool) {
        let search = self.kept();
        let recent = std::mem::take(&mut self.recent);
        self.recent = match revised {
            true => recent.revised(search),
            false => recent.with(search),
        };
        let Some(file) = &self.recent_file else {
            return;
        };
        match &self.recent_writer {
            Some(tx) => {
                let _ = tx.send(self.recent.clone());
            }
            None => {
                if let Err(why) = self.recent.write(file) {
                    eprintln!("rimhub: recent searches weren't kept: {why}");
                }
            }
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// The row index `current` is shown at.
    pub fn current_row(&self) -> Option<usize> {
        let current = self.current?;
        self.rows.iter().position(|&r| r == current)
    }

    pub fn located(&self) -> Option<Located> {
        self.results.locate(self.current?)
    }

    fn renew(&mut self) {
        self.rows = self.results.refs();
        self.revision += 1;
        if self.current.is_some() && self.current_row().is_none() {
            self.current = None;
            self.preview = None;
            self.previewing = None;
        }
    }

    /// The status line under the query: progress while it runs, the summary after.
    pub fn status(&self) -> Option<String> {
        if self.is_running() {
            let Progress { done, total } = self.progress;
            return Some(tr!(
                "Searching… mods searched: {} of {} · {} so far",
                done,
                total,
                tr_n!(self.results.matches_shown(), "{} match", "{} matches")
            ));
        }
        self.finished.as_ref().map(Finished::shown)
    }

    fn land(&mut self, batch: Batch<Option<u32>>, name_of: &dyn Fn(Option<u32>) -> String) {
        self.progress = batch.progress;
        for found in batch.found {
            let inside = found
                .key
                .and_then(|u| self.folders.get(&u))
                .and_then(|folder| found.file.strip_prefix(folder).ok());
            let shown = match inside {
                Some(inside) => inside.to_string_lossy().replace('\\', "/"),
                None if self.made_up => found.file.to_string_lossy().into_owned(),
                None => found
                    .file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            };
            let key = found.key;
            self.results.add(found, shown, || name_of(key));
        }
    }

    fn finish(&mut self, summary: Summary) -> String {
        let r = &self.results;
        let mut parts = match summary.matches {
            0 => vec![tr("No matches").to_string()],
            n => vec![
                crate::tr_n!(n, "{} match", "{} matches"),
                crate::tr_n!(r.files_found(), "{} file", "{} files"),
                crate::tr_n!(r.mods_found(), "{} mod", "{} mods"),
            ],
        };
        self.skipped = summary.too_large + summary.binary;
        if self.skipped > 0 {
            parts.push(crate::tr_n!(
                self.skipped,
                "{} file skipped",
                "{} files skipped"
            ));
        }
        if r.capped() {
            parts.push(crate::tr!("showing the first {}", MOST_HITS));
        }
        if summary.cancelled {
            parts.push("stopped".into());
        }
        let said = parts.join(" · ");
        let finished = Finished {
            matches: summary.matches,
            files: r.files_found(),
            mods: r.mods_found(),
            skipped: self.skipped,
            capped: r.capped(),
            cancelled: summary.cancelled,
        };
        let shown = finished.shown();
        self.finished = Some(finished);
        self.said = Some(said);
        self.running = None;
        shown
    }
}

impl Find {
    /// The preview's line on show as the current one: the one stepped to, else the match's.
    pub fn preview_line(&self) -> Option<usize> {
        let p = self.preview.as_ref()?;
        match &self.stepped {
            Some((at, line)) if *at == p.at => Some(*line),
            _ => p.marked(),
        }
    }

    /// The lines of the preview that match what's typed over it, else what was searched for.
    pub fn preview_matches(&self) -> Vec<usize> {
        let Some(p) = &self.preview else {
            return Vec::new();
        };
        let searched;
        let pattern = match &self.preview_pattern {
            Some(pattern) => pattern,
            None => {
                let Some(text) = &self.searched else {
                    return Vec::new();
                };
                let Ok(pattern) = Pattern::new(text, self.options.switches) else {
                    return Vec::new();
                };
                searched = pattern;
                &searched
            }
        };
        p.lines
            .iter()
            .enumerate()
            .filter(|(_, line)| pattern.find_in(line).next().is_some())
            .map(|(at, _)| at)
            .collect()
    }
}

fn step_preview(s: &mut App, by: isize) -> Result<String, String> {
    let matches = s.find.preview_matches();
    let (Some(p), false) = (&s.find.preview, matches.is_empty()) else {
        return Err(tr("No matching lines").into());
    };
    let now = s.find.preview_line().unwrap_or(0);
    let to = if by < 0 {
        matches
            .iter()
            .rev()
            .find(|&&at| at < now)
            .or(matches.last())
    } else {
        matches.iter().find(|&&at| at > now).or(matches.first())
    };
    let to = *to.expect("there is a match");
    let line = p.first_line + to;
    s.find.stepped = Some((p.at.clone(), to));
    s.find.reveal_preview = true;
    Ok(tr!("Line {}", line))
}

/// The counts a finished search is summed up by.
pub struct Finished {
    matches: usize,
    files: usize,
    mods: usize,
    skipped: usize,
    capped: bool,
    cancelled: bool,
}

impl Finished {
    /// The summary in the language on screen: the same parts as the English `said`.
    fn shown(&self) -> String {
        let mut parts = match self.matches {
            0 => vec![tr("No matches").to_string()],
            n => vec![
                tr_n!(n, "{} match", "{} matches"),
                tr_n!(self.files, "{} file", "{} files"),
                tr_n!(self.mods, "{} mod", "{} mods"),
            ],
        };
        if self.skipped > 0 {
            parts.push(tr_n!(self.skipped, "{} file skipped", "{} files skipped"));
        }
        if self.capped {
            parts.push(tr!("showing the first {}", MOST_HITS));
        }
        if self.cancelled {
            parts.push(tr("stopped").to_string());
        }
        parts.join(" · ")
    }
}

/// Lands batches of a running search and a preview read; true when something changed.
pub fn poll(s: &mut App) -> bool {
    let mut changed = poll_types(s);
    let mods = &s.mods;
    let name_of = |key: Option<u32>| match key.and_then(|u| mods.get(u)) {
        Some(m) => m.name.clone(),
        None => tr("Settings of mods not installed").into(),
    };
    let f = &mut s.find;
    let mut done = None;
    let mut landed = false;
    if let Some(running) = &f.running {
        let heard: Vec<Heard> = running.rx.try_iter().collect();
        for one in heard {
            match one {
                Heard::Batch(batch) => {
                    f.land(batch, &name_of);
                    landed = true;
                }
                Heard::Done(summary) => done = Some(summary),
            }
        }
    }
    if landed {
        f.renew();
        changed = true;
    }
    if let Some(summary) = done {
        s.notice = f.finish(summary);
        // The Mods screen's `in:search` follows the newest search, as RimStack's does.
        let found = f.results.uids();
        s.mods.set_searched(found);
        changed = true;
    }
    if let Some(rx) = &f.previewing
        && let Ok(preview) = rx.try_recv()
    {
        f.previewing = None;
        if f.located().as_ref() == Some(&preview.at) {
            f.preview = Some(preview);
            f.reveal_preview = true;
        }
        changed = true;
    }
    changed
}

/// Starts a search of the query box's text with the options shown; `revised` when it's the
/// search on show again with an option changed.
fn start(s: &mut App, revised: bool) -> Result<String, String> {
    let text = s.find.query.text.clone();
    if text.trim().is_empty() {
        return Err(tr("Type a word or a pattern to look for").into());
    }
    let pattern = Pattern::new(&text, s.find.options.switches).map_err(|e| {
        let why = e.to_string();
        s.find.problem = Some(why.clone());
        why
    })?;
    let types = FileTypes::parse(&s.find.types.text).map_err(|e| {
        let why = e.to_string();
        s.find.problem = Some(why.clone());
        why
    })?;
    s.find.problem = None;
    let settings = FolderSettings {
        types,
        ..s.find.options.folders.clone()
    };
    let (corpus, folders) = corpus(s, s.find.options.place)?;
    s.find.remember(revised);
    let f = &mut s.find;
    if let Some(old) = f.running.take() {
        old.cancel.store(true, Ordering::Relaxed);
    }
    f.results = Results::default();
    f.results.set_filter(&f.filter.text);
    f.current = None;
    f.preview = None;
    f.previewing = None;
    f.said = None;
    f.finished = None;
    f.skipped = 0;
    f.searched = Some(text.clone());
    f.made_up = matches!(corpus, Corpus::MadeUp { .. });
    f.folders = folders;
    let total = match &corpus {
        Corpus::Disk(t) => t.len(),
        Corpus::MadeUp { mods, .. } => mods.len(),
    };
    f.progress = Progress { done: 0, total };
    let cancel = Arc::new(AtomicBool::new(false));
    let lists = f.lists.clone();
    let (tx, rx) = channel();
    f.running = Some(Running {
        cancel: cancel.clone(),
        rx,
    });
    f.renew();
    match s.waker.clone() {
        Some(waker) => {
            std::thread::spawn(move || {
                let batches = Mutex::new(tx.clone());
                let summary = search(&corpus, &pattern, &settings, &lists, &cancel, |batch| {
                    if let Ok(tx) = batches.lock() {
                        let _ = tx.send(Heard::Batch(batch));
                    }
                    waker();
                });
                let _ = tx.send(Heard::Done(summary));
                waker();
            });
            Ok(tr_n!(
                total,
                "Searching {} mod for {}…",
                "Searching {} mods for {}…",
                format!("{text:?}")
            ))
        }
        None => {
            let batches = Mutex::new(tx.clone());
            let summary = search(&corpus, &pattern, &settings, &lists, &cancel, |batch| {
                if let Ok(tx) = batches.lock() {
                    let _ = tx.send(Heard::Batch(batch));
                }
            });
            let _ = tx.send(Heard::Done(summary));
            poll(s);
            Ok(s.notice.clone())
        }
    }
}

/// Searches again with the options just changed, when a search is on show (as RimStack does).
fn rerun(s: &mut App, said: String) -> Result<String, String> {
    if s.find.searched.is_some() && !s.find.query.text.trim().is_empty() {
        return start(s, true).map(|_| said);
    }
    Ok(said)
}

/// Reads the file around the selected result: on a thread with a window, in place without.
fn read_preview(s: &mut App) {
    let Some(at) = s.find.located() else {
        s.find.preview = None;
        s.find.previewing = None;
        return;
    };
    let made_up = s.find.made_up;
    let settings = s.find.options.place == Place::Settings;
    let read = move || -> Preview {
        let line = at.line;
        let first_line = line.saturating_sub(PREVIEW_AROUND).max(1);
        let (lines, problem) = if made_up {
            let text = at
                .uid
                .and_then(|u| made_up_text(u, &at.name, &at.shown, settings))
                .unwrap_or_default();
            let lines = text
                .lines()
                .skip(first_line - 1)
                .take(line + PREVIEW_AROUND + 1 - first_line)
                .map(str::to_string)
                .collect();
            (lines, None)
        } else {
            match preview(&at.file, line) {
                Ok(read) => {
                    let skip = first_line.saturating_sub(read.first_line);
                    let lines = read
                        .lines
                        .into_iter()
                        .skip(skip)
                        .take(line + PREVIEW_AROUND + 1 - first_line)
                        .collect();
                    (lines, None)
                }
                Err(e) => (Vec::new(), Some(e.to_string())),
            }
        };
        Preview {
            at,
            first_line,
            lines,
            problem,
        }
    };
    match s.waker.clone() {
        Some(waker) => {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(read());
                waker();
            });
            s.find.previewing = Some(rx);
        }
        None => {
            s.find.preview = Some(read());
            s.find.previewing = None;
            s.find.reveal_preview = true;
        }
    }
}

fn select(s: &mut App, row: usize) -> Result<String, String> {
    let at = *s
        .find
        .rows
        .get(row)
        .ok_or_else(|| tr!("There are {} rows; {} isn't one", s.find.rows.len(), row))?;
    if at.is_mod() {
        return Err(tr("That's a mod's heading: fold it with find_fold").into());
    }
    let located = s
        .find
        .results
        .locate(at)
        .ok_or_else(|| tr("That row is a gap between matches"))?;
    s.find.current = Some(at);
    s.find.reveal = true;
    read_preview(s);
    Ok(tr!(
        "{} · {}, line {}",
        located.name,
        located.shown,
        located.line
    ))
}

/// The selected result's file, or why there's none to open.
fn real_file(s: &App) -> Result<Located, String> {
    let at = s.find.located().ok_or_else(|| tr("Select a match first"))?;
    if s.find.made_up {
        return Err(tr!(
            "{} is made up: its files exist only in RimHub's demo",
            at.name
        ));
    }
    Ok(at)
}

/// The row of the selected result's file, for folding it from the keyboard: `how` -1 folds, 1
/// unfolds, 0 flips. `None` when there's nothing to do.
pub fn fold_row(s: &App, how: i32) -> Option<usize> {
    let row = s.find.current_row()?;
    let at = s.find.rows[row];
    let file_row = match at.is_file() {
        true => row,
        false => s.find.rows[..row]
            .iter()
            .rposition(|other| other.same_file(at) && other.is_file())?,
    };
    let folded = s.find.results.is_folded(at);
    (how == 0 || folded != (how < 0)).then_some(file_row)
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    Ok(match action {
        Action::FindQuery { text } => {
            if s.find.query.text != *text {
                s.find.query = TextEdit::new(text.as_str());
            }
            s.find.problem = match text.is_empty() {
                true => None,
                false => Pattern::new(text, s.find.options.switches)
                    .err()
                    .map(|e| e.to_string()),
            };
            match &s.find.problem {
                Some(why) => why.clone(),
                None => tr("Press Return to search").into(),
            }
        }
        Action::FindStart { text } => {
            if let Some(text) = text {
                s.find.query = TextEdit::new(text.as_str());
            }
            s.show(Screen::Find);
            start(s, false)?
        }
        Action::FindRecent { at } => {
            let kept = s.find.recent.all().get(*at).cloned().ok_or_else(|| {
                match s.find.recent.all().len() {
                    0 => tr("No search has been made yet").into(),
                    n => tr!("There are {} recent searches; {} isn't one", n, at),
                }
            })?;
            let f = &mut s.find;
            f.query = TextEdit::new(kept.text.as_str());
            f.types = TextEdit::new(kept.types.as_str());
            // A search of the mod selected then is of the mod selected now, if there is one.
            f.options.place = match Place::of(&kept.place).unwrap_or_default() {
                Place::Selected if s.selected.is_none() => Place::Active,
                place => place,
            };
            f.options.switches = Switches {
                case: kept.case,
                regex: kept.regex,
                whole_word: kept.whole_word,
            };
            let folders = &mut f.options.folders;
            folders.languages = kept.languages;
            folders.source = kept.source;
            folders.textures = kept.textures;
            folders.git = kept.git;
            s.show(Screen::Find);
            start(s, false)?
        }
        Action::FindShowMods => {
            if s.find.searched.is_none() {
                return Err(tr("Search first: then the mods with matches can be shown").into());
            }
            let found = s.find.results.uids();
            if found.is_empty() {
                return Err(tr("No installed mod has a match in the last search").into());
            }
            let n = found.len();
            s.mods.set_searched(found);
            s.show(Screen::Mods);
            crate::filter::set(s, crate::model::IN_SEARCH);
            tr_n!(
                n,
                "Showing the {} mod with matches ({}): clear the filter to see every mod",
                "Showing the {} mods with matches ({}): clear the filter to see every mod",
                crate::model::IN_SEARCH
            )
        }
        Action::FindCancel => {
            let running = s
                .find
                .running
                .as_ref()
                .ok_or_else(|| tr("No search is running"))?;
            running.cancel.store(true, Ordering::Relaxed);
            if s.waker.is_none() {
                poll(s);
            }
            tr("Stopping the search…").into()
        }
        Action::FindWhere { place } => {
            if *place == Place::Selected && s.selected.is_none() {
                return Err(tr("Select a mod first").into());
            }
            s.find.options.place = *place;
            rerun(s, tr!("Looking in: {}", tr(place.label())))?
        }
        Action::FindSwitch { switch, on } => {
            let on = on.unwrap_or(!s.find.options.is_on(*switch));
            s.find.options.set(*switch, on);
            let said = match (Switch::LEAVE_OUT.contains(switch), on) {
                (true, true) => tr!("Leaving out {}", tr(switch.label())),
                (true, false) => tr!("Reading {} too", tr(switch.label())),
                (false, true) => tr!("{}: on", tr(switch.label())),
                (false, false) => tr!("{}: off", tr(switch.label())),
            };
            let text = s.find.query.text.clone();
            if !text.is_empty() {
                s.find.problem = Pattern::new(&text, s.find.options.switches)
                    .err()
                    .map(|e| e.to_string());
            }
            if s.find.problem.is_some() {
                return Ok(said);
            }
            rerun(s, said)?
        }
        Action::FindTypes { text } => {
            if s.find.types.text != *text {
                s.find.types = TextEdit::new(text.as_str());
            }
            if let Err(e) = FileTypes::parse(text) {
                let why = e.to_string();
                s.find.problem = Some(why.clone());
                return Err(why);
            }
            s.find.problem = None;
            rerun(s, tr!("Reading {} files", text))?
        }
        Action::FindPreviewStep { by } => step_preview(s, *by)?,
        Action::FindPreviewWrap { on } => {
            s.find.preview_wrap = *on;
            if *on {
                tr("Long lines wrap")
            } else {
                tr("Long lines are cut")
            }
            .into()
        }
        Action::FindPreviewQuery { text } => {
            if s.find.preview_query.text != *text {
                s.find.preview_query = TextEdit::new(text.as_str());
            }
            s.find.preview_pattern = Pattern::new(text, Switches::default()).ok();
            s.find.reveal_preview = text.is_empty();
            tr("Preview search updated").into()
        }
        Action::FindFilter { text } => {
            if s.find.filter.text != *text {
                s.find.filter = TextEdit::new(text.as_str());
            }
            s.find.results.set_filter(text);
            s.find.renew();
            tr!("{} matches shown", s.find.results.matches_shown())
        }
        Action::FindPick { name } => {
            let at =
                match name {
                    Some(name) => Some(s.find.results.group_named(name).ok_or_else(|| {
                        tr!("No match is in a mod named {}", format!("{name:?}"))
                    })?),
                    None => None,
                };
            s.find.results.set_pick(at);
            s.find.renew();
            match name {
                Some(name) => tr!("Only {}'s matches", name),
                None => tr("Every mod's matches").into(),
            }
        }
        Action::FindSelect { row } => select(s, *row)?,
        Action::FindStep { by } => {
            let from = s.find.current_row();
            let to = s
                .find
                .results
                .step(&s.find.rows, from, *by)
                .ok_or_else(|| tr("No more matches that way"))?;
            select(s, to)?
        }
        Action::FindFold { row } => {
            let at =
                *s.find.rows.get(*row).ok_or_else(|| {
                    tr!("There are {} rows; {} isn't one", s.find.rows.len(), row)
                })?;
            if !s.find.results.toggle(at) {
                return Err(tr("Only a mod's or a file's heading folds").into());
            }
            // A line folded away hands the selection to its file.
            if let Some(current) = s.find.current
                && current.same_file(at)
                && !current.is_file()
                && at.is_file()
            {
                s.find.current = Some(at);
            }
            s.find.renew();
            match s.find.results.shown(at) {
                Some(
                    Shown::Mod {
                        collapsed: true, ..
                    }
                    | Shown::File {
                        collapsed: true, ..
                    },
                ) => tr("Folded").into(),
                _ => tr("Unfolded").into(),
            }
        }
        Action::FindOpenResult => {
            let at = real_file(s)?;
            s.opening
                .push(crate::info::Opening::Folder(at.file.clone()));
            tr!("Opened {}", at.shown)
        }
        Action::FindOpenFolder => {
            let at = real_file(s)?;
            let folder = at
                .file
                .parent()
                .ok_or_else(|| tr("That file has no folder"))?;
            s.opening
                .push(crate::info::Opening::Folder(folder.to_path_buf()));
            tr!("Opened the folder of {}", at.shown)
        }
        Action::FindShowInMods => {
            let at = s.find.located().ok_or_else(|| tr("Select a match first"))?;
            let uid = at
                .uid
                .ok_or_else(|| tr("That settings file belongs to a mod that isn't installed"))?;
            s.show(Screen::Mods);
            s.inspector = crate::workbench::Inspector::Details;
            crate::palette::go_to(s, uid)?;
            tr!("Selected {}", at.name)
        }
        Action::FindCopyLine => {
            let at = s.find.located().ok_or_else(|| tr("Select a match first"))?;
            s.clipboard = Some(at.text.clone());
            tr("Copied the line").into()
        }
        Action::FindCopyPath => {
            let at = s.find.located().ok_or_else(|| tr("Select a match first"))?;
            s.clipboard = Some(match s.find.made_up {
                true => at.shown.clone(),
                false => at.file.to_string_lossy().into_owned(),
            });
            tr("Copied the file's path").into()
        }
        _ => return Err(tr("Not a Find in files action").into()),
    })
}

/// What `--describe` says of the screen.
pub fn describe(s: &App) -> serde_json::Value {
    let f = &s.find;
    let o = &f.options;
    serde_json::json!({
        "query": f.query.text,
        "where": o.place,
        "switches": Switch::MATCH.iter().chain(&Switch::LEAVE_OUT)
            .map(|w| (w.key(), o.is_on(*w)))
            .collect::<std::collections::BTreeMap<_, _>>(),
        "types": f.types.text,
        "type_offers": f.type_offers().into_iter().take(6)
            .map(|offer| serde_json::json!({"extension": offer.ext, "count": offer.count}))
            .collect::<Vec<_>>(),
        "preview_query": f.preview_query.text,
        "problem": f.problem,
        "running": f.is_running(),
        "progress": [f.progress.done, f.progress.total],
        "said": f.said,
        "recent": f.recent.all().iter().map(|r| &r.text).collect::<Vec<_>>(),
        "filter": f.filter.text,
        "rows": f.rows.len(),
        "mods": f.results.found_mods().into_iter().take(20).collect::<Vec<_>>(),
        "selected": f.located().map(|l| serde_json::json!({
            "mod": l.name, "file": l.shown, "line": l.line, "text": l.text,
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Mods;
    use rimstack_core::mods::demo;

    fn app() -> App {
        let (mut active, mut inactive) = (Vec::new(), Vec::new());
        for (i, m) in demo::generate(80).into_iter().enumerate() {
            if i % 8 < 3 {
                active.push(m)
            } else {
                inactive.push(m)
            }
        }
        App::with(Mods::new(active, inactive), "test")
    }

    fn go(a: &mut App, action: Action) -> String {
        a.apply(&action).unwrap();
        a.notice.clone()
    }

    #[test]
    fn type_offers_follow_the_current_token_and_search_scope() {
        let mut a = app();
        a.show(Screen::Find);
        go(&mut a, Action::FindTypes { text: "x".into() });
        assert!(poll(&mut a));
        let count = |a: &App, ext: &str| {
            a.find
                .type_offers()
                .into_iter()
                .find(|offer| offer.ext == ext)
                .unwrap()
                .count
        };
        let active = count(&a, "xml");
        assert!(active > 0);
        go(
            &mut a,
            Action::FindWhere {
                place: Place::Installed,
            },
        );
        assert!(poll(&mut a));
        assert!(count(&a, "xml") > active);

        go(
            &mut a,
            Action::FindTypes {
                text: "xml, c".into(),
            },
        );
        assert!(a.find.type_offers().iter().all(|offer| offer.ext != "xml"));
        assert!(!a.find.type_offers().iter().any(|offer| offer.ext == "cs"));
        go(
            &mut a,
            Action::FindSwitch {
                switch: Switch::Source,
                on: Some(false),
            },
        );
        assert!(poll(&mut a));
        assert!(count(&a, "cs") > 0);
    }

    #[test]
    fn the_preview_steps_through_its_matches_round_the_ends() {
        let mut a = App::demo();
        assert!(a.apply(&Action::FindPreviewStep { by: 1 }).is_err());
        a.apply(&Action::FindPreviewWrap { on: true }).unwrap();
        assert!(a.find.preview_wrap);
        let lines = ["alpha", "beta", "alpha again", "gamma"];
        a.find.preview = Some(Preview {
            at: Located {
                uid: None,
                name: "Made-up".into(),
                shown: "Defs/A.xml".into(),
                file: Default::default(),
                line: 1,
                text: String::new(),
            },
            first_line: 1,
            lines: lines.map(String::from).to_vec(),
            problem: None,
        });
        a.apply(&Action::FindPreviewQuery {
            text: "alpha".into(),
        })
        .unwrap();
        a.apply(&Action::FindPreviewStep { by: 1 }).unwrap();
        assert_eq!(a.find.preview_line(), Some(2));
        a.apply(&Action::FindPreviewStep { by: 1 }).unwrap();
        assert_eq!(a.find.preview_line(), Some(0));
        a.apply(&Action::FindPreviewStep { by: -1 }).unwrap();
        assert_eq!(a.find.preview_line(), Some(2));
    }

    #[test]
    fn preview_query_matches_case_insensitively_and_clears_without_changing_results() {
        let mut a = app();
        go(
            &mut a,
            Action::FindStart {
                text: Some("steel".into()),
            },
        );
        go(&mut a, Action::FindStep { by: 1 });
        let selected = a.find.located().unwrap();
        let rows = a.find.rows.clone();
        go(
            &mut a,
            Action::FindPreviewQuery {
                text: "STEEL".into(),
            },
        );
        let pattern = a.find.preview_pattern.as_ref().unwrap();
        let preview = a.find.preview.as_ref().unwrap();
        let lines = preview
            .lines
            .iter()
            .filter(|line| pattern.find_in(line).next().is_some())
            .count();
        assert!(lines > 0 && lines < preview.lines.len());
        go(
            &mut a,
            Action::FindPreviewQuery {
                text: String::new(),
            },
        );
        assert!(a.find.preview_pattern.is_none());
        assert_eq!(a.find.located(), Some(selected));
        assert_eq!(a.find.rows, rows);
    }

    #[test]
    fn a_search_of_made_up_mods_groups_matches_by_mod_and_file() {
        let mut a = app();
        let said = go(
            &mut a,
            Action::FindStart {
                text: Some("steel".into()),
            },
        );
        assert_eq!(a.screen, Screen::Find);
        assert!(!a.find.is_running());
        assert!(said.contains("match") && said.contains("mod"), "{said}");
        let active = a.mods.list(Side::Active).len();
        assert_eq!(a.find.progress.total, active);
        let rows = &a.find.rows;
        assert!(rows[0].is_mod() && rows[1].is_file());
        // Languages and Source are left out by default, and only xml is read.
        let files: Vec<String> = rows
            .iter()
            .filter_map(|&r| match a.find.results.shown(r) {
                Some(Shown::File { path, .. }) => Some(path),
                _ => None,
            })
            .collect();
        assert!(
            files
                .iter()
                .all(|p| p.ends_with(".xml") && !p.starts_with("Languages"))
        );
        let line = rows
            .iter()
            .find_map(|&r| match a.find.results.shown(r) {
                Some(Shown::Line {
                    matched: true,
                    text,
                    marks,
                    ..
                }) => Some((text, marks)),
                _ => None,
            })
            .unwrap();
        assert_eq!(line.0[line.1[0].clone()].to_lowercase(), "steel");
    }

    #[test]
    fn options_rerun_the_search_and_a_bad_pattern_or_type_is_refused_in_words() {
        let mut a = app();
        go(
            &mut a,
            Action::FindStart {
                text: Some("Steel".into()),
            },
        );
        let before = a.find.results.matches_shown();
        go(
            &mut a,
            Action::FindSwitch {
                switch: Switch::Languages,
                on: Some(false),
            },
        );
        assert!(
            a.find.results.matches_shown() > before,
            "Languages files are read too"
        );
        go(
            &mut a,
            Action::FindTypes {
                text: "xml, cs".into(),
            },
        );
        go(
            &mut a,
            Action::FindSwitch {
                switch: Switch::Source,
                on: None,
            },
        );
        let with_source = a.find.results.matches_shown();
        assert!(with_source > before);
        go(
            &mut a,
            Action::FindSwitch {
                switch: Switch::Case,
                on: Some(true),
            },
        );
        go(
            &mut a,
            Action::FindQuery {
                text: "STEEL".into(),
            },
        );
        go(&mut a, Action::FindStart { text: None });
        assert_eq!(a.find.said.as_deref(), Some("No matches"));
        assert!(a.apply(&Action::FindTypes { text: "a/b".into() }).is_err());
        assert!(
            a.find
                .problem
                .as_deref()
                .unwrap()
                .contains("not a file type")
        );
        go(&mut a, Action::FindTypes { text: "xml".into() });
        go(
            &mut a,
            Action::FindSwitch {
                switch: Switch::Regex,
                on: Some(true),
            },
        );
        go(&mut a, Action::FindQuery { text: "(".into() });
        assert!(a.find.problem.is_some());
        assert!(a.apply(&Action::FindStart { text: None }).is_err());
        assert!(
            a.apply(&Action::FindStart {
                text: Some("  ".into())
            })
            .is_err()
        );
    }

    #[test]
    fn where_picks_the_mods_read_and_settings_are_their_own_files() {
        let mut a = app();
        go(
            &mut a,
            Action::FindWhere {
                place: Place::Installed,
            },
        );
        go(
            &mut a,
            Action::FindStart {
                text: Some("ModMetaData".into()),
            },
        );
        assert_eq!(a.find.results.mods_found(), a.mods.total());
        let name = a
            .mods
            .get(a.mods.list(Side::Inactive)[2])
            .unwrap()
            .name
            .clone();
        go(&mut a, Action::Select { name: name.clone() });
        go(
            &mut a,
            Action::FindWhere {
                place: Place::Selected,
            },
        );
        assert_eq!(a.find.results.found_mods()[0].name, name);
        assert_eq!(a.find.results.mods_found(), 1);
        go(
            &mut a,
            Action::FindWhere {
                place: Place::Settings,
            },
        );
        go(
            &mut a,
            Action::FindStart {
                text: Some("steelCostFactor".into()),
            },
        );
        let found = a.find.results.found_mods();
        assert!(!found.is_empty());
        let first = a.find.results.shown(a.find.rows[1]).unwrap();
        assert!(matches!(first, Shown::File { path, .. } if path.starts_with("Mod_")));
    }

    #[test]
    fn selecting_stepping_folding_and_picking_a_mod() {
        let mut a = app();
        go(
            &mut a,
            Action::FindStart {
                text: Some("Steel".into()),
            },
        );
        assert!(
            a.apply(&Action::FindSelect { row: 0 }).is_err(),
            "a heading"
        );
        go(&mut a, Action::FindStep { by: 1 });
        assert_eq!(a.find.current_row(), Some(1));
        let preview = a.find.preview.clone().unwrap();
        assert!(
            preview.lines[preview.marked().unwrap()]
                .to_lowercase()
                .contains("steel")
        );
        go(&mut a, Action::FindStep { by: 1 });
        assert_eq!(a.find.current_row(), Some(2));
        // Folding the file hands the selection to it.
        let row = fold_row(&a, -1).unwrap();
        go(&mut a, Action::FindFold { row });
        assert_eq!(a.find.current_row(), Some(1));
        assert!(fold_row(&a, -1).is_none(), "already folded");
        go(&mut a, Action::FindFold { row: 1 });
        let rows = a.find.rows.len();
        go(&mut a, Action::FindFold { row: 0 });
        assert!(a.find.rows.len() < rows);
        go(&mut a, Action::FindFold { row: 0 });
        let second = a.find.results.found_mods()[1].clone();
        go(
            &mut a,
            Action::FindPick {
                name: Some(second.name.clone()),
            },
        );
        assert_eq!(a.find.rows.iter().filter(|r| r.is_mod()).count(), 1);
        assert!(
            matches!(a.find.results.shown(a.find.rows[0]), Some(Shown::Mod { name, .. }) if name == second.name)
        );
        go(&mut a, Action::FindPick { name: None });
        go(
            &mut a,
            Action::FindFilter {
                text: "_things".into(),
            },
        );
        assert!(a.find.results.matches_shown() > 0);
        go(
            &mut a,
            Action::FindFilter {
                text: "no such thing anywhere".into(),
            },
        );
        assert!(a.find.rows.is_empty());
    }

    #[test]
    fn a_result_goes_to_its_mod_and_made_up_files_do_not_open() {
        let mut a = app();
        go(
            &mut a,
            Action::FindStart {
                text: Some("Plasteel".into()),
            },
        );
        go(&mut a, Action::FindStep { by: 1 });
        let at = a.find.located().unwrap();
        assert!(a.apply(&Action::FindOpenResult).is_err());
        assert!(a.apply(&Action::FindOpenFolder).is_err());
        go(&mut a, Action::FindCopyLine);
        assert_eq!(a.clipboard.take(), Some(at.text.clone()));
        go(&mut a, Action::FindShowInMods);
        assert_eq!(a.screen, Screen::Mods);
        assert_eq!(a.selected, at.uid);
    }

    #[test]
    fn recent_searches_are_kept_as_rimstack_keeps_them_and_run_again() {
        let dir = tempfile::tempdir().unwrap();
        let (own, theirs) = (
            dir.path().join("RimHub/searches.json"),
            dir.path().join("RimStack/searches.json"),
        );
        Searches::default()
            .with(Search {
                text: "Wood".into(),
                ..Search::default()
            })
            .write(&theirs)
            .unwrap();
        let mut a = app();
        assert!(a.apply(&Action::FindRecent { at: 0 }).is_err(), "none yet");
        a.find.keep_recent_at(own.clone(), Some(&theirs));
        assert_eq!(a.find.recent.all()[0].text, "Wood", "RimStack's are read");
        for n in 0..11 {
            go(
                &mut a,
                Action::FindStart {
                    text: Some(format!("word{n}")),
                },
            );
        }
        go(
            &mut a,
            Action::FindStart {
                text: Some("Steel".into()),
            },
        );
        // An option changed reruns the search: it replaces the one before, not adds to it.
        go(
            &mut a,
            Action::FindSwitch {
                switch: Switch::Case,
                on: Some(true),
            },
        );
        go(
            &mut a,
            Action::FindWhere {
                place: Place::Installed,
            },
        );
        let texts: Vec<String> = a.find.recent.all().iter().map(|r| r.text.clone()).collect();
        assert_eq!(texts.len(), 10);
        assert_eq!(texts[..3], ["Steel", "word10", "word9"]);
        let newest = &a.find.recent.all()[0];
        assert!(newest.case && newest.place == "installed");
        assert_eq!(Searches::read(&own), a.find.recent, "kept in RimHub's file");
        assert_eq!(
            Searches::read(&theirs).all().len(),
            1,
            "RimStack's is never written"
        );

        // Running an older one again puts its text and options back and brings it first.
        a.find.options = Options::default();
        a.find.types = TextEdit::new(".");
        go(&mut a, Action::FindRecent { at: 0 });
        assert_eq!(a.find.query.text, "Steel");
        assert_eq!(a.find.types.text, "xml");
        assert!(a.find.options.switches.case);
        assert_eq!(a.find.options.place, Place::Installed);
        assert_eq!(a.screen, Screen::Find);
        go(&mut a, Action::FindRecent { at: 2 });
        assert_eq!(a.find.query.text, "word9");
        assert_eq!(a.find.recent.all()[0].text, "word9");
        assert!(a.apply(&Action::FindRecent { at: 10 }).is_err());
    }

    #[test]
    fn the_mods_with_matches_are_shown_in_the_mods_list_and_follow_a_newer_search() {
        let mut a = app();
        assert!(a.apply(&Action::FindShowMods).is_err(), "nothing searched");
        go(
            &mut a,
            Action::FindStart {
                text: Some("Steel".into()),
            },
        );
        let found = a.find.results.uids();
        assert!(!found.is_empty());
        go(&mut a, Action::FindShowMods);
        assert_eq!(a.screen, Screen::Mods);
        assert_eq!(a.filter_pills, [crate::model::IN_SEARCH]);
        assert_eq!(a.filter.text, "");
        assert_eq!(a.mods.filter(), crate::model::IN_SEARCH);
        let shown: HashSet<u32> = a
            .mods
            .rows(Side::Active)
            .iter()
            .filter_map(|r| match r {
                crate::model::Row::Mod(u) => Some(*u),
                _ => None,
            })
            .collect();
        assert_eq!(shown, found, "only the mods with matches are listed");
        // A newer search with fewer mods narrows the list it's on.
        go(
            &mut a,
            Action::FindStart {
                text: Some("Plasteel".into()),
            },
        );
        let fewer = a.find.results.uids();
        assert_eq!(a.mods.matched(Side::Active), fewer.len());
        go(
            &mut a,
            Action::FindStart {
                text: Some("nothing like this at all".into()),
            },
        );
        assert_eq!(a.mods.matched(Side::Active), 0);
        assert!(a.apply(&Action::FindShowMods).is_err());
    }

    #[test]
    fn installed_mods_are_searched_on_disk_and_open_with_the_system() {
        let dir = std::env::temp_dir().join(format!("rimhub-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let one = dir.join("One");
        std::fs::create_dir_all(one.join("Defs")).unwrap();
        std::fs::create_dir_all(one.join("Languages")).unwrap();
        std::fs::write(one.join("Defs/a.xml"), "<a>\n  <b>Steel</b>\n</a>\n").unwrap();
        std::fs::write(one.join("Languages/l.xml"), "<l>Steel</l>\n").unwrap();
        let corpus = Corpus::Disk(vec![Target::Mod {
            key: Some(7),
            folder: one.clone(),
        }]);
        let pattern = Pattern::new("steel", Switches::default()).unwrap();
        let found = Mutex::new(Vec::new());
        let summary = search(
            &corpus,
            &pattern,
            &FolderSettings::default(),
            &FileLists::default(),
            &AtomicBool::new(false),
            |b| found.lock().unwrap().extend(b.found),
        );
        let found = found.into_inner().unwrap();
        assert_eq!(summary.matches, 1, "Languages is left out");
        assert_eq!(found[0].file, one.join("Defs").join("a.xml"));
        assert_eq!(found[0].hits[0].line, 2);
        // Landed, a file shows its path inside the mod and opens with the system.
        let mut f = Find::default();
        f.folders.insert(7, one.clone());
        f.land(
            Batch {
                found,
                progress: Progress { done: 1, total: 1 },
            },
            &|_| "One".into(),
        );
        f.renew();
        assert!(
            matches!(f.results.shown(f.rows[1]), Some(Shown::File { path, .. }) if path == "Defs/a.xml")
        );
        let mut a = app();
        a.find = f;
        go(&mut a, Action::FindSelect { row: 2 });
        assert_eq!(a.find.preview.as_ref().unwrap().lines.len(), 3);
        go(&mut a, Action::FindOpenResult);
        go(&mut a, Action::FindOpenFolder);
        assert_eq!(a.opening.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_search_off_the_thread_streams_in_and_stops() {
        let mut a = App::demo();
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = woken.clone();
        a.waker = Some(Arc::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        }));
        go(
            &mut a,
            Action::FindWhere {
                place: Place::Installed,
            },
        );
        go(
            &mut a,
            Action::FindStart {
                text: Some("Steel".into()),
            },
        );
        assert!(a.find.is_running());
        let started = std::time::Instant::now();
        while a.find.is_running() && started.elapsed().as_secs() < 30 {
            poll(&mut a);
        }
        assert!(!a.find.is_running());
        assert!(woken.load(Ordering::Relaxed) > 0);
        assert!(a.find.results.capped() || a.find.results.mods_found() > 100);
        go(
            &mut a,
            Action::FindStart {
                text: Some("Steel".into()),
            },
        );
        go(&mut a, Action::FindCancel);
        let started = std::time::Instant::now();
        while a.find.is_running() && started.elapsed().as_secs() < 30 {
            poll(&mut a);
        }
        assert!(
            a.find.said.as_deref().unwrap_or("").contains("stopped")
                || a.find.progress.done == a.find.progress.total
        );
        assert!(a.apply(&Action::FindCancel).is_err());
    }

    #[test]
    fn a_settings_file_finds_its_mod_by_the_longest_folder() {
        let folders: HashMap<String, u32> =
            [("hugs".to_string(), 1), ("hugs_lib".to_string(), 2)].into();
        assert_eq!(mod_of_settings("Mod_HugsLib_Settings.xml", &folders), None);
        assert_eq!(
            mod_of_settings("Mod_hugs_lib_Settings.xml", &folders),
            Some(2)
        );
        assert_eq!(mod_of_settings("Mod_hugs_X.xml", &folders), Some(1));
        assert_eq!(mod_of_settings("Other.xml", &folders), None);
    }
}
