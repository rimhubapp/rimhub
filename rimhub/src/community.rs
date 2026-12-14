//! Community data, the four databases RimStack uses:
//! - RimSort's `communityRules.json`: load-order rules players wrote, which Sort follows.
//! - NoVersionWarning's "works on 1.x" list: mods that run on this game version without listing
//!   it, which get no advisory.
//! - Use This Instead's replacements: maintained versions of abandoned mods, suggested in Issues
//!   and Details (by the old mod's Workshop id).
//! - RimSort's Steam Workshop database, kept as names: what a mod that isn't installed is called
//!   and its Workshop id, so a missing requirement has a name and can be fetched.
//!
//! All are downloaded only when the player asks, never shipped, and each can be switched off in
//! Settings (`Prefs::databases_off`).
//!
//! **Where they live.** `<data>/RimHub` (`brand::FOLDER`): `communityRules.json`,
//! `worksOn-<game>.xml`, `replacements.json.gz` and `workshopNames.tsv`, the names
//! `rimstack_core` gives them, so the files are RimStack's own format. RimHub writes only its
//! own folder; until it has downloaded a file, the copy RimStack keeps in `<data>/RimStack` is
//! read instead (and RimSort's own replacements list in `<data>/RimSort`, as RimStack reads it),
//! so a RimStack or RimSort player starts with what they already have.
//!
//! **Network.** This is, beside the updater, the only thing RimHub fetches, and only on
//! `community_fetch`. The fetch runs on a thread that wakes the window; `poll` lands it. Made-up
//! mods get made-up data (`Fake`, no network); an installed game headless gets none, so a test
//! or `--snap` never reaches the internet.

use crate::language::tr;
use crate::{tr, tr_count, tr_n};
use rimstack_core::base::translate::named;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{SystemTime, UNIX_EPOCH};

use rimstack_core::mods::community::{self as core, Community};
use rimstack_core::rimworld::workshopdb::{self, Names};
use rimstack_core::sources::replacements::{self, Replacement};
use rune::Waker;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::model::{Mods, Side, rule_key};
use crate::players::{self, Aggregate, Reply};

/// Use This Instead's list, keyed by the replaced mod's Workshop id.
pub type Replacements = HashMap<String, Replacement>;

const NO_FOLDER: &str = named("There's no folder to keep community data in");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Database {
    /// RimSort's community rules, for Sort.
    Rules,
    /// NoVersionWarning's list, for the version advisories.
    WorksOn,
    /// Use This Instead's replacements for abandoned mods, for Issues and Details.
    Replacements,
    /// The Steam Workshop database's names, for mods that aren't installed.
    Names,
    /// What other players say works on this game version (RimHub's reports server). Off until
    /// the player turns it on, and it needs the server's address (`Prefs::reports_url`).
    Reports,
}

impl Database {
    pub const ALL: [Database; 5] = [
        Database::Rules,
        Database::WorksOn,
        Database::Replacements,
        Database::Names,
        Database::Reports,
    ];

    /// The databases that start switched off.
    pub const OFF_AT_START: [Database; 1] = [Database::Reports];

    pub fn key(self) -> &'static str {
        match self {
            Database::Rules => "rules",
            Database::WorksOn => "works-on",
            Database::Replacements => "replacements",
            Database::Names => "names",
            Database::Reports => "reports",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Database::Rules => named("Community rules"),
            Database::WorksOn => named("Works-on list"),
            Database::Replacements => named("Replacements"),
            Database::Names => named("Workshop names"),
            Database::Reports => named("Player answers"),
        }
    }
}

/// Where the data comes from: the internet, made up, or nowhere.
pub trait Source: Send + Sync {
    /// The rules, kept at `to` when given (a file that doesn't read never replaces a good one).
    fn rules(&self, to: Option<&Path>) -> Result<Community, String>;
    /// The folded package IDs known to work on `game` ("1.6"), kept at `to` when given.
    fn works_on(&self, game: &str, to: Option<&Path>) -> Result<HashSet<String>, String>;
    /// Use This Instead's replacements, kept at `to` when given.
    fn replacements(&self, to: Option<&Path>) -> Result<Replacements, String>;
    /// The Workshop's names by package ID, kept at `to` when given.
    fn names(&self, to: Option<&Path>) -> Result<Names, String>;
    /// What players say about the installed mods, kept in the folder `to` when given. A file
    /// that doesn't read never replaces a good kept one.
    fn reports(&self, ask: &Ask, to: Option<&Path>) -> Result<Reply, String>;
}

/// What a reports fetch needs to know.
#[derive(Clone, Debug)]
pub struct Ask {
    /// The reports server (`Prefs::reports_url`), possibly empty.
    pub server: String,
    pub game: String,
    /// The installed mods' `rule_key`s: the only figures kept in memory.
    pub keep: Arc<HashSet<String>>,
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

    fn replacements(&self, to: Option<&Path>) -> Result<Replacements, String> {
        replacements::download(to.ok_or(crate::language::tr(NO_FOLDER))?)
            .map_err(|why| why.to_string())
    }

    /// The whole Workshop database (tens of megabytes), boiled down to names; core also keeps
    /// the search index the same download carries, beside it.
    fn names(&self, to: Option<&Path>) -> Result<Names, String> {
        workshopdb::download(to.ok_or(crate::language::tr(NO_FOLDER))?)
            .map_err(|why| why.to_string())
    }

