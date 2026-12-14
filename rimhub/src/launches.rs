//! The Logs screen's launches column: the log the game wrote last (`Player.log`), the one before
//! it (`Player-prev.log`), and the launches RimHub recorded, as RimStack lists them.
//!
//! **Where they live.** Play records each launch it starts (when, and the load order) in
//! `launches.json` in `<data>/RimHub` (`brand::FOLDER`), RimStack's file and format
//! (`kept::launches`). The game keeps only its last two logs, so each time a game log is read
//! RimHub copies both into `<data>/RimHub/logs`, named by when they were written (core's
//! `logs::keep`, the newest `KEPT_LOGS`); a recorded launch opens the copy written after it. A
//! launch's error count is noted the first time a log written after it is read, and corrected from
//! its kept log whenever the history is read: that first read may have caught the game still
//! starting, with no errors in the file yet. All of it runs
//! on the thread that reads the log, and only for an installed game in a real window: headless
//! runs and tests get no `Store` and touch nothing. RimStack's own record isn't read: its launches
//! weren't started by RimHub, and its kept logs are its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use rimstack_core::kept::launches::{self, Launch};
use rimstack_core::rimworld::logs;

/// Kept copies of the game's logs, as RimStack keeps by default (`Prefs::logs_kept`).
pub const KEPT_LOGS: usize = 10;
/// A log written this long after the newest recorded launch was started some other way.
const SAME_LAUNCH_SECS: u64 = 120;

/// Which log the Logs screen shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    /// The newest log the game wrote.
    #[default]
    Last,
    /// The one before it.
    Previous,
    /// A recorded launch, 0 the newest.
    Recorded(usize),
}

/// RimHub's own folder for launches and kept logs: `<data>/RimHub`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn file(&self) -> PathBuf {
        self.dir.join("launches.json")
    }

    pub fn logs(&self) -> PathBuf {
        self.dir.join("logs")
    }

    /// Under the system's data folder; `None` when there's no home to find it from.
    pub fn default_dir() -> Option<Store> {
        use rimstack_core::rimworld::paths;
        let env = &paths::from_environment;
        let home = paths::home(env);
        if home.as_os_str().is_empty() {
            return None;
        }
        let (_, data) = paths::app_dirs(paths::Os::running(), &home, env);
        data.is_absolute().then(|| Store {
            dir: data.join(crate::brand::FOLDER),
        })
    }

    /// Notes a launch Play just started. Slow: call it off the window's thread.
    pub fn record(&self, ids: &[String], now: u64) -> Result<(), String> {
        launches::record(&self.file(), ids, now).map_err(|e| e.to_string())
    }

    pub fn versions_file(&self) -> PathBuf {
        self.dir.join("launch-versions.json")
    }

    /// As `record`, and notes each mod's `modVersion` (folded id, version) beside it, so the
    /// survey after the next game can tell which mods changed. Slow: off the window's thread.
    pub fn record_with_versions(
        &self,
        ids: &[String],
        versions: &[(String, String)],
        now: u64,
    ) -> Result<(), String> {
        self.record(ids, now)?;
        write_versions(&self.versions_file(), versions, now)
    }
}

/// Where a recorded launch's log comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opens {
    /// A copy RimHub kept in its own folder.
    Kept(PathBuf),
    /// A made-up log of this many lines.
    Sample(usize),
    /// No log was kept: only the load order is known.
    Nothing,
}

/// One of the game's two logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameLog {
    /// When it was written, in seconds since 1970; 0 when unknown.
    pub written: u64,
    /// How many different errors it holds; `None` until it's read.
    pub errors: Option<usize>,
}

/// A launch RimHub recorded, as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recorded {
    /// Seconds since 1970.
    pub time: u64,
    /// How many different errors its log held; `None` until one written after it is read.
    pub errors: Option<usize>,
    pub mods: usize,
    /// Its load order against the one now.
    pub removed: usize,
    pub added: usize,
    pub reordered: bool,
    /// Its load order, for "Use its list".
    pub ids: Vec<String>,
    pub opens: Opens,
}

/// What the launches column lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub last: Option<GameLog>,
    pub previous: Option<GameLog>,
    /// Newest first.
    pub recorded: Vec<Recorded>,
    /// The newest log was written well after the newest recorded launch: the game was started
    /// some other way (from Steam, or during a mod hunt).
    pub outside: bool,
    /// The newest recorded launch whose log held no errors.
    pub clean: Option<Launch>,
}

