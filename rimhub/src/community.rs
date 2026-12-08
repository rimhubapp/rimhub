//! Community data: RimSort's `communityRules.json` (load-order rules players wrote, which Sort
//! follows) and the "works on 1.x" list from NoVersionWarning (mods that run on this game version
//! without listing it, which get no advisory). Both are downloaded only when the player asks,
//! never shipped, and each can be switched off in Settings (`Prefs::databases_off`, the ids
//! RimStack's `databasesOff` uses).
//!
//! **Where they live.** `<data>/RimHub` (`brand::FOLDER`): `communityRules.json` and
//! `worksOn-<game>.xml`, the names `rimstack_core::mods::community` gives them, so the files are
//! RimStack's own format. RimHub writes only its own folder; until it has downloaded a file, the
//! copy RimStack keeps in `<data>/RimStack` is read instead, so a RimStack player starts with
//! what they already have.
//!
//! **Network.** This is, beside the updater, the only thing RimHub fetches, and only on
//! `community_fetch`. The fetch runs on a thread that wakes the window; `poll` lands it. Made-up
//! mods get made-up data (`Fake`, no network); an installed game headless gets none, so a test
//! or `--snap` never reaches the internet.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{SystemTime, UNIX_EPOCH};

use rimstack_core::mods::community::{self as core, Community};
use rune::Waker;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::model::{Mods, Side, rule_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Database {
    /// RimSort's community rules, for Sort.
    Rules,
    /// NoVersionWarning's list, for the version advisories.
    WorksOn,
}

impl Database {
    pub const ALL: [Database; 2] = [Database::Rules, Database::WorksOn];

    pub fn key(self) -> &'static str {
        match self {
            Database::Rules => "rules",
            Database::WorksOn => "works-on",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Database::Rules => "Community rules",
            Database::WorksOn => "Works-on list",
        }
    }
}

/// Where the data comes from: the internet, made up, or nowhere.
pub trait Source: Send + Sync {
    /// The rules, kept at `to` when given (a file that doesn't read never replaces a good one).
    fn rules(&self, to: Option<&Path>) -> Result<Community, String>;
    /// The folded package IDs known to work on `game` ("1.6"), kept at `to` when given.
    fn works_on(&self, game: &str, to: Option<&Path>) -> Result<HashSet<String>, String>;
}

/// GitHub, through core's downloads.
pub struct Web;

impl Source for Web {
    fn rules(&self, to: Option<&Path>) -> Result<Community, String> {
        let to = to.ok_or("There's no folder to keep community data in")?;
        core::download(to).map_err(|why| why.to_string())
    }

    fn works_on(&self, game: &str, to: Option<&Path>) -> Result<HashSet<String>, String> {
        let to = to.ok_or("There's no folder to keep community data in")?;
        core::download_works_on(game, to).map_err(|why| why.to_string())
    }
}

/// Says why nothing can be fetched.
pub struct Unavailable(pub String);

impl Source for Unavailable {
    fn rules(&self, _: Option<&Path>) -> Result<Community, String> {
        Err(self.0.clone())
    }

    fn works_on(&self, _: &str, _: Option<&Path>) -> Result<HashSet<String>, String> {
        Err(self.0.clone())
    }
}

/// Made-up data about the made-up mods, in the real files' formats: no network.
pub struct Fake {
    rules: String,
    works_on: String,
}

impl Fake {
    /// A rule between two neighbours of one category, the later to load first, and a third of
    /// the outdated active mods on the works-on list.
    pub fn for_mods(mods: &Mods) -> Fake {
        let active = mods.list(Side::Active);
        let get = |u: u32| mods.get(u);
        let pair = active.windows(2).find_map(|w| {
            let (a, b) = (get(w[0])?, get(w[1])?);
            (a.category == b.category).then(|| (rule_key(a), rule_key(b)))
        });
        let mut rules = serde_json::Map::new();
        if let Some((earlier, later)) = pair {
            rules.insert(
                earlier,
                serde_json::json!({ "loadAfter": { later: { "name": ["made up"] } } }),
            );
        }
        let rules = serde_json::json!({ "timestamp": 1_760_000_000, "rules": rules }).to_string();
        let outdated = active
            .iter()
            .filter_map(|&u| get(u))
            .filter(|m| mods.is_outdated(&m.latest_game))
            .step_by(3)
            .map(|m| format!("<li>{}</li>", xml_text(&rule_key(m))));
        let works_on = format!(
            "<ModIdsToFix>{}</ModIdsToFix>",
            outdated.collect::<String>()
        );
        Fake { rules, works_on }
    }
}