    fn reports(&self, ask: &Ask, to: Option<&Path>) -> Result<Reply, String> {
        let to = to.map(|dir| players::file_in(dir, &ask.game));
        players::fetch(&ask.server, &ask.game, to.as_deref(), Some(&ask.keep))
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

    fn replacements(&self, _: Option<&Path>) -> Result<Replacements, String> {
        Err(self.0.clone())
    }

    fn names(&self, _: Option<&Path>) -> Result<Names, String> {
        Err(self.0.clone())
    }

    fn reports(&self, _: &Ask, _: Option<&Path>) -> Result<Reply, String> {
        Err(self.0.clone())
    }
}

/// Made-up data about the made-up mods, in the real files' formats: no network.
pub struct Fake {
    rules: String,
    works_on: String,
    /// Use This Instead's JSON (the real file is it gzipped).
    replacements: String,
    names: Names,
    /// The player answers' JSON, for the game the made-up mods are for.
    reports: String,
}

/// The made-up missing requirement (`deps`' demo), and the made-up Workshop item its name comes
/// from: package ID, Workshop id, name.
pub const MADE_UP_MISSING: (&str, &str, &str) = (
    "madeup.missing_framework",
    "3500000099",
    "Missing Framework (Continued)",
);

impl Fake {
    /// A rule between two neighbours of one category, the later to load first, a third of the
    /// outdated active mods on the works-on list, replacements for two active mods, and a name
    /// for the made-up missing requirement.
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
        // Made-up mods have no Workshop id: the list names them by `rule_key`, as
        // `replacement_key` looks them up.
        let replaced: Vec<serde_json::Value> = active
            .iter()
            .filter_map(|&u| get(u))
            .skip(2)
            .step_by(5)
            .take(2)
            .enumerate()
            .map(|(i, m)| {
                serde_json::json!({
                    "oldWorkshopId": rule_key(m), "oldName": m.name,
                    "newWorkshopId": format!("350000000{}", i + 1),
                    "newName": format!("{} (Continued)", m.name),
                    "newAuthor": "Made-up Maintainer", "newVersions": ["1.5", "1.6"],
                })
            })
            .collect();
        let replacements = serde_json::json!({ "rules": replaced }).to_string();
        let reports = made_up_reports(mods);
        let (id, workshop_id, name) = MADE_UP_MISSING;
        let names = Names::from([(
            id.to_owned(),
            workshopdb::Item {
                workshop_id: workshop_id.into(),
                name: name.into(),
            },
        )]);
        Fake {
            rules,
            works_on,
            replacements,
            names,
            reports,
        }
    }
}

/// Canned player answers for the made-up mods, in the server's format: a mod the works-on list
/// names that players say is broken, ones outdated with a high, a middle and a low figure, one
/// under the threshold (a real server never sends it; a client must still hide it), and ones that
/// list the game with a low and with a high figure.
fn made_up_reports(mods: &Mods) -> String {
    let active = mods.list(Side::Active);
    let (old, current): (Vec<_>, Vec<_>) = active
        .iter()
        .filter_map(|&u| mods.get(u))
        .partition(|m| mods.is_outdated(&m.latest_game));
    let mut figures = serde_json::Map::new();
    let mut put = |m: Option<&&rimstack_core::mods::list::Mod>, overall, recent, version| {
        if let Some(m) = m {
            let mut versions = serde_json::Map::new();
            if let (Some(key), Some(bucket)) = (crate::reports::clean_version(&m.version), version)
            {
                versions.insert(key, bucket);
            }
            figures.insert(
                rule_key(m),
                serde_json::json!({ "overall": overall, "recent": recent, "versions": versions }),
            );
        }
    };
    let dated = |yes, total, day| serde_json::json!([yes, total, day]);
    let dec = |yes, total| dated(yes, total, "2026-12-03");
    let sep = |yes, total| dated(yes, total, "2026-09-02");
    // `Fake::for_mods` puts every third outdated mod on the works-on list, the first included.
    put(old.first(), dec(6, 17), Some(dec(5, 13)), Some(dec(5, 13)));
    put(
        old.get(1),
        dec(10, 32),
        Some(dec(10, 16)),
        Some(dec(10, 12)),
    );
    put(old.get(2), dec(6, 15), Some(dec(5, 9)), Some(dec(1, 2)));
    put(old.get(3), sep(9, 10), None, None);
    put(old.get(4), sep(1, 2), None, None);
    put(old.get(5), sep(1, 8), None, None);
    put(current.first(), dec(3, 10), Some(dec(3, 10)), None);
    put(current.get(1), dec(11, 12), Some(dec(11, 12)), None);
    serde_json::json!({
        "schema": players::SCHEMA, "game": mods.current_game(),
        "generated": "2026-12-10T14:03:00Z", "min_answers": players::MIN_ANSWERS,
        "recent_days": 90,
        "mods": figures,
    })
    .to_string()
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

    /// Never kept: the real file is gzipped, and made-up data lives for the run only anyway.
    fn replacements(&self, _: Option<&Path>) -> Result<Replacements, String> {
        replacements::parse(&self.replacements).map_err(|why| why.to_string())
    }

    fn names(&self, to: Option<&Path>) -> Result<Names, String> {
        if let Some(to) = to {
            workshopdb::store(&self.names, to).map_err(|why| why.to_string())?;
        }
        Ok(self.names.clone())
    }

    /// Never kept: made-up data lives for the run only.
    fn reports(&self, ask: &Ask, _: Option<&Path>) -> Result<Reply, String> {
        players::parse(self.reports.as_bytes(), &ask.game, Some(&ask.keep)).map(Reply::Fresh)
    }
}

/// One database's data, when there is some.
#[derive(Clone, Debug, PartialEq)]
pub struct Held<T> {
    pub data: T,
    /// Seconds since 1970: downloaded (or the kept file written).
    pub at: u64,
    /// Whose copy was read, when it isn't RimHub's own: "RimStack's" or "RimSort's".
    pub from: Option<&'static str>,
}

/// A fetch's answer, one per database asked.
struct Fetched {
    rules: Option<Result<Community, String>>,
    works_on: Option<Result<HashSet<String>, String>>,
    replacements: Option<Result<Replacements, String>>,
    names: Option<Result<Names, String>>,
    reports: Option<Result<Reply, String>>,
}

/// The kept files, read at start.
struct Read {
    rules: Option<Held<Community>>,
    works_on: Option<Held<HashSet<String>>>,
    replacements: Option<Held<Arc<Replacements>>>,
    names: Option<Held<Arc<Names>>>,
    reports: Option<Held<Arc<Aggregate>>>,
}