fn written(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// The game's logs, newest first: `Logs/Player.log` and `Player-prev.log` (or 1.6's, in the
/// settings folder).
pub fn game_logs(settings: &Path) -> Vec<PathBuf> {
    logs::files(settings)
}

impl History {
    /// Reads the record and the game's logs' times. Slow: off the window's thread.
    ///
    /// `active` is the load order now, to say what changed since each launch.
    pub fn read(found: &[PathBuf], store: Option<&Store>, active: &[String]) -> History {
        let game_log = |at: usize| {
            found.get(at).map(|path| GameLog {
                written: written(path),
                errors: None,
            })
        };
        let (last, previous) = (game_log(0), game_log(1));
        let (record, kept) = match store {
            Some(store) => {
                let kept = logs::kept(&store.logs());
                let mut record = launches::read(&store.file());
                if recount(&mut record, &kept)
                    && let Err(why) = launches::write(&store.file(), &record)
                {
                    eprintln!("rimhub: launch outcomes not corrected: {why}");
                }
                (record, kept)
            }
            None => (Vec::new(), Vec::new()),
        };
        History::of(last, previous, &record, active, &kept)
    }

    fn of(
        last: Option<GameLog>,
        previous: Option<GameLog>,
        record: &[Launch],
        active: &[String],
        kept: &[(u64, PathBuf)],
    ) -> History {
        let recorded: Vec<Recorded> = launches::shown(record, active, kept)
            .into_iter()
            .map(|shown| Recorded {
                time: shown.time,
                errors: shown.errors,
                mods: shown.mods,
                removed: shown.removed,
                added: shown.added,
                reordered: shown.reordered,
                ids: shown.ids,
                opens: shown
                    .log
                    .map_or(Opens::Nothing, |log| Opens::Kept(PathBuf::from(log))),
            })
            .collect();
        let newest = recorded.first().map_or(0, |r| r.time);
        let outside = last.is_some_and(|l| l.written > newest + SAME_LAUNCH_SECS);
        History {
            last,
            previous,
            recorded,
            outside,
            clean: launches::last_clean(record).cloned(),
        }
    }

    /// Made-up launches for made-up mods: the sample log, the one before, and a few recorded,
    /// one with a kept log and one never read.
    pub fn sample(active: &[String]) -> History {
        // 2026-12-07 14:00 UTC, the made-up log's day.
        const DAY: u64 = 86_400;
        let now = 1_796_652_000;
        // The load order now, as it was that day: the last `added` weren't in it yet, `removed`
        // since-gone mods were, and the first two sat the other way round.
        let launch = |days: u64, errors, removed: usize, added: usize, opens| {
            let mut ids = active[..active.len().saturating_sub(added)].to_vec();
            if added + removed > 0 && ids.len() > 2 {
                ids.swap(1, 2);
            }
            ids.extend((0..removed).map(|n| format!("madeup.retired{n}")));
            Recorded {
                time: now - days * DAY - 3_600,
                errors,
                mods: ids.len(),
                removed,
                added,
                reordered: added + removed > 0,
                ids,
                opens,
            }
        };
        let recorded = vec![
            launch(1, Some(12), 0, 0, Opens::Sample(12_000)),
            launch(3, None, 1, 2, Opens::Nothing),
            launch(6, Some(0), 1, 2, Opens::Nothing),
            launch(9, Some(4), 0, 1, Opens::Nothing),
        ];
        let clean = Some(Launch {
            time: recorded[2].time,
            ids: recorded[2].ids.clone(),
            errors: Some(0),
        });
        History {
            last: Some(GameLog {
                written: now,
                errors: None,
            }),
            previous: Some(GameLog {
                written: now - DAY,
                errors: None,
            }),
            recorded,
            outside: true,
            clean,
        }
    }

    /// Takes in a newer read of the history, keeping the error counts already known for the
    /// game's logs that are still the same files.
    pub fn renewed(&self, mut newer: History) -> History {
        let keep = |old: Option<GameLog>, new: &mut Option<GameLog>| {
            if let (Some(old), Some(new)) = (old, new.as_mut())
                && old.written == new.written
                && new.errors.is_none()
            {
                new.errors = old.errors;
            }
        };
        keep(self.last, &mut newer.last);
        keep(self.previous, &mut newer.previous);
        newer
    }

    /// Notes `errors` against the log `pick` shows.
    pub fn read_as(&mut self, pick: Pick, errors: usize) {
        match pick {
            Pick::Last => {
                if let Some(log) = self.last.as_mut() {
                    log.errors = Some(errors);
                }
            }
            Pick::Previous => {
                if let Some(log) = self.previous.as_mut() {
                    log.errors = Some(errors);
                }
            }
            Pick::Recorded(at) => {
                if let Some(launch) = self.recorded.get_mut(at) {
                    launch.errors = Some(errors);
                }
            }
        }
    }

    /// How many entries the column lists.
    pub fn len(&self) -> usize {
        usize::from(self.last.is_some())
            + usize::from(self.previous.is_some())
            + self.recorded.len()
    }

    /// The entries in the order listed.
    pub fn picks(&self) -> Vec<Pick> {
        let last = self.last.map(|_| Pick::Last);
        let previous = self.previous.map(|_| Pick::Previous);
        last.into_iter()
            .chain(previous)
            .chain((0..self.recorded.len()).map(Pick::Recorded))
            .collect()
    }

    /// The error count shown beside `pick`: `None` for "not read".
    pub fn errors(&self, pick: Pick) -> Option<usize> {
        match pick {
            Pick::Last => self.last?.errors,
            Pick::Previous => self.previous?.errors,
            Pick::Recorded(at) => self.recorded.get(at)?.errors,
        }
    }

    pub fn time(&self, pick: Pick) -> Option<u64> {
        match pick {
            Pick::Last => self.last.map(|l| l.written),
            Pick::Previous => self.previous.map(|l| l.written),
            Pick::Recorded(at) => self.recorded.get(at).map(|r| r.time),
        }
        .filter(|&t| t > 0)
    }
}

/// Raises each launch's error count to what its kept log holds, the log that opening the launch
/// shows. True when any changed. It only raises: errors in a log only pile up, and a copy with
/// none may itself have been taken early, so it proves nothing.
fn recount(record: &mut [Launch], kept: &[(u64, PathBuf)]) -> bool {
    let mut changed = false;
    for at in 0..record.len() {
        let next = record.get(at + 1).map(|l| l.time);
        let Some(log) = logs::kept_for(kept, record[at].time, next) else {
            continue;
        };
        if let Some(errors) = errors_in(log)
            && errors > record[at].errors.unwrap_or(0)
        {
            record[at].errors = Some(errors);
            changed = true;
        }
    }
    changed
}

/// How many different errors the log at `path` holds, counted once a session while the file
/// stays as it is.
fn errors_in(path: &Path) -> Option<usize> {
    /// More than the launches and kept logs RimHub holds; past it the counts start over.
    const HELD: usize = 64;
    type Read = (PathBuf, u64, u64);
    static COUNTED: LazyLock<Mutex<HashMap<Read, usize>>> = LazyLock::new(Mutex::default);
    let meta = std::fs::metadata(path).ok()?;
    let key = (path.to_path_buf(), written(path), meta.len());
    if let Some(&errors) = COUNTED.lock().ok()?.get(&key) {
        return Some(errors);
    }
    let errors = crate::logs::count_errors(&logs::read(path).ok()?);
    let mut counted = COUNTED.lock().ok()?;
    if counted.len() >= HELD {
        counted.clear();
    }
    counted.insert(key, errors);
    Some(errors)
}

/// After a game log is read on its thread: notes the newest recorded launch's outcome when the
/// log was written after it, and keeps copies of both of the game's logs. Errors are reported,
/// never fatal: the log is shown either way.
pub fn note_and_keep(store: &Store, found: &[PathBuf], read: Option<(&Path, usize)>, kept: usize) {
    if let Some((path, errors)) = read {
        let file = store.file();
        let mut record = launches::read(&file);
        if launches::note_outcome(&mut record, written(path), errors)
            && let Err(why) = launches::write(&file, &record)
        {
            eprintln!("rimhub: launch outcome not noted: {why}");
        }
    }
    // The older first, so a full folder drops the oldest copies.
    for log in found.iter().take(2).rev() {
        if let Err(why) = logs::keep(log, &store.logs(), kept) {
            eprintln!("rimhub: log not kept: {why}");
        }
    }
}

/// A recorded launch's kept log, only if it's in RimHub's own kept-logs folder.
pub fn kept_log(store: Option<&Store>, path: &Path) -> Result<PathBuf, String> {
    let inside = store.is_some_and(|s| path.parent() == Some(s.logs().as_path()));
    if inside && path.is_file() {
        Ok(path.to_path_buf())
    } else {
        Err(crate::tr!("{} is not a kept log", path.display()))
    }
}

/// Seconds since 1970 as the player's local date and time.
pub fn moment(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// How long before `now` that was, as a history row says it: "just now", "5 minutes ago",
/// "2 hours ago", "yesterday" by the player's calendar, and the date before that.
pub fn relative(seconds: u64, now: u64) -> String {
    let local = |seconds: u64| {
        let at = chrono::DateTime::from_timestamp(i64::try_from(seconds).ok()?, 0)?;
        Some(at.with_timezone(&chrono::Local).date_naive())
    };
    let ago = now.saturating_sub(seconds);
    let said = || crate::language::put(&rimstack_core::base::elapsed::ago(ago));
    match (local(seconds), local(now)) {
        _ if ago < 3600 => said(),
        (Some(day), Some(today)) if day == today => said(),
        (Some(day), Some(today)) if today.pred_opt() == Some(day) => {
            crate::language::tr("yesterday").into()
        }
        (Some(day), _) => day.format("%Y-%m-%d").to_string(),
        _ => String::new(),
    }
}

/// The Hub's date style: as `relative` for a week ("3 days ago", "yesterday"), then one short
/// date in the language's own order, with the year only when it isn't this one.
pub fn relative_week(seconds: u64, now: u64) -> String {
    const WEEK: u64 = 7 * 24 * 3600;
    let ago = now.saturating_sub(seconds);
    let local = |seconds: u64| {
        let at = chrono::DateTime::from_timestamp(i64::try_from(seconds).ok()?, 0)?;
        Some(at.with_timezone(&chrono::Local).date_naive())
    };
    match (local(seconds), local(now)) {
        (Some(day), Some(today)) if ago >= WEEK => {
            short_date(day, today, crate::language::current_locale())
        }
        _ => {
            let shown = relative(seconds, now);
            // `relative` gives a date after "yesterday"; inside the week count the days instead.
            match shown.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                true => crate::language::put(&rimstack_core::base::elapsed::ago(ago)),
                false => shown,
            }
        }
    }
}

/// "Dec 4" / "04.12." / "04/12" / "12월 04일": the day without its year when it is this year's.
fn short_date(day: chrono::NaiveDate, today: chrono::NaiveDate, locale: &str) -> String {
    use chrono::Datelike;
    let same = day.year() == today.year();
    let lang = locale.split(['-', '_']).next().unwrap_or("en");
    let pattern = match (lang, same) {
        ("de" | "pl" | "ru", true) => "%d.%m.",
        ("de" | "pl" | "ru", false) => "%d.%m.%Y",
        ("fr" | "es" | "it" | "pt", true) => "%d/%m",
        ("fr" | "es" | "it" | "pt", false) => "%d/%m/%Y",
        ("ko", true) => "%m월 %d일",
        ("ko", false) => "%Y년 %m월 %d일",
        (_, true) => "%b %-d",
        (_, false) => "%b %-d, %Y",
    };
    day.format(pattern).to_string()
}

/// Seconds since 1970, now.
pub fn now() -> u64 {
    std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
}

/// Launches whose versions are kept: the same as the launches themselves.
const KEPT_VERSIONS: usize = 30;
/// Mods noted per launch, and the longest id or version kept: the file stays small.
const MAX_NOTED: usize = 5_000;
const MAX_TEXT: usize = 200;

/// The versions kept with each launch, oldest first: when it was recorded, and the `modVersion`
/// of each mod that lists one, by folded id. Ids and versions only, no paths.
pub fn read_versions(path: &Path) -> Vec<(u64, std::collections::HashMap<String, String>)> {
    let Some(serde_json::Value::Array(items)) = rimstack_core::base::atomic_file::read_json(path)
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let time = item.get("time")?.as_u64()?;
            let mods = item.get("mods")?.as_object()?;
            let noted = mods
                .iter()
                .filter_map(|(id, v)| Some((id.clone(), v.as_str()?.to_owned())))
                .collect();
            Some((time, noted))
        })
        .collect()
}