fn xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Source for Fake {
    fn rules(&self, to: Option<&Path>) -> Result<Community, String> {
        match to {
            Some(to) => core::store(&self.rules, to),
            None => core::parse(&self.rules),
        }
        .map_err(|why| why.to_string())
    }

    fn works_on(&self, _: &str, to: Option<&Path>) -> Result<HashSet<String>, String> {
        let found = core::works_on(&self.works_on).map_err(|why| why.to_string())?;
        if let Some(to) = to {
            rimstack_core::base::atomic_file::write(to, &self.works_on)
                .map_err(|why| why.to_string())?;
        }
        Ok(found)
    }
}

/// One database's data, when there is some.
#[derive(Clone, Debug, PartialEq)]
pub struct Held<T> {
    pub data: T,
    /// Seconds since 1970: downloaded (or the kept file written).
    pub at: u64,
    /// Read from RimStack's folder rather than RimHub's.
    pub from_rimstack: bool,
}

/// A fetch's answer, one per database asked.
struct Fetched {
    rules: Option<Result<Community, String>>,
    works_on: Option<Result<HashSet<String>, String>>,
}

/// The kept files, read at start.
struct Read {
    rules: Option<Held<Community>>,
    works_on: Option<Held<HashSet<String>>>,
}

pub struct CommunityData {
    /// RimHub's folder (`<data>/RimHub`); `None` keeps what's fetched for this run only.
    pub dir: Option<PathBuf>,
    /// RimStack's folder, read only.
    pub rimstack: Option<PathBuf>,
    source: Arc<dyn Source>,
    pub rules: Option<Held<Community>>,
    pub works_on: Option<Held<HashSet<String>>>,
    /// Why the last fetch failed, until one works.
    pub problem: Option<String>,
    fetching: Option<Receiver<Fetched>>,
    reading: Option<Receiver<Read>>,
}

impl Default for CommunityData {
    fn default() -> Self {
        CommunityData::with(Arc::new(Unavailable(
            "Community data downloads only in the window".into(),
        )))
    }
}