pub struct CommunityData {
    /// RimHub's folder (`<data>/RimHub`); `None` keeps what's fetched for this run only.
    pub dir: Option<PathBuf>,
    /// RimStack's folder, read only.
    pub rimstack: Option<PathBuf>,
    /// RimSort's folder (`<data>/RimSort`), read only: its replacements list.
    pub rimsort: Option<PathBuf>,
    source: Arc<dyn Source>,
    pub rules: Option<Held<Community>>,
    pub works_on: Option<Held<HashSet<String>>>,
    /// Shared with `Mods` and the views without a copy: both can be large.
    pub replacements: Option<Held<Arc<Replacements>>>,
    pub names: Option<Held<Arc<Names>>>,
    /// What players say about the installed mods; only theirs are held.
    pub reports: Option<Held<Arc<Aggregate>>>,
    /// Why the last fetch failed, until one works.
    pub problem: Option<String>,
    /// The fetch under way was a background refresh.
    quiet: bool,
    fetching: Option<Receiver<Fetched>>,
    reading: Option<Receiver<Read>>,
}

impl Default for CommunityData {
    fn default() -> Self {
        CommunityData::with(Arc::new(Unavailable(
            tr("Community data downloads only in the window").into(),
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

/// RimSort's data folder, beside RimHub's (where RimStack finds it beside its own).
pub fn rimsort_dir(own: &Path) -> Option<PathBuf> {
    Some(own.parent()?.join("RimSort"))
}

/// Where RimSort keeps Use This Instead's list.
fn rimsort_replacements(rimsort: &Path) -> PathBuf {
    rimsort.join("dbs/UseThisInstead/replacements.json.gz")
}

/// Blocks on the disk: RimHub's files first, RimStack's when RimHub has none (and RimSort's
/// replacements after both). `dirs`: RimHub's, RimStack's, RimSort's.
fn read_all(dirs: [Option<PathBuf>; 3], game: &str, keep: &HashSet<String>) -> Read {
    let [own, rimstack, rimsort] = dirs;
    let dirs = [(own, None), (rimstack, Some("RimStack's"))];
    let dirs: Vec<(PathBuf, Option<&'static str>)> = dirs
        .into_iter()
        .filter_map(|(d, theirs)| Some((d?, theirs)))
        .collect();
    let rules = dirs.iter().find_map(|(dir, theirs)| {
        let file = core::file_in(dir);
        let data = core::read(&file).ok()??;
        Some(Held {
            data,
            at: written(&file),
            from: *theirs,
        })
    });
    let works_on = dirs.iter().find_map(|(dir, theirs)| {
        let file = core::works_on_file(dir, game);
        file.is_file().then(|| Held {
            data: core::read_works_on(&file),
            at: written(&file),
            from: *theirs,
        })
    });
    let mut lists: Vec<(PathBuf, Option<&'static str>)> = dirs
        .iter()
        .map(|(dir, theirs)| (replacements::file_in(dir), *theirs))
        .collect();
    lists.extend(rimsort.map(|d| (rimsort_replacements(&d), Some("RimSort's"))));
    // An unreadable list reads as none, so the next copy is tried.
    let replacements = lists.into_iter().find_map(|(file, theirs)| {
        let data = replacements::read(&file);
        (!data.is_empty()).then(|| Held {
            data: Arc::new(data),
            at: written(&file),
            from: theirs,
        })
    });
    let names = dirs.iter().find_map(|(dir, theirs)| {
        let file = workshopdb::file_in(dir);
        let data = workshopdb::read(&file);
        (!data.is_empty()).then(|| Held {
            data: Arc::new(data),
            at: written(&file),
            from: *theirs,
        })
    });
    // Only RimHub's own copy: RimStack and RimSort keep none.
    let reports = dirs.first().and_then(|(dir, theirs)| {
        let file = players::file_in(dir, game);
        let (data, _) = players::read_kept(&file, game, Some(keep))?;
        Some(Held {
            data: Arc::new(data),
            at: written(&file),
            from: *theirs,
        })
    });
    Read {
        rules,
        works_on,
        replacements,
        names,
        reports,
    }
}

impl CommunityData {
    pub fn with(source: Arc<dyn Source>) -> CommunityData {
        CommunityData {
            dir: None,
            rimstack: None,
            rimsort: None,
            source,
            rules: None,
            works_on: None,
            replacements: None,
            names: None,
            reports: None,
            problem: None,
            quiet: false,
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
    pub fn read(&mut self, game: &str, keep: HashSet<String>, waker: Option<&Waker>) {
        let dirs = [
            self.dir.clone(),
            self.rimstack.clone(),
            self.rimsort.clone(),
        ];
        if dirs.iter().all(Option::is_none) {
            return;
        }
        let game = game.to_owned();
        match waker {
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(read_all(dirs, &game, &keep));
                    waker();
                });
                self.reading = Some(rx);
            }
            None => self.landed_read(read_all(dirs, &game, &keep)),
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
        if self.replacements.is_none() {
            self.replacements = read.replacements;
        }
        if self.names.is_none() {
            self.names = read.names;
        }
        if self.reports.is_none() {
            self.reports = read.reports;
        }
    }

    /// The player answers in use: downloaded and switched on, or none.
    fn players(&self, off: &[Database]) -> Arc<Aggregate> {
        match (&self.reports, off.contains(&Database::Reports)) {
            (Some(held), false) => held.data.clone(),
            _ => Arc::default(),
        }
    }

    /// Whether the kept player answers were checked within the last six hours.
    pub fn reports_fresh(&self) -> bool {
        self.reports
            .as_ref()
            .is_some_and(|h| now().saturating_sub(h.at) < players::REFRESH_SECS)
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

    /// Whether a database has data, downloaded or read.
    pub fn has(&self, db: Database) -> bool {
        match db {
            Database::Rules => self.rules.is_some(),
            Database::WorksOn => self.works_on.is_some(),
            Database::Replacements => self.replacements.is_some(),
            Database::Names => self.names.is_some(),
            Database::Reports => self.reports.is_some(),
        }
    }

    /// What one database holds, for Settings: "1,204 mods · updated 2026-12-01".
    pub fn summary(&self, db: Database) -> Option<String> {
        type Said = (usize, u64, Option<&'static str>);
        fn of<T>(held: &Option<Held<T>>, len: impl Fn(&T) -> usize) -> Option<Said> {
            held.as_ref().map(|h| (len(&h.data), h.at, h.from))
        }
        let (count, at, theirs) = match db {
            Database::Rules => of(&self.rules, Community::len),
            Database::WorksOn => of(&self.works_on, HashSet::len),
            Database::Replacements => of(&self.replacements, |d| d.len()),
            Database::Names => of(&self.names, |d| d.len()),
            Database::Reports => of(&self.reports, |d| d.len()),
        }?;
        let from = theirs.map_or(String::new(), |who| crate::tr!(" · {} copy", who));
        let n = crate::ui::logs::thousands(count);
        let about = match db {
            Database::Rules => crate::tr_count!(count, "Rules for {} mod", "Rules for {} mods", n),
            Database::WorksOn => crate::tr_count!(count, "{} mod", "{} mods", n),
            Database::Replacements => crate::tr_count!(
                count,
                "Replacements for {} mod",
                "Replacements for {} mods",
                n
            ),
            Database::Names => crate::tr_count!(count, "{} Workshop name", "{} Workshop names", n),
            Database::Reports => {
                crate::tr_count!(count, "Answers for {} mod", "Answers for {} mods", n)
            }
        };
        Some(crate::tr!(
            "{} · updated {}{}",
            about,
            crate::info::date(at),
            from
        ))
    }

    /// The replacements Issues and Details suggest: downloaded and switched on.
    pub fn replacements_on(&self, off: &[Database]) -> Option<&Replacements> {
        let on = !off.contains(&Database::Replacements);
        self.replacements
            .as_ref()
            .filter(|_| on)
            .map(|h| h.data.as_ref())
    }
}

/// The works-on list and the Workshop names in use reach the rows and Issues.
pub fn apply(s: &mut App) {
    let off = &s.settings.prefs.databases_off;
    let trusted = s.community.trusted(off);
    let names = match (&s.community.names, off.contains(&Database::Names)) {
        (Some(held), false) => held.data.clone(),
        _ => Arc::default(),
    };
    let players = s.community.players(off);
    s.mods.set_works_on(trusted);
    s.mods.set_players(players);
    s.mods.set_workshop_names(names);
}

/// The `replacements` scene's list: enough made-up replacements to scroll, one of them long.
pub fn made_up_many(s: &mut App) {
    let rules: Vec<serde_json::Value> = [Side::Active, Side::Inactive]
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter().copied())
        .filter_map(|u| s.mods.get(u))
        .step_by(3)
        .take(30)
        .enumerate()
        .map(|(i, m)| {
            let new = match i {
                1 => format!(
                    "{}: the Community Maintained Edition, now with every old patch",
                    m.name
                ),
                _ => format!("{} (Continued)", m.name),
            };
            serde_json::json!({
                "oldWorkshopId": rule_key(m), "oldName": m.name,
                "newWorkshopId": format!("35000001{i:02}"), "newName": new,
                "newAuthor": "Made-up Maintainer", "newVersions": ["1.5", "1.6"],
            })
        })
        .collect();
    let list = serde_json::json!({ "rules": rules }).to_string();
    if let (Ok(data), Some(held)) = (
        replacements::parse(&list),
        s.community.replacements.as_mut(),
    ) {
        held.data = Arc::new(data);
    }
}

/// The id the replacements list knows a mod by: an installed Workshop mod's item id (its
/// folder), or a made-up mod's `rule_key`. Local and Git mods have none.
pub fn replacement_key(s: &App, uid: u32) -> Option<String> {
    let m = s.mods.get(uid)?;
    match (&s.game, m.installed) {
        (None, _) => Some(rule_key(m)),
        (Some(game), Some(at)) if m.workshop => Some(game.library.get(at)?.folder.clone()),
        _ => None,
    }
}

/// The newer mod suggested instead of `uid`, unless the database is off or you ignored it.
pub fn replacement(s: &App, uid: u32) -> Option<&Replacement> {
    let list = s
        .community
        .replacements_on(&s.settings.prefs.databases_off)?;
    let key = replacement_key(s, uid)?;
    if s.settings.prefs.replacements_ignored.contains(&key) {
        return None;
    }
    list.get(&key)
}

/// Active mods with a replacement suggested, in load order: what Issues lists.
pub fn replaced(s: &App) -> Vec<u32> {
    let none = s
        .community
        .replacements_on(&s.settings.prefs.databases_off)
        .is_none_or(|r| r.is_empty());
    if none {
        return Vec::new();
    }
    s.mods
        .list(Side::Active)
        .iter()
        .copied()
        .filter(|&u| replacement(s, u).is_some())
        .collect()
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
            crate::language::tr(
                "Community data downloads only in the window: headless runs never use the network",
            )
            .into(),
        )));
        return;
    }
    let (own, rimstack) = default_dirs();
    s.community = CommunityData::with(Arc::new(Web));
    s.community.rimsort = own.as_deref().and_then(rimsort_dir);
    s.community.dir = own;
    s.community.rimstack = rimstack;
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::CommunityFetch => fetch(s),
        Action::ReplacementOpen { name } => {
            let uid = s
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
            let new = replacement(s, uid)
                .ok_or_else(|| tr!("No replacement is suggested for {}", name))?
                .clone();
            if s.game.is_none() {
                return Err(tr!("{} is made up: it has no Workshop page", new.name));
            }
            let page = crate::info::workshop_page(&new.workshop_id);
            s.opening.push(crate::info::Opening::Page(page));
            Ok(tr!("Opened the Workshop page of {}", new.name))
        }
        Action::ReplacementIgnore { name: None } => {
            let ignored = &mut s.settings.prefs.replacements_ignored;
            if ignored.is_empty() {
                return Err(tr("No replacement is ignored").into());
            }
            let n = ignored.len();
            ignored.clear();
            s.settings.changed();
            Ok(tr_n!(
                n,
                "Replacements are suggested again for {} mod",
                "Replacements are suggested again for {} mods"
            ))
        }
        Action::ReplacementIgnore { name: Some(name) } => {
            let uid = s
                .find(name)
                .ok_or_else(|| tr!("no mod is named {}", format!("{name:?}")))?;
            let new = replacement(s, uid)
                .ok_or_else(|| tr!("No replacement is suggested for {}", name))?
                .name
                .clone();
            let key = replacement_key(s, uid).unwrap_or_default();
            let old = s.mods.get(uid).map_or("", |m| m.name.as_str()).to_owned();
            s.settings.prefs.replacements_ignored.push(key);
            s.settings.changed();
            Ok(tr!("{} won't be suggested for {} again", new, old))
        }
        Action::DatabaseToggle { database, on } => {
            let off = &mut s.settings.prefs.databases_off;
            let was_on = !off.contains(database);
            if was_on == *on {
                return Ok(tr!(
                    "{} is already {}",
                    tr(database.title()),
                    if *on { tr("on") } else { tr("off") }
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
                (Database::Rules, true) => tr("Community rules on: Sort follows them").into(),
                (Database::Rules, false) => tr("Community rules off: Sort ignores them").into(),
                (Database::WorksOn, true) => {
                    tr("Works-on list on: mods it names get no version advisory").into()
                }
                (Database::WorksOn, false) => {
                    tr("Works-on list off: every mod not listing this game is an advisory").into()
                }
                (Database::Replacements, true) => tr(
                    "Replacements on: Issues and Details suggest newer versions of abandoned mods",
                )
                .into(),
                (Database::Replacements, false) => {
                    tr("Replacements off: no newer versions are suggested").into()
                }
                (Database::Names, true) => {
                    tr("Workshop names on: mods that aren't installed show their Workshop name")
                        .into()
                }
                (Database::Names, false) => {
                    tr("Workshop names off: mods that aren't installed show their package ID")
                        .into()
                }
                (Database::Reports, true) => {
                    tr("Player answers on: rows show how many players say a mod works").into()
                }
                (Database::Reports, false) => {
                    tr("Player answers off: no figures from other players").into()
                }
            })
        }
        _ => unreachable!("only community actions reach here"),
    }
}

fn fetch(s: &mut App) -> Result<String, String> {
    if s.community.is_fetching() {
        return Err(tr("Already downloading the community data").into());
    }
    let off = &s.settings.prefs.databases_off;
    let wanted: Vec<Database> = Database::ALL
        .into_iter()
        .filter(|d| !off.contains(d))
        .collect();
    if wanted.is_empty() {
        return Err(tr("Every community database is off: turn one on to download it").into());
    }
    start(s, wanted, false)
}

/// Fetches `wanted` on a thread (in place without a window). `quiet`: a background refresh, which
/// says nothing in the status bar when it lands.
fn start(s: &mut App, wanted: Vec<Database>, quiet: bool) -> Result<String, String> {
    let source = s.community.source.clone();
    let dir = s.community.dir.clone();
    let game = s.mods.current_game();
    let ask = Ask {
        server: s.settings.prefs.reports_url.trim().to_owned(),
        game: game.clone(),
        keep: Arc::new(s.mods.installed_keys()),
    };
    s.community.quiet = quiet;
    let job = move || Fetched {
        rules: wanted
            .contains(&Database::Rules)
            .then(|| source.rules(dir.as_deref().map(core::file_in).as_deref())),
        works_on: wanted.contains(&Database::WorksOn).then(|| {
            let to = dir.as_deref().map(|d| core::works_on_file(d, &game));
            source.works_on(&game, to.as_deref())
        }),
        replacements: wanted.contains(&Database::Replacements).then(|| {
            let to = dir.as_deref().map(replacements::file_in);
            source.replacements(to.as_deref())
        }),
        names: wanted.contains(&Database::Names).then(|| {
            let to = dir.as_deref().map(workshopdb::file_in);
            source.names(to.as_deref())
        }),
        reports: wanted
            .contains(&Database::Reports)
            .then(|| source.reports(&ask, dir.as_deref())),
    };
    match &s.waker {
        Some(waker) => {
            let (tx, rx) = channel();
            let waker = waker.clone();
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                let _ = tx.send(job());
                waker();
            });
            s.community.fetching = Some(rx);
            Ok(tr("Downloading community data…").into())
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
                got.push(tr!(
                    "rules for {} mods",
                    crate::ui::logs::thousands(data.len())
                ));
                s.community.rules = Some(Held {
                    data,
                    at,
                    from: None,
                });
                s.sort = None;
            }
            Err(why) => failed.push(tr!("community rules: {}", why)),
        }
    }
    if let Some(works_on) = fetched.works_on {
        match works_on {
            Ok(data) => {
                got.push(tr!(
                    "{} mods known to work on {}",
                    crate::ui::logs::thousands(data.len()),
                    s.mods.current_game()
                ));
                s.community.works_on = Some(Held {
                    data,
                    at,
                    from: None,
                });
            }
            Err(why) => failed.push(tr!("works-on list: {}", why)),
        }
    }
    if let Some(replacements) = fetched.replacements {
        match replacements {
            Ok(data) => {
                got.push(tr!(
                    "replacements for {} mods",
                    crate::ui::logs::thousands(data.len())
                ));
                s.community.replacements = Some(Held {
                    data: Arc::new(data),
                    at,
                    from: None,
                });
            }
            Err(why) => failed.push(tr!("replacements: {}", why)),
        }
    }
    if let Some(names) = fetched.names {
        match names {
            Ok(data) => {
                got.push(tr!(
                    "{} Workshop names",
                    crate::ui::logs::thousands(data.len())
                ));
                s.community.names = Some(Held {
                    data: Arc::new(data),
                    at,
                    from: None,
                });
            }
            Err(why) => failed.push(tr!("Workshop names: {}", why)),
        }
    }
    if let Some(reports) = fetched.reports {
        match reports {
            Ok(Reply::Fresh(data) | Reply::Same(data)) => {
                got.push(tr_count!(
                    data.len(),
                    "answers for {} mod",
                    "answers for {} mods",
                    crate::ui::logs::thousands(data.len())
                ));
                // The same figures keep the same copy, so the rows aren't rebuilt for nothing.
                let held = match s.community.reports.take() {
                    Some(held) if *held.data == data => held.data,
                    _ => Arc::new(data),
                };
                s.community.reports = Some(Held {
                    data: held,
                    at,
                    from: None,
                });
            }
            Err(why) => failed.push(tr!("player answers: {}", why)),
        }
    }
    apply(s);
    s.community.problem = (!failed.is_empty()).then(|| failed.join("; "));
    match (got.is_empty(), &s.community.problem) {
        (_, None) => tr!("Community data downloaded: {}", got.join(", ")),
        (true, Some(why)) => tr!("Couldn't download the community data ({})", why),
        (false, Some(why)) => tr!("Downloaded {}, but not the {}", got.join(", "), why),
    }
}

/// Asks the server for the player answers again when the kept ones are over six hours old (or
/// there are none): in the window, with the database on and a server set. A player's own request
/// (`community_fetch`) never waits for the six hours.
pub fn refresh_reports(s: &mut App) {
    let on = !s.settings.prefs.databases_off.contains(&Database::Reports);
    let server = !s.settings.prefs.reports_url.trim().is_empty();
    if s.waker.is_some()
        && s.game.is_some()
        && on
        && server
        && !s.community.is_fetching()
        && !s.community.reports_fresh()
    {
        let _ = start(s, vec![Database::Reports], true);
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
        refresh_reports(s);
    }
    if let Some(rx) = &s.community.fetching
        && let Ok(fetched) = rx.try_recv()
    {
        s.community.fetching = None;
        let said = landed(s, fetched);
        // A refresh nobody asked for speaks only when it failed.
        if !s.community.quiet || s.community.problem.is_some() {
            s.notice = said;
        }
        changed = true;
    }
    if let Some(why) = s.yours.poll() {
        s.notice = why;
        changed = true;
    }
    if let Some(said) = crate::yours::poll_import(s) {
        s.notice = said;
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
        "workshop_names_in_use": s.mods.workshop_names_len(),
        "player_figures": s.mods.players_len(),
        "replaced_active": replaced(s).into_iter().filter_map(|u| {
            let new = replacement(s, u)?;
            Some(serde_json::json!({ "uid": u, "by": new.name, "workshop_id": new.workshop_id }))
        }).collect::<Vec<_>>(),
        "replacements_ignored": s.settings.prefs.replacements_ignored,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advisories(s: &App) -> usize {
        s.mods.problems().iter().filter(|p| p.is_advisory()).count()
    }

    fn reports_on(s: &mut App) {
        s.apply(&Action::DatabaseToggle {
            database: Database::Reports,
            on: true,
        })
        .unwrap();
    }

    #[test]
    fn player_answers_start_off_and_a_fetch_leaves_them_alone_until_switched_on() {
        let mut s = App::demo();
        assert_eq!(
            s.settings.prefs.databases_off,
            vec![Database::Reports],
            "off by default"
        );
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(s.community.reports.is_none());
        assert_eq!(s.mods.players_len(), 0);
        assert_eq!(s.community.summary(Database::Reports), None);

        reports_on(&mut s);
        assert!(s.notice.contains("Player answers on"), "{}", s.notice);
        // The made-up source needs no server address.
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(s.community.problem.is_none(), "{:?}", s.community.problem);
        let held = s.community.reports.as_ref().unwrap();
        assert_eq!(held.data.len(), s.mods.players_len());
        assert!(s.mods.players_len() >= 6, "{}", s.mods.players_len());
        assert!(
            s.community
                .summary(Database::Reports)
                .unwrap()
                .starts_with("Answers for ")
        );

        // The canned figures cover every case: high, middle, low, below the threshold (hidden),
        // listed-but-low, and a works-on mod that players say is broken.
        let active: Vec<_> = s
            .mods
            .list(crate::model::Side::Active)
            .iter()
            .filter_map(|&u| s.mods.get(u))
            .collect();
        let verdicts: Vec<_> = active
            .iter()
            .filter_map(|m| s.mods.version_claim(m).pill())
            .collect();
        use crate::model::Verdict::*;
        for want in [Good, Mixed, Bad] {
            assert!(verdicts.iter().any(|(_, v)| *v == want), "{want:?}");
        }
        assert!(
            active.iter().any(|m| {
                let c = s.mods.version_claim(m);
                c.level == crate::model::Level::Lists && c.pill().is_some()
            }),
            "a mod that lists the game but players say is under 50%"
        );
        assert!(
            active.iter().any(|m| {
                let c = s.mods.version_claim(m);
                c.on_list && c.level == crate::model::Level::Players && c.pill().unwrap().1 == Bad
            }),
            "list against figure: the figure's pill"
        );
        let canned: serde_json::Value =
            serde_json::from_str(&Fake::for_mods(&s.mods).reports).unwrap();
        let under = canned["mods"]
            .as_object()
            .unwrap()
            .values()
            .filter(|v| v["overall"][1].as_u64().unwrap() < 3)
            .count();
        assert_eq!(under, 1, "one below-threshold entry is in the file");
        assert_eq!(
            held.data.len(),
            canned["mods"].as_object().unwrap().len() - under
        );

        // Off again: the rows lose their figures at once, the kept ones stay for next time.
        s.apply(&Action::DatabaseToggle {
            database: Database::Reports,
            on: false,
        })
        .unwrap();
        assert_eq!(s.mods.players_len(), 0);
        assert!(s.community.reports.is_some());
        let d = describe(&s);
        assert_eq!(d["player_figures"], 0);
    }

    #[test]
    fn the_player_answers_are_checked_at_most_every_six_hours_unless_asked() {
        let s = App::demo();
        let mut data = CommunityData::made_up(&s.mods);
        assert!(!data.reports_fresh(), "none yet: due");
        let held = |at| Held {
            data: Arc::new(Aggregate::default()),
            at,
            from: None,
        };
        data.reports = Some(held(now() - 3 * 3600));
        assert!(data.reports_fresh());
        data.reports = Some(held(now() - 7 * 3600));
        assert!(!data.reports_fresh());
        // Nothing runs on its own without a window (no waker), a game or a server.
        let mut s = App::demo();
        reports_on(&mut s);
        refresh_reports(&mut s);
        assert!(!s.community.is_fetching());
    }

    #[test]
    fn the_web_source_keeps_the_answers_with_their_etag_and_a_304_keeps_them_shown() {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let body = include_str!("../tests/fixtures/reports/aggregate-1.6.json");
        let stub = std::thread::spawn(move || {
            for first in [true, false] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut got = [0u8; 4096];
                let _ = stream.read(&mut got);
                let reply = match first {
                    true => format!(
                        "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    ),
                    false => "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n".into(),
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        let tmp = tempfile::tempdir().unwrap();
        let mut s = App::demo();
        s.settings.prefs.reports_url = server;
        s.settings.prefs.databases_off = Database::ALL
            .into_iter()
            .filter(|d| *d != Database::Reports)
            .collect();
        s.community = CommunityData::with(Arc::new(Web));
        s.community.dir = Some(tmp.path().to_path_buf());
        // Only the figures of mods installed here are held: the golden file's are not.
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(s.community.problem.is_none(), "{:?}", s.community.problem);
        assert_eq!(s.community.reports.as_ref().unwrap().data.len(), 0);
        let file = players::file_in(tmp.path(), "1.6");
        assert!(file.is_file(), "kept as reports-1.6.json.gz");
        let kept = players::read_kept(&file, "1.6", None).unwrap();
        assert_eq!((kept.0.len(), kept.1.as_deref()), (5, Some("\"v1\"")));
        // Asked again: 304, the stored copy still stands.
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(s.community.problem.is_none(), "{:?}", s.community.problem);
        assert!(s.notice.contains("downloaded"), "{}", s.notice);
        stub.join().unwrap();
    }

    #[test]
    fn a_failed_player_answers_fetch_is_said_and_keeps_what_was_held() {
        let mut s = App::demo();
        reports_on(&mut s);
        s.apply(&Action::CommunityFetch).unwrap();
        let had = s.community.reports.clone().unwrap();
        s.community = CommunityData::with(Arc::new(Unavailable("offline".into())));
        s.community.reports = Some(had.clone());
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(
            s.community
                .problem
                .as_deref()
                .unwrap()
                .contains("player answers: offline"),
            "{:?}",
            s.community.problem
        );
        assert_eq!(s.community.reports, Some(had));
        assert!(s.mods.players_len() > 0);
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
            let _ = s.apply(&Action::SortPreview);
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
    fn replacement_filter_matches_community_data() {
        let mut app = App::demo();
        app.apply(&Action::CommunityFetch).unwrap();
        let expected = Side::ALL
            .into_iter()
            .flat_map(|side| app.mods.list(side).to_vec())
            .filter(|&uid| replacement(&app, uid).is_some())
            .count();
        assert!(expected > 0);
        app.apply(&Action::Filter {
            text: "is:replaced".into(),
        })
        .unwrap();
        assert_eq!(
            Side::ALL
                .into_iter()
                .map(|side| app.mods.matched(side))
                .sum::<usize>(),
            expected
        );
    }

    #[test]
    fn replacements_and_missing_requirements_join_the_download_queue() {
        let mut s = App::demo();
        let needy = Side::ALL
            .into_iter()
            .flat_map(|side| s.mods.list(side).to_vec())
            .find(|&u| s.deps().of(u).missing_count > 0)
            .unwrap();
        let name = format!("#{needy}");
        let add = Action::AddRequirements { name: name.clone() };
        let err = s.apply(&add).unwrap_err();
        assert!(err.contains("doesn't know"), "{err}");
        s.apply(&Action::CommunityFetch).unwrap();
        let queued = s.downloads.entries.len();
        let section = crate::downloads::Section::Replacements;
        s.apply(&Action::DownloadsSection { section }).unwrap();
        s.apply(&add).unwrap();
        assert_eq!(s.screen, crate::layout::Screen::Downloads);
        assert_eq!(s.downloads.section, crate::downloads::Section::Queue);
        s.apply(&Action::DownloadsSection { section }).unwrap();
        assert!(s.downloads.entries.len() > queued);
        assert!(s.apply(&add).is_err(), "queued already");

        let old = Side::ALL
            .into_iter()
            .flat_map(|side| s.mods.list(side).to_vec())
            .find(|&u| replacement(&s, u).is_some())
            .unwrap();
        let name = format!("#{old}");
        let queued = s.downloads.entries.len();
        s.apply(&Action::ReplacementAdd { name: name.clone() })
            .unwrap();
        assert_eq!(s.downloads.entries.len(), queued + 1);
        assert_eq!(s.downloads.section, section, "adding stays on the list");
        // Queued: the row's button shows the old mod, so the menu doesn't repeat it.
        let entries = crate::mod_menu::replacement_entries(&s, old);
        assert!(
            entries
                .iter()
                .all(|e| !matches!(e, crate::mod_menu::Entry::Item(i) if i.id == "show-old"))
        );
        s.apply(&Action::ChangedOpen).unwrap();
        assert_eq!(s.downloads.section, crate::downloads::Section::Updates);
        s.apply(&Action::ReplacementShow { name }).unwrap();
        assert_eq!(s.selected, Some(old));
        assert_eq!(s.screen, crate::layout::Screen::Mods);
    }

    #[test]
    fn replacements_are_suggested_once_fetched_until_ignored_or_off() {
        let mut s = App::demo();
        assert!(replaced(&s).is_empty(), "nothing before a fetch");
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(s.notice.contains("replacements for 2 mods"), "{}", s.notice);
        let found = replaced(&s);
        assert_eq!(found.len(), 2);
        let (old, new) = (found[0], replacement(&s, found[0]).unwrap().clone());
        let old_name = s.mods.get(old).unwrap().name.clone();
        assert_eq!(new.name, format!("{old_name} (Continued)"));
        assert_eq!(new.versions, ["1.5", "1.6"]);

        // A made-up replacement has no page; one with no suggestion says so.
        let name = format!("#{old}");
        let why = s
            .apply(&Action::ReplacementOpen { name: name.clone() })
            .unwrap_err();
        assert!(why.contains("made up"), "{why}");
        assert!(s.opening.is_empty());
        let plain = format!("#{}", s.mods.list(Side::Active)[0]);
        assert!(
            s.apply(&Action::ReplacementOpen {
                name: plain.clone()
            })
            .is_err()
        );
        assert!(
            s.apply(&Action::ReplacementIgnore { name: Some(plain) })
                .is_err()
        );

        s.apply(&Action::ReplacementIgnore {
            name: Some(name.clone()),
        })
        .unwrap();
        assert_eq!(replaced(&s), [found[1]]);
        assert!(replacement(&s, old).is_none());
        assert_eq!(s.settings.prefs.replacements_ignored.len(), 1);
        s.apply(&Action::ReplacementIgnore { name: None }).unwrap();
        assert_eq!(replaced(&s), found);
        assert!(s.apply(&Action::ReplacementIgnore { name: None }).is_err());

        s.apply(&Action::DatabaseToggle {
            database: Database::Replacements,
            on: false,
        })
        .unwrap();
        assert!(replaced(&s).is_empty());
    }

    #[test]
    fn workshop_names_name_a_missing_requirement_while_on() {
        let mut s = App::demo();
        let (id, workshop_id, name) = MADE_UP_MISSING;
        // The made-up mod that needs a mod that isn't installed, made active.
        let needy = (0..s.mods.total() as u32)
            .find(|&u| s.deps().of(u).requires.iter().any(|r| r.package_id == id))
            .expect("the demo has a missing requirement");
        s.apply(&Action::Activate {
            name: format!("#{needy}"),
        })
        .unwrap();
        let said = |s: &App| {
            s.issues()
                .0
                .into_iter()
                .find(|p| p.kind == "missing" && p.uid == needy)
                .map(|p| p.text)
                .unwrap()
        };
        assert!(said(&s).contains(id), "{}", said(&s));
        assert!(s.mods.workshop_name(id).is_none());

        s.apply(&Action::CommunityFetch).unwrap();
        assert!(said(&s).contains(name), "{}", said(&s));
        let item = s.mods.workshop_name(&format!("{id}_steam")).unwrap();
        assert_eq!(item.workshop_id, workshop_id);

        s.apply(&Action::DatabaseToggle {
            database: Database::Names,
            on: false,
        })
        .unwrap();
        assert!(said(&s).contains(id), "{}", said(&s));
        assert_eq!(s.mods.workshop_names_len(), 0);
    }

    #[test]
    fn a_list_names_its_mods_that_are_not_installed_by_their_workshop_names() {
        let mut s = App::demo();
        let (id, _, name) = MADE_UP_MISSING;
        s.apply(&Action::CommunityFetch).unwrap();
        s.apply(&Action::ListSave {
            name: "Mine".into(),
        })
        .unwrap();
        s.apply(&Action::ListExport {
            name: Some("Mine".into()),
        })
        .unwrap();
        let text = s.lists.exported.take().unwrap() + &format!("[{id}]\n[someone.unknown]\n");
        s.apply(&Action::ListImport {
            name: "Shared".into(),
            text,
        })
        .unwrap();
        let before = s.mods.active_ids();
        let error = s
            .apply(&Action::ListLoad {
                name: "Shared".into(),
            })
            .unwrap_err();
        assert_eq!(before, s.mods.active_ids());
        assert_eq!(s.lists.missing, [id, "someone.unknown"]);
        assert!(
            error.contains(&format!("{name}, someone.unknown")),
            "{error}"
        );
    }

    #[test]
    fn replacements_come_from_rimsort_s_copy_and_names_are_kept_in_rimhub_s() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let (own, rimsort) = (tmp.path().join("RimHub"), tmp.path().join("RimSort"));
        let list = r#"{"rules": [{"oldWorkshopId": "1", "newWorkshopId": "2", "newName": "New"}]}"#;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(list.as_bytes()).unwrap();
        let file = rimsort_replacements(&rimsort);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, gz.finish().unwrap()).unwrap();

        let s = App::demo();
        let mut data = CommunityData::with(Arc::new(Fake::for_mods(&s.mods)));
        data.dir = Some(own.clone());
        data.rimsort = Some(rimsort.clone());
        data.read("1.6", HashSet::new(), None);
        let held = data.replacements.as_ref().unwrap();
        assert_eq!(held.from, Some("RimSort's"));
        assert_eq!(held.data["1"].name, "New");
        assert!(data.names.is_none());
        assert!(
            data.summary(Database::Replacements)
                .unwrap()
                .contains("RimSort's copy")
        );

        let mut s = App::demo();
        s.community = data;
        s.apply(&Action::CommunityFetch).unwrap();
        assert!(workshopdb::file_in(&own).is_file());
        let mut again = CommunityData::with(Arc::new(Unavailable(String::new())));
        again.dir = Some(own);
        again.read("1.6", HashSet::new(), None);
        assert_eq!(again.names.map(|h| h.data.len()), Some(1));
        assert!(
            file.is_file() && !replacements::file_in(&tmp.path().join("RimHub")).exists(),
            "RimSort's copy is read, never written; made-up data isn't kept"
        );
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
        data.read("1.6", HashSet::new(), None);
        assert!(
            data.rules
                .as_ref()
                .is_some_and(|h| h.from == Some("RimStack's"))
        );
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
        again.read("1.6", HashSet::new(), None);
        assert!(again.rules.as_ref().is_some_and(|h| h.from.is_none()));
        assert_eq!(
            again.works_on.map(|h| h.data),
            s.community.works_on.map(|h| h.data)
        );
    }
}