fn write_versions(path: &Path, versions: &[(String, String)], now: u64) -> Result<(), String> {
    let mut kept = read_versions(path);
    let cut = |s: &str| s.chars().take(MAX_TEXT).collect::<String>();
    let mods: serde_json::Map<String, serde_json::Value> = versions
        .iter()
        .filter(|(id, v)| !id.is_empty() && !v.is_empty())
        .take(MAX_NOTED)
        .map(|(id, v)| (cut(id), serde_json::Value::String(cut(v))))
        .collect();
    kept.retain(|(time, _)| *time != now);
    let mut items: Vec<serde_json::Value> = kept
        .iter()
        .map(|(time, mods)| serde_json::json!({ "time": time, "mods": mods }))
        .collect();
    items.push(serde_json::json!({ "time": now, "mods": mods }));
    let from = items.len().saturating_sub(KEPT_VERSIONS);
    rimstack_core::base::atomic_file::write(
        path,
        serde_json::Value::Array(items[from..].to_vec()).to_string(),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn short_dates_follow_the_language_and_drop_this_years_year() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 3, 4).unwrap();
        let this_year = chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let next_year = chrono::NaiveDate::from_ymd_opt(2027, 1, 2).unwrap();
        assert_eq!(short_date(day, this_year, "en"), "Mar 4");
        assert_eq!(short_date(day, next_year, "en"), "Mar 4, 2026");
        assert_eq!(short_date(day, this_year, "de"), "04.03.");
        assert_eq!(short_date(day, next_year, "fr"), "04/03/2026");
        assert_eq!(short_date(day, this_year, "ko"), "03월 04일");
    }

    #[test]
    fn the_hub_counts_days_for_a_week_then_gives_a_date() {
        let now = 1_800_000_000;
        assert_eq!(relative_week(now - 3 * 86_400, now), "3 days ago");
        let old = relative_week(now - 30 * 86_400, now);
        assert!(!old.contains("ago") && !old.contains('-'), "{old}");
    }

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_launch_noted_clean_too_early_takes_its_kept_logs_errors() {
        let dir = temp();
        let store = Store {
            dir: dir.path().join(crate::brand::FOLDER),
        };
        store.record(&ids(&["a"]), 100).unwrap();
        store.record(&ids(&["a", "b"]), 200).unwrap();
        // The first read caught the game still starting: nothing logged yet.
        let mut record = launches::read(&store.file());
        record[0].errors = Some(0);
        record[1].errors = Some(0);
        launches::write(&store.file(), &record).unwrap();
        std::fs::create_dir_all(store.logs()).unwrap();
        std::fs::write(
            store.logs().join("150.log"),
            "Could not resolve cross reference: A\nException ticking B: oh no\n",
        )
        .unwrap();
        std::fs::write(store.logs().join("250.log"), "Loading game from file\n").unwrap();
        let history = History::read(&[], Some(&store), &ids(&["a", "b"]));
        let expected = crate::logs::count_errors(
            "Could not resolve cross reference: A\nException ticking B: oh no\n",
        );
        assert!(expected > 0);
        // Newest first: the second launch is clean in truth, the first is not.
        assert_eq!(history.errors(Pick::Recorded(0)), Some(0));
        assert_eq!(history.errors(Pick::Recorded(1)), Some(expected));
        let saved = launches::read(&store.file());
        assert_eq!(saved[0].errors, Some(expected), "kept for next time");
    }

    #[test]
    fn a_recorded_launch_is_listed_newest_first_with_its_kept_log_and_what_changed() {
        let dir = temp();
        let store = Store {
            dir: dir.path().join(crate::brand::FOLDER),
        };
        store.record(&ids(&["a", "b"]), 100).unwrap();
        store.record(&ids(&["a", "b", "c"]), 200).unwrap();
        std::fs::create_dir_all(store.logs()).unwrap();
        std::fs::write(store.logs().join("250.log"), "kept").unwrap();
        let history = History::read(&[], Some(&store), &ids(&["b", "a"]));
        assert_eq!(history.recorded.len(), 2);
        let newest = &history.recorded[0];
        assert_eq!(newest.time, 200);
        assert_eq!(newest.opens, Opens::Kept(store.logs().join("250.log")));
        assert_eq!((newest.removed, newest.added), (1, 0));
        assert_eq!(history.recorded[1].opens, Opens::Nothing);
        assert_eq!(history.errors(Pick::Recorded(0)), None, "not read yet");
        assert_eq!(history.picks(), [Pick::Recorded(0), Pick::Recorded(1)]);
        assert!(!history.outside, "no game log");
    }

    #[test]
    fn reading_a_later_log_notes_the_launch_and_keeps_both_game_logs() {
        let dir = temp();
        let store = Store {
            dir: dir.path().join(crate::brand::FOLDER),
        };
        let game = dir.path().join("game");
        std::fs::create_dir_all(&game).unwrap();
        let (last, prev) = (game.join("Player.log"), game.join("Player-prev.log"));
        std::fs::write(&prev, "older").unwrap();
        std::fs::write(&last, "newer").unwrap();
        store.record(&ids(&["a"]), 1).unwrap();
        note_and_keep(
            &store,
            &[last.clone(), prev.clone()],
            Some((&last, 7)),
            KEPT_LOGS,
        );
        assert_eq!(launches::read(&store.file())[0].errors, Some(7));
        assert!(!logs::kept(&store.logs()).is_empty());
        // Nothing is written beside the game's logs.
        assert_eq!(std::fs::read_dir(&game).unwrap().count(), 2);
        let refused = kept_log(Some(&store), &last).unwrap_err();
        assert!(refused.contains("not a kept log"), "{refused}");
        let (_, copy) = logs::kept(&store.logs()).pop().unwrap();
        assert_eq!(kept_log(Some(&store), &copy).unwrap(), copy);
        assert!(kept_log(None, &copy).is_err());
    }

    #[test]
    fn a_log_written_long_after_the_newest_launch_was_started_outside() {
        let log = |written| {
            Some(GameLog {
                written,
                errors: None,
            })
        };
        let record = [Launch {
            time: 1_000,
            ids: Vec::new(),
            errors: None,
        }];
        assert!(!History::of(log(1_100), None, &record, &[], &[]).outside);
        assert!(History::of(log(1_200), None, &record, &[], &[]).outside);
        assert!(History::of(log(5_000), None, &[], &[], &[]).outside);
        assert!(
            !History::of(None, None, &[], &[], &[]).outside,
            "no log, no start"
        );
    }

    #[test]
    fn counts_already_read_survive_a_newer_read_of_the_same_logs() {
        let mut old = History::sample(&ids(&["a", "b", "c"]));
        old.read_as(Pick::Last, 5);
        old.read_as(Pick::Previous, 3);
        let mut newer = History::sample(&ids(&["a", "b", "c"]));
        newer.previous.as_mut().unwrap().written += 1;
        let renewed = old.renewed(newer);
        assert_eq!(renewed.errors(Pick::Last), Some(5));
        assert_eq!(renewed.errors(Pick::Previous), None, "a different file");
        assert_eq!(renewed.len(), 6);
    }

    #[test]
    fn a_pick_reads_as_json_the_way_actions_write_it() {
        let pick: Pick = serde_json::from_str("{\"recorded\": 2}").unwrap();
        assert_eq!(pick, Pick::Recorded(2));
        let pick: Pick = serde_json::from_str("\"previous\"").unwrap();
        assert_eq!(pick, Pick::Previous);
    }

    #[test]
    fn a_history_row_says_how_long_ago_then_yesterday_then_the_date() {
        use chrono::TimeZone;
        let at = |day, hour, minute| {
            let local = chrono::Local.with_ymd_and_hms(2026, 3, day, hour, minute, 0);
            local.unwrap().timestamp() as u64
        };
        let now = at(10, 15, 0);
        assert_eq!(relative(now - 20, now), "just now");
        assert_eq!(relative(now - 5 * 60, now), "5 minutes ago");
        assert_eq!(relative(at(10, 13, 0), now), "2 hours ago");
        assert_eq!(relative(at(9, 23, 0), now), "yesterday");
        assert_eq!(relative(at(9, 1, 0), now), "yesterday");
        assert_eq!(relative(at(8, 23, 0), now), "2026-03-08");
        // Under an hour is minutes, even across midnight.
        assert_eq!(relative(at(9, 23, 50), at(10, 0, 10)), "20 minutes ago");
    }
}