/// RimHub's data folder and RimStack's.
pub fn default_dirs() -> (Option<PathBuf>, Option<PathBuf>) {
    let (own, rimstack) = crate::lists::default_dirs();
    let up = |lists: Option<PathBuf>| Some(lists?.parent()?.to_path_buf());
    (up(own), up(rimstack))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn written(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// Blocks on the disk: RimHub's files first, RimStack's when RimHub has none.
fn read_all(own: Option<PathBuf>, rimstack: Option<PathBuf>, game: &str) -> Read {
    let dirs = [(own, false), (rimstack, true)];
    let dirs: Vec<(PathBuf, bool)> = dirs
        .into_iter()
        .filter_map(|(d, theirs)| Some((d?, theirs)))
        .collect();
    let rules = dirs.iter().find_map(|(dir, theirs)| {
        let file = core::file_in(dir);
        let data = core::read(&file).ok()??;
        Some(Held {
            data,
            at: written(&file),
            from_rimstack: *theirs,
        })
    });
    let works_on = dirs.iter().find_map(|(dir, theirs)| {
        let file = core::works_on_file(dir, game);
        file.is_file().then(|| Held {
            data: core::read_works_on(&file),
            at: written(&file),
            from_rimstack: *theirs,
        })
    });
    Read { rules, works_on }
}

impl CommunityData {
    pub fn with(source: Arc<dyn Source>) -> CommunityData {
        CommunityData {
            dir: None,
            rimstack: None,
            source,
            rules: None,
            works_on: None,
            problem: None,
            fetching: None,
            reading: None,
        }
    }

    /// Made-up data for the made-up mods, kept for the run only.
    pub fn made_up(mods: &Mods) -> CommunityData {
        CommunityData::with(Arc::new(Fake::for_mods(mods)))
    }

    pub fn is_fetching(&self) -> bool {
        self.fetching.is_some()
    }

    /// Reads the kept files: off the window's thread when there is one, in place otherwise.
    pub fn read(&mut self, game: &str, waker: Option<&Waker>) {
        if self.dir.is_none() && self.rimstack.is_none() {
            return;
        }
        let (own, rimstack, game) = (self.dir.clone(), self.rimstack.clone(), game.to_owned());
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(read_all(own, rimstack, &game));
                    waker();
                });
                self.reading = Some(rx);
            }
            None => self.landed_read(read_all(own, rimstack, &game)),
        }
    }

    fn landed_read(&mut self, read: Read) {
        // A fetch that landed first is newer than any file.
        if self.rules.is_none() {
            self.rules = read.rules;
        }
        if self.works_on.is_none() {
            self.works_on = read.works_on;
        }
    }

    /// The community rules Sort follows: downloaded and switched on.
    pub fn for_sort(&self, off: &[Database]) -> Option<&Community> {
        let on = !off.contains(&Database::Rules);
        self.rules.as_ref().filter(|_| on).map(|h| &h.data)
    }

    /// The works-on list the advisories use: downloaded and switched on, or empty.
    fn trusted(&self, off: &[Database]) -> HashSet<String> {
        match (&self.works_on, off.contains(&Database::WorksOn)) {
            (Some(held), false) => held.data.clone(),
            _ => HashSet::new(),
        }
    }

    /// What one database holds, for Settings: "1,204 mods · updated 2026-12-01".
    pub fn summary(&self, db: Database) -> Option<String> {
        let (count, at, theirs) = match db {
            Database::Rules => self
                .rules
                .as_ref()
                .map(|h| (h.data.len(), h.at, h.from_rimstack)),
            Database::WorksOn => self
                .works_on
                .as_ref()
                .map(|h| (h.data.len(), h.at, h.from_rimstack)),
        }?;
        let from = if theirs { " · RimStack's copy" } else { "" };
        let what = match db {
            Database::Rules => "Rules for ",
            Database::WorksOn => "",
        };
        Some(format!(
            "{what}{} mod{} · updated {}{from}",
            crate::ui::logs::thousands(count),
            crate::ui::plural(count),
            crate::info::date(at)
        ))
    }
}

/// The works-on list in use reaches the rows and Issues.
pub fn apply(s: &mut App) {
    let trusted = s.community.trusted(&s.settings.prefs.databases_off);
    s.mods.set_works_on(trusted);
}

/// Sets the data up for this run, as downloads are set up.
///
/// - Made-up mods: made-up data, nothing kept.
/// - An installed game in the window: GitHub, kept in RimHub's folder, RimStack's read too.
/// - An installed game headless: nothing fetched, nothing read.
pub fn attach(s: &mut App, headless: bool) {
    if s.game.is_none() {
        return;
    }
    if headless {
        s.community = CommunityData::with(Arc::new(Unavailable(
            "Community data downloads only in the window: headless runs never use the network"
                .into(),
        )));
        return;
    }
    let (own, rimstack) = default_dirs();
    s.community = CommunityData::with(Arc::new(Web));
    s.community.dir = own;
    s.community.rimstack = rimstack;
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::CommunityFetch => fetch(s),
        Action::DatabaseToggle { database, on } => {
            let off = &mut s.settings.prefs.databases_off;
            let was_on = !off.contains(database);
            if was_on == *on {
                return Ok(format!(
                    "{} is already {}",
                    database.title(),
                    if *on { "on" } else { "off" }
                ));
            }
            match on {
                true => off.retain(|d| d != database),
                false => off.push(*database),
            }
            s.settings.changed();
            apply(s);
            // A sort on show was worked out with the old rules.
            if *database == Database::Rules {
                s.sort = None;
            }
            Ok(match (database, on) {
                (Database::Rules, true) => "Community rules on: Sort follows them".into(),
                (Database::Rules, false) => "Community rules off: Sort ignores them".into(),
                (Database::WorksOn, true) => {
                    "Works-on list on: mods it names get no version advisory".into()
                }
                (Database::WorksOn, false) => {
                    "Works-on list off: every mod not listing this game is an advisory".into()
                }
            })
        }
        _ => unreachable!("only community actions reach here"),
    }
}

fn fetch(s: &mut App) -> Result<String, String> {
    if s.community.is_fetching() {
        return Err("Already downloading the community data".into());
    }
    let off = &s.settings.prefs.databases_off;
    let wanted: Vec<Database> = Database::ALL
        .into_iter()
        .filter(|d| !off.contains(d))
        .collect();
    if wanted.is_empty() {
        return Err("Both community databases are off: turn one on to download it".into());
    }
    let source = s.community.source.clone();
    let dir = s.community.dir.clone();
    let game = s.mods.current_game();
    let job = move || Fetched {
        rules: wanted
            .contains(&Database::Rules)
            .then(|| source.rules(dir.as_deref().map(core::file_in).as_deref())),
        works_on: wanted.contains(&Database::WorksOn).then(|| {
            let to = dir.as_deref().map(|d| core::works_on_file(d, &game));
            source.works_on(&game, to.as_deref())
        }),
    };
    match &s.waker {
        Some(waker) => {
            let (tx, rx) = channel();
            let waker = waker.clone();
            std::thread::spawn(move || {
                let _ = tx.send(job());
                waker();
            });
            s.community.fetching = Some(rx);
            Ok("Downloading community data…".into())
        }
        None => Ok(landed(s, job())),
    }
}

fn landed(s: &mut App, fetched: Fetched) -> String {
    let at = now();
    let mut failed = Vec::new();
    let mut got = Vec::new();
    if let Some(rules) = fetched.rules {
        match rules {
            Ok(data) => {
                got.push(format!(
                    "rules for {} mods",
                    crate::ui::logs::thousands(data.len())
                ));
                s.community.rules = Some(Held {
                    data,
                    at,
                    from_rimstack: false,
                });
                s.sort = None;
            }
            Err(why) => failed.push(format!("community rules: {why}")),
        }
    }
    if let Some(works_on) = fetched.works_on {
        match works_on {
            Ok(data) => {
                got.push(format!(
                    "{} mods known to work on {}",
                    crate::ui::logs::thousands(data.len()),
                    s.mods.current_game()
                ));
                s.community.works_on = Some(Held {
                    data,
                    at,
                    from_rimstack: false,
                });
            }
            Err(why) => failed.push(format!("works-on list: {why}")),
        }
    }
    apply(s);
    s.community.problem = (!failed.is_empty()).then(|| failed.join("; "));
    match (got.is_empty(), &s.community.problem) {
        (_, None) => format!("Community data downloaded: {}", got.join(", ")),
        (true, Some(why)) => format!("Couldn't download the community data ({why})"),
        (false, Some(why)) => format!("Downloaded {}, but not the {why}", got.join(", ")),
    }
}

/// Lands a finished read or fetch; true when something changed on screen.
pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    if let Some(rx) = &s.community.reading
        && let Ok(read) = rx.try_recv()
    {
        s.community.reading = None;
        s.community.landed_read(read);
        apply(s);
        changed = true;
    }
    if let Some(rx) = &s.community.fetching
        && let Ok(fetched) = rx.try_recv()
    {
        s.community.fetching = None;
        s.notice = landed(s, fetched);
        changed = true;
    }
    if let Some(why) = s.yours.poll() {
        s.notice = why;
        changed = true;
    }
    changed
}

/// The databases in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let off = &s.settings.prefs.databases_off;
    let one = |db: Database| {
        serde_json::json!({
            "database": db, "on": !off.contains(&db), "summary": s.community.summary(db),
        })
    };
    serde_json::json!({
        "databases": Database::ALL.map(one),
        "fetching": s.community.is_fetching(),
        "problem": s.community.problem,
        "kept_in": s.community.dir,
        "advisories_excused": s.mods.works_on_len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advisories(s: &App) -> usize {
        s.mods.problems().iter().filter(|p| p.is_advisory()).count()
    }

    #[test]
    fn nothing_is_fetched_until_asked_and_the_works_on_list_excuses_advisories() {
        let mut s = App::demo();
        assert!(s.community.rules.is_none() && s.community.works_on.is_none());
        let before = advisories(&s);
        assert!(before > 3, "control: made-up mods are outdated");

        s.apply(&Action::CommunityFetch).unwrap();
        assert!(
            s.notice.starts_with("Community data downloaded"),
            "{}",
            s.notice
        );
        assert!(
            s.community
                .rules
                .as_ref()
                .is_some_and(|h| h.data.len() == 1)
        );
        let listed = s.community.works_on.as_ref().unwrap().data.len();
        assert!(listed > 0);
        assert_eq!(advisories(&s), before - listed);

        // Off: every outdated mod is an advisory again, and Sort ignores the community.
        let off = Action::DatabaseToggle {
            database: Database::WorksOn,
            on: false,
        };
        s.apply(&off).unwrap();
        assert_eq!(advisories(&s), before);
        assert!(s.settings.prefs.databases_off.contains(&Database::WorksOn));
        s.apply(&Action::DatabaseToggle {
            database: Database::WorksOn,
            on: true,
        })
        .unwrap();
        assert_eq!(advisories(&s), before - listed);
    }

    #[test]
    fn community_rules_move_a_mod_in_sort_only_while_on() {
        let mut s = App::demo();
        let moves = |s: &mut App| {
            let _ = s.apply(&Action::Sort);
            let n = s.sort.as_ref().map_or(0, |p| p.moves.len());
            let community = s.sort.as_ref().is_some_and(|p| {
                p.moves
                    .iter()
                    .any(|m| m.group.to_lowercase().contains("community"))
            });
            let _ = s.apply(&Action::SortCancel);
            (n, community)
        };
        let (plain, community) = moves(&mut s);
        assert!(!community);
        s.apply(&Action::CommunityFetch).unwrap();
        let (with, community) = moves(&mut s);
        assert!(community && with > plain, "{plain} then {with}");
        s.apply(&Action::DatabaseToggle {
            database: Database::Rules,
            on: false,
        })
        .unwrap();
        assert_eq!(moves(&mut s), (plain, false));
    }

    #[test]
    fn a_fetch_needs_a_database_on_and_says_why_it_failed() {
        let mut s = App::demo();
        for database in Database::ALL {
            s.apply(&Action::DatabaseToggle {
                database,
                on: false,
            })
            .unwrap();
        }
        let why = s.apply(&Action::CommunityFetch).unwrap_err();
        assert!(why.contains("off"), "{why}");

        let mut s = App::demo();
        s.community = CommunityData::with(Arc::new(Unavailable("no network here".into())));
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(s.notice.contains("no network here"), "{}", s.notice);
        assert!(s.community.problem.is_some());
    }

    #[test]
    fn fetched_files_are_kept_in_rimhub_s_folder_and_rimstack_s_are_read_meanwhile() {
        let tmp = tempfile::tempdir().unwrap();
        let (own, theirs) = (tmp.path().join("RimHub"), tmp.path().join("RimStack"));
        let s = App::demo();
        let fake = Fake::for_mods(&s.mods);
        // RimStack has a copy; RimHub has none yet.
        fake.rules(Some(&core::file_in(&theirs))).unwrap();
        let mut data = CommunityData::with(Arc::new(Fake::for_mods(&s.mods)));
        data.dir = Some(own.clone());
        data.rimstack = Some(theirs.clone());
        data.read("1.6", None);
        assert!(data.rules.as_ref().is_some_and(|h| h.from_rimstack));
        assert!(data.works_on.is_none());

        let mut s = App::demo();
        s.community = data;
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(core::file_in(&own).is_file());
        assert!(core::works_on_file(&own, "1.6").is_file());
        assert!(
            !core::works_on_file(&theirs, "1.6").exists(),
            "never writes RimStack's"
        );
        let mut again = CommunityData::with(Arc::new(Unavailable(String::new())));
        again.dir = Some(own);
        again.rimstack = Some(theirs);
        again.read("1.6", None);
        assert!(again.rules.as_ref().is_some_and(|h| !h.from_rimstack));
        assert_eq!(
            again.works_on.map(|h| h.data),
            s.community.works_on.map(|h| h.data)
        );
    }
}
