//! Game sessions started from RimHub, and the one question asked when one ends: "can you answer
//! some questions about whether mods worked in your last game?"
//!
//! **What a session is.** One launch RimHub recorded (`launches.rs`). The watcher sees the game
//! start (`Live::running` false → true) and, on a thread, looks for a launch recorded just
//! before; if there is one the session is *under way*, if not the game was started some other way
//! and nothing is asked. When the game exits (true → false) an under-way session is *finished*,
//! and, only if "Ask after games" is on, becomes the prompt. A newer finished session replaces an
//! unanswered older one; there is at most one prompt.
//!
//! **What the prompt leads to.** "Yes" makes the session the survey target (`Sessions::survey`)
//! and opens the survey panel: one row per mod of the session, each Worked / Didn't work / Didn't
//! touch it or don't know (the default). The answers live in `Sessions::draft`, in memory only;
//! reviewing and sending them is a later package. Nothing here sends anything or touches the
//! network.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rimstack_core::kept::launches::Launch;
use rimstack_core::rimworld::official::{LoadRank, load_rank};

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Panel;
use crate::model::{Side, rule_key};
use rune_kit::shell::DockEdge;
use serde::{Deserialize, Serialize};

/// A launch recorded this long before the game appeared still counts as its start: Steam can
/// take a while to start the process after Play records the launch.
const START_WINDOW_SECS: u64 = 300;

/// Rows the survey shows before "Show all".
pub const FIRST_ROWS: usize = 15;

/// One game started from RimHub.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// When RimHub launched it, in seconds since 1970.
    pub time: u64,
    /// The mods that were loaded, in order, without the base game and its expansions.
    pub ids: Vec<String>,
    /// When the game exited, in seconds since 1970; 0 until it has.
    pub ended: u64,
    /// The game version it ran on ("1.6"); empty until it has ended.
    pub game: String,
    /// When the launch before this one was recorded; 0 when there was none. "New" and "updated"
    /// mean since then.
    pub before_time: u64,
    /// The mods that launch loaded, without the base game and its expansions.
    pub before: Vec<String>,
    /// Their `modVersion`s then, by folded id, where RimHub noted them (it does from the launch
    /// that added this on); a mod whose version differs now counts as updated.
    pub before_versions: HashMap<String, String>,
}

/// The ids of a launch that are mods, folded the way `rule_key` folds an installed mod's (lower
/// case, a Workshop copy's `_steam` dropped): launches keep About.xml's spelling. The base game
/// and its expansions are left out.
fn mod_ids(launch: &Launch) -> Vec<String> {
    launch
        .ids
        .iter()
        .filter(|id| !matches!(load_rank(id), LoadRank::Core | LoadRank::Expansion))
        .map(|id| rimstack_core::rimworld::id::split_steam(id).0)
        .collect()
}

impl Session {
    pub fn from_launch(launch: &Launch) -> Session {
        Session {
            time: launch.time,
            ids: mod_ids(launch),
            ..Session::default()
        }
    }
}

/// The session a game that just appeared belongs to: the newest recorded launch, if it was
/// recorded shortly before `now`. Older than that, or none, means the game was started elsewhere.
pub fn started(
    launches: &[Launch],
    versions: &[(u64, HashMap<String, String>)],
    now: u64,
) -> Option<Session> {
    let last = launches.last()?;
    (now.saturating_sub(last.time) <= START_WINDOW_SECS && last.time <= now + START_WINDOW_SECS)
        .then(|| {
            let mut session = Session::from_launch(last);
            if let Some(previous) = launches.len().checked_sub(2).map(|at| &launches[at]) {
                session.before_time = previous.time;
                session.before = mod_ids(previous);
                if let Some((_, noted)) = versions.iter().find(|(time, _)| *time == previous.time) {
                    session.before_versions = noted.clone();
                }
            }
            session
        })
}

#[derive(Debug, Default)]
pub struct Sessions {
    /// The game is running, as of the last update.
    was_running: bool,
    /// The newest launch already taken as a session: one launch can't be asked about twice, as
    /// when the game is started again from Steam soon after.
    last_used: u64,
    /// How many games RimHub started have exited this run: the assistant's passive review
    /// looks at this to review once after each session.
    pub finished: u64,
    /// The RimHub-started game that is running now.
    under_way: Option<Session>,
    /// A finished session the player hasn't answered: the banner.
    pub prompt: Option<Session>,
    /// The session the player agreed to answer questions about.
    pub survey: Option<Session>,
    /// What has been answered so far in the open survey.
    pub draft: Draft,
    /// What was said before, by mod (folded package ID) and game version: shown as a hint, and
    /// replaced by a new answer. Filled when answers are sent.
    pub said: HashMap<(String, String), bool>,
    /// The rows of the open survey, kept until the mods, the session or what was said changes.
    cache: RefCell<Option<(Stamp, Arc<Vec<Row>>)>>,
}

/// What the cached rows were built from.
type Stamp = (u64, u64, u64, usize, usize, usize, usize);

/// One mod's answer. "Don't know" is the default and is never sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Worked,
    Didnt,
    #[default]
    Unknown,
}

impl Answer {
    pub const ALL: [Answer; 3] = [Answer::Worked, Answer::Didnt, Answer::Unknown];

    pub fn key(self) -> &'static str {
        match self {
            Answer::Worked => "worked",
            Answer::Didnt => "didnt",
            Answer::Unknown => "unknown",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Answer::Worked => "Worked",
            Answer::Didnt => "Didn't work",
            Answer::Unknown => "Didn't touch it / don't know",
        }
    }
}

/// The open survey's answers, what is on show, and the search.
#[derive(Debug, Default)]
pub struct Draft {
    /// Only the rows answered Worked or Didn't work, by folded package ID; the rest are "don't
    /// know".
    pub answers: HashMap<String, Given>,
    pub all: bool,
    pub search: rune::TextEdit,
    /// Changes whenever the rows do, so the virtual list redraws.
    pub revision: u64,
}

/// An answer and the `modVersion` the mod had, which a report carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Given {
    pub answer: Answer,
    /// Empty when the mod lists none.
    pub mod_version: String,
    /// Its Steam Workshop item, when it is one; empty otherwise.
    pub workshop_id: String,
}

impl Draft {
    /// The answer for the mod with this folded package ID.
    pub fn answer(&self, key: &str) -> Answer {
        self.answers.get(key).map_or(Answer::Unknown, |g| g.answer)
    }

    /// How many rows are set to Worked or Didn't work: what would be sent.
    pub fn answered(&self) -> usize {
        self.answers.len()
    }
}

/// Why a row is where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// Not in the game before this one.
    New,
    /// Changed since the game before this one: Steam updated it at this time, or, without one, its
    /// version differs.
    Updated(Option<u64>),
    /// Doesn't list the game version that ran.
    Unlisted,
    Plain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub uid: u32,
    /// The mod's folded package ID: what answers are kept and sent by.
    pub key: String,
    pub name: String,
    pub note: Note,
    /// What the player said before about this mod on this game version.
    pub hint: Option<bool>,
}

/// Whether a mod's newest listed game version is older than `game` or missing. Never when the
/// game's version isn't known: there is nothing to compare with.
fn unlisted(listed: &str, game: &str) -> bool {
    let parse = |v: &str| {
        let mut parts = v.split('.').map(|p| p.trim().parse::<u32>().ok());
        Some((parts.next().flatten()?, parts.next().flatten()?))
    };
    let Some(game) = parse(game) else {
        return false;
    };
    parse(listed).is_none_or(|listed| listed < game)
}

/// Every installed mod of the open survey's session, in the order the survey asks: new since the
/// game before, then updated since, then those that don't list the game, then the rest, each
/// group by name.
pub fn rows(s: &App) -> Arc<Vec<Row>> {
    let Some(session) = &s.sessions.survey else {
        return Arc::default();
    };
    let stamp: Stamp = (
        s.mods.revision(),
        session.time,
        session.ended,
        session.before_time as usize,
        session.before.len() + session.before_versions.len(),
        s.sessions.said.len(),
        session.ids.len(),
    );
    if let Some((was, rows)) = &*s.sessions.cache.borrow()
        && *was == stamp
    {
        return rows.clone();
    }
    let rows = Arc::new(build(s, session));
    *s.sessions.cache.borrow_mut() = Some((stamp, rows.clone()));
    rows
}

fn build(s: &App, session: &Session) -> Vec<Row> {
    let wanted: HashSet<&str> = session.ids.iter().map(String::as_str).collect();
    let before: HashSet<&str> = session.before.iter().map(String::as_str).collect();
    let had_before = session.before_time > 0;
    let mut seen = HashSet::new();
    let mut rows: Vec<(u8, Row)> = Vec::new();
    for side in [Side::Active, Side::Inactive] {
        for &uid in s.mods.list(side) {
            let Some(m) = s.mods.get(uid) else { continue };
            let key = rule_key(m);
            if !wanted.contains(key.as_str()) || !seen.insert(key.clone()) {
                continue;
            }
            // Steam's update time (Workshop mods), or a different `modVersion` than at the
            // launch before (any mod).
            let steam = m
                .updated
                .filter(|&at| had_before && at > session.before_time);
            let changed = had_before
                && !m.version.is_empty()
                && session
                    .before_versions
                    .get(&key)
                    .is_some_and(|then| *then != m.version);
            let (rank, note) = if had_before && !before.contains(key.as_str()) {
                (0, Note::New)
            } else if steam.is_some() || changed {
                (1, Note::Updated(steam))
            } else if unlisted(&m.latest_game, &session.game) {
                (2, Note::Unlisted)
            } else {
                (3, Note::Plain)
            };
            let hint = s
                .sessions
                .said
                .get(&(key.clone(), session.game.clone()))
                .copied();
            rows.push((
                rank,
                Row {
                    uid,
                    key,
                    name: m.name.clone(),
                    note,
                    hint,
                },
            ));
        }
    }
    rows.sort_by_cached_key(|(rank, row)| (*rank, row.name.to_lowercase(), row.uid));
    rows.into_iter().map(|(_, row)| row).collect()
}

/// The rows on show, and how many there are before the search and the first-15 cut.
pub fn shown(s: &App) -> (Vec<Row>, usize) {
    let all = rows(s);
    let total = all.len();
    let word = s.sessions.draft.search.text.trim().to_lowercase();
    if !word.is_empty() {
        let found = all
            .iter()
            .filter(|r| {
                r.name.to_lowercase().contains(&word)
                    || s.mods
                        .get(r.uid)
                        .is_some_and(|m| m.id.to_lowercase().contains(&word))
            })
            .cloned()
            .collect();
        return (found, total);
    }
    if s.sessions.draft.all {
        return (all.to_vec(), total);
    }
    (all.iter().take(FIRST_ROWS).cloned().collect(), total)
}

impl Sessions {
    /// Takes what the watcher saw: whether the game is running, and, when it just appeared, the
    /// RimHub launch it belongs to (`None` for a game started some other way).
    #[cfg(test)]
    pub fn observe(&mut self, running: bool, started: Option<Session>, ask: bool) {
        self.observe_at(running, started, ask, 0, "");
    }

    /// As `observe`, noting when the game ended and which version it ran on.
    pub fn observe_at(
        &mut self,
        running: bool,
        started: Option<Session>,
        ask: bool,
        now: u64,
        game: &str,
    ) {
        let appeared = running && !self.was_running;
        match started {
            Some(session) if session.time > self.last_used => {
                self.last_used = session.time;
                self.under_way = Some(session);
            }
            // A launch already used, or none: a game started some other way.
            _ if appeared => self.under_way = None,
            _ => {}
        }
        if self.was_running && !running {
            let finished = self.under_way.take();
            self.finished += u64::from(finished.is_some());
            if ask && let Some(mut session) = finished {
                session.ended = now;
                session.game = game.to_owned();
                self.prompt = Some(session);
            }
        }
        self.was_running = running;
    }

    /// The session to ask about now: never while a game runs.
    pub fn asking(&self, running: bool) -> Option<&Session> {
        self.prompt.as_ref().filter(|_| !running)
    }
}

fn survey_open(s: &App) -> Result<(), String> {
    match s.sessions.survey {
        Some(_) => Ok(()),
        None => Err(tr("There is no survey open").into()),
    }
}

/// The row a survey action names: `#uid`, the shown name or the package ID, among the rows of
/// the open survey only, so a second copy of a mod that wasn't in that game can't be meant.
fn survey_row(s: &App, name: &str) -> Result<Row, String> {
    survey_open(s)?;
    let rows = rows(s);
    let wanted = name.trim();
    let uid = wanted.strip_prefix('#').and_then(|n| n.parse::<u32>().ok());
    let key = rimstack_core::rimworld::id::split_steam(wanted).0;
    rows.iter()
        .find(|r| match uid {
            Some(uid) => r.uid == uid,
            None => r.key == key || r.name.eq_ignore_ascii_case(wanted),
        })
        .cloned()
        .ok_or_else(|| {
            crate::tr!(
                "{} isn't one of the mods in that game",
                format!("{:?}", name)
            )
        })
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::ReportsAsk { on } => {
            if s.settings.prefs.ask_after_games == *on {
                return Ok(match on {
                    true => tr("Asking after games is already on"),
                    false => tr("Asking after games is already off"),
                }
                .into());
            }
            s.settings.prefs.ask_after_games = *on;
            if !on {
                s.sessions.prompt = None;
            }
            s.settings.changed();
            Ok(match on {
                true => tr("RimHub will ask after a game it started whether mods worked").into(),
                false => tr("RimHub won't ask about games").into(),
            })
        }
        Action::SurveyOpen => {
            let session = s
                .sessions
                .prompt
                .take()
                .ok_or_else(|| tr("There is no finished game to answer about").to_owned())?;
            s.sessions.survey = Some(session);
            s.sessions.draft = Draft::default();
            s.reports.reviewing = None;
            // A task of its own: it fills the window, with the layout kept for "Restore" and
            // for when it closes.
            if !s.layout.contains(&Panel::Survey) {
                s.layout.dock_at_root(Panel::Survey, DockEdge::Right, 0.5);
            }
            s.layout.maximize(Panel::Survey);
            Ok(tr("Say which mods worked. Nothing is sent from here").into())
        }
        Action::SurveyDismiss { never } => {
            if s.sessions.prompt.is_none() {
                return Err(tr("There is nothing to dismiss").into());
            }
            s.sessions.prompt = None;
            if *never {
                s.settings.prefs.ask_after_games = false;
                s.settings.changed();
                return Ok(tr("RimHub won't ask about games. Settings can turn it back on").into());
            }
            Ok(tr("Not asking about that game").into())
        }
        Action::SurveyCancel => {
            // Also what the panel's close button does, so no survey is left behind it.
            let open = s.sessions.survey.take().is_some();
            let shown = s.layout.remove(&Panel::Survey);
            if !open && !shown {
                return Err(tr("There is no survey open").into());
            }
            s.sessions.draft = Draft::default();
            s.reports.reviewing = None;
            s.layout_changed();
            Ok(tr("Survey closed").into())
        }
        Action::SurveyAnswer { target, answer } => {
            let row = survey_row(s, target)?;
            let mod_version = s
                .mods
                .get(row.uid)
                .map_or_else(String::new, |m| m.version.clone());
            let workshop_id = crate::unsubscribe::workshop_id(s, row.uid).unwrap_or_default();
            let draft = &mut s.sessions.draft;
            s.reports.reviewing = None;
            match answer {
                Answer::Unknown => draft.answers.remove(&row.key),
                _ => draft.answers.insert(
                    row.key,
                    Given {
                        answer: *answer,
                        mod_version,
                        workshop_id,
                    },
                ),
            };
            draft.revision += 1;
            Ok(crate::tr!("{}: {}", row.name, tr(answer.label())))
        }
        Action::SurveyShowAll => {
            survey_open(s)?;
            s.sessions.draft.all = true;
            s.sessions.draft.revision += 1;
            Ok(tr("Showing every mod of that game").into())
        }
        Action::SurveySearch { text } => {
            survey_open(s)?;
            let draft = &mut s.sessions.draft;
            if draft.search.text != *text {
                draft.search = rune::TextEdit::new(text.as_str());
            }
            // Searching is for the whole list.
            draft.all |= !text.trim().is_empty();
            draft.revision += 1;
            Ok(String::new())
        }
        _ => unreachable!("only session actions reach the sessions"),
    }
}

/// The session in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let one = |session: &Option<Session>| {
        session
            .as_ref()
            .map(|x| serde_json::json!({"time": x.time, "mods": x.ids.len()}))
    };
    serde_json::json!({
        "ask_after_games": s.settings.prefs.ask_after_games,
        "prompt": one(&s.sessions.prompt),
        "prompt_showing": s.sessions.asking(s.live.running).is_some() && s.settings.prefs.ask_after_games,
        "survey": one(&s.sessions.survey),
        "survey_rows": s.sessions.survey.is_some().then(|| {
            let (rows, total) = shown(s);
            serde_json::json!({
                "total": total,
                "shown": rows.iter().map(|r| serde_json::json!({
                    "mod": r.name, "uid": r.uid, "answer": s.sessions.draft.answer(&r.key).key(),
                    "note": format!("{:?}", r.note), "said_before": r.hint,
                })).collect::<Vec<_>>(),
                "answered": s.sessions.draft.answered(),
                "all": s.sessions.draft.all,
                "search": s.sessions.draft.search.text,
            })
        }),
        "game_running": s.live.running,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(time: u64, ids: &[&str]) -> Launch {
        Launch {
            time,
            ids: ids.iter().map(|s| s.to_string()).collect(),
            errors: None,
        }
    }

    fn key_of(app: &App, uid: u32) -> String {
        rule_key(app.mods.get(uid).unwrap())
    }

    fn session(time: u64) -> Session {
        Session {
            time,
            ids: vec!["test.first".into()],
            ..Session::default()
        }
    }

    #[test]
    fn a_launch_just_before_the_game_appeared_is_its_session() {
        let launches = [
            launch(10, &["test.old"]),
            launch(
                1000,
                &["ludeon.rimworld", "ludeon.rimworld.royalty", "test.first"],
            ),
        ];
        let found = started(&launches, &[], 1030).unwrap();
        assert_eq!(found.time, 1000);
        assert_eq!(
            found.ids,
            ["test.first"],
            "the base game and DLC are left out"
        );
        assert_eq!(started(&launches, &[], 1000 + START_WINDOW_SECS + 1), None);
        assert_eq!(started(&[], &[], 5), None);
    }

    #[test]
    fn exit_after_a_rimhub_launch_prompts_once() {
        let mut s = Sessions::default();
        s.observe(false, None, true);
        s.observe(true, Some(session(1)), true);
        assert!(s.prompt.is_none(), "not while it runs");
        s.observe(true, None, true);
        s.observe(false, None, true);
        assert_eq!(s.prompt, Some(session(1)));
        s.prompt = None;
        s.observe(false, None, true);
        assert!(s.prompt.is_none(), "one prompt per session");
    }

    #[test]
    fn a_game_started_outside_or_still_running_asks_nothing() {
        let mut s = Sessions::default();
        s.observe(true, None, true);
        s.observe(false, None, true);
        assert!(s.prompt.is_none(), "started some other way");
        s.observe(true, Some(session(2)), true);
        assert!(s.prompt.is_none(), "still running");
        assert!(s.asking(true).is_none());
        // RimHub's launch, then the game quit and one from Steam ran: that one isn't asked about.
        s.observe(false, None, true);
        s.prompt = None;
        s.observe(true, None, true);
        s.observe(false, None, true);
        assert!(s.prompt.is_none());
    }

    #[test]
    fn one_launch_asks_once_even_if_the_game_is_started_again() {
        let mut s = Sessions::default();
        s.observe_at(true, Some(session(1)), true, 0, "1.6");
        s.observe_at(false, None, true, 90, "1.6");
        let asked = s.prompt.take().unwrap();
        assert_eq!((asked.ended, asked.game.as_str()), (90, "1.6"));
        // Started again from Steam: the same launch is still the newest record.
        s.observe_at(true, Some(session(1)), true, 100, "1.6");
        s.observe_at(false, None, true, 200, "1.6");
        assert!(s.prompt.is_none());
        s.observe_at(true, Some(session(2)), true, 300, "1.6");
        s.observe_at(false, None, true, 400, "1.6");
        assert_eq!(s.prompt.map(|p| p.time), Some(2));
    }

    #[test]
    fn cancelling_the_survey_leaves_the_prompt() {
        let mut app = App::demo();
        assert!(app.apply(&Action::SurveyCancel).is_err());
        app.sessions.survey = Some(session(1));
        app.sessions.prompt = Some(session(2));
        app.apply(&Action::SurveyDismiss { never: false }).unwrap();
        assert!(
            app.sessions.survey.is_some(),
            "Not now keeps an open survey"
        );
        app.apply(&Action::SurveyCancel).unwrap();
        assert!(app.sessions.survey.is_none());
    }

    #[test]
    fn nothing_is_asked_unless_asking_is_on() {
        let mut s = Sessions::default();
        s.observe(true, Some(session(1)), false);
        s.observe(false, None, false);
        assert!(s.prompt.is_none());
    }

    #[test]
    fn a_newer_session_replaces_an_unanswered_one() {
        let mut s = Sessions::default();
        s.observe(true, Some(session(1)), true);
        s.observe(false, None, true);
        s.observe(true, Some(session(2)), true);
        assert!(s.asking(true).is_none(), "hidden while the next game runs");
        s.observe(false, None, true);
        assert_eq!(s.prompt, Some(session(2)));
    }

    #[test]
    fn the_prompt_leads_to_the_survey_or_goes_away() {
        let mut app = App::demo();
        assert!(app.apply(&Action::SurveyOpen).is_err(), "nothing to answer");
        assert!(app.apply(&Action::SurveyDismiss { never: false }).is_err());

        app.apply(&Action::ReportsAsk { on: true }).unwrap();
        app.sessions.prompt = Some(session(5));
        app.apply(&Action::SurveyOpen).unwrap();
        assert_eq!(app.sessions.survey, Some(session(5)));
        assert!(app.sessions.prompt.is_none());

        app.sessions.prompt = Some(session(6));
        app.apply(&Action::SurveyDismiss { never: false }).unwrap();
        assert!(app.sessions.prompt.is_none());
        assert!(
            app.settings.prefs.ask_after_games,
            "Not now keeps asking on"
        );

        app.sessions.prompt = Some(session(7));
        app.apply(&Action::SurveyDismiss { never: true }).unwrap();
        assert!(!app.settings.prefs.ask_after_games, "Don't ask again");
        assert!(app.sessions.prompt.is_none());
    }

    #[test]
    fn turning_asking_off_drops_the_prompt() {
        let mut app = App::demo();
        app.apply(&Action::ReportsAsk { on: true }).unwrap();
        app.sessions.prompt = Some(session(1));
        app.apply(&Action::ReportsAsk { on: false }).unwrap();
        assert!(app.sessions.prompt.is_none());
        let json = describe(&app);
        assert_eq!(json["ask_after_games"], false);
    }

    /// A demo app with a survey open on its first `n` active mods, which are made up: the ones
    /// at 2 and 5 are new, 3 was updated since the game before, 4 lists only 1.4.
    fn surveyed(n: usize) -> (App, Vec<u32>) {
        let mut app = App::demo();
        let uids: Vec<u32> = app.mods.list(Side::Active)[..n].to_vec();
        let keys: Vec<String> = uids
            .iter()
            .map(|&u| rule_key(app.mods.get(u).unwrap()))
            .collect();
        let before: Vec<String> = keys
            .iter()
            .enumerate()
            .filter(|(at, _)| ![2, 5].contains(at))
            .map(|(_, k)| k.clone())
            .collect();
        let chosen = uids.clone();
        app.mods.learn(|uid, m| {
            let Some(at) = chosen.iter().position(|&u| u == uid) else {
                return false;
            };
            m.updated = (at == 3).then_some(900);
            m.latest_game = if at == 4 { "1.4" } else { "1.6" }.into();
            true
        });
        app.apply(&Action::ReportsAsk { on: true }).unwrap();
        app.sessions.prompt = Some(Session {
            time: 1000,
            ids: keys,
            ended: 2000,
            game: "1.6".into(),
            before_time: 500,
            before,
            ..Default::default()
        });
        app.apply(&Action::SurveyOpen).unwrap();
        (app, uids)
    }

    #[test]
    fn yes_on_the_banner_opens_the_survey_panel_and_cancel_closes_it() {
        let (mut app, _) = surveyed(4);
        assert!(app.layout.contains(&Panel::Survey));
        assert!(app.sessions.prompt.is_none());
        app.apply(&Action::SurveyCancel).unwrap();
        assert!(!app.layout.contains(&Panel::Survey));
    }

    #[test]
    fn rows_come_new_then_updated_then_unlisted_then_the_rest() {
        let (app, uids) = surveyed(8);
        let order: Vec<u32> = rows(&app).iter().map(|r| r.uid).collect();
        let notes: Vec<Note> = rows(&app).iter().map(|r| r.note).collect();
        assert_eq!(order.len(), 8);
        let at = |n: usize| order.iter().position(|&u| u == uids[n]).unwrap();
        assert!(at(2) < 2 && at(5) < 2, "new first");
        assert_eq!(at(3), 2, "then updated");
        assert_eq!(at(4), 3, "then the one not listing 1.6");
        assert_eq!(
            notes[..4],
            [
                Note::New,
                Note::New,
                Note::Updated(Some(900)),
                Note::Unlisted
            ]
        );
        let rest: Vec<String> = rows(&app)[4..]
            .iter()
            .map(|r| r.name.to_lowercase())
            .collect();
        let mut sorted = rest.clone();
        sorted.sort();
        assert_eq!(rest, sorted, "the rest by name");
    }

    #[test]
    fn nothing_is_new_without_an_earlier_game() {
        let (mut app, _) = surveyed(6);
        let session = app.sessions.survey.as_mut().unwrap();
        session.before_time = 0;
        session.before.clear();
        assert!(rows(&app).iter().all(|r| r.note != Note::New));
    }

    #[test]
    fn every_row_starts_as_dont_know_and_answers_change() {
        let (mut app, uids) = surveyed(4);
        assert!(
            uids.iter()
                .all(|&u| app.sessions.draft.answer(&key_of(&app, u)) == Answer::Unknown)
        );
        assert_eq!(app.sessions.draft.answered(), 0);
        let said = |app: &mut App, answer| {
            app.apply(&Action::SurveyAnswer {
                target: format!("#{}", uids[0]),
                answer,
            })
            .unwrap()
        };
        said(&mut app, Answer::Worked);
        assert_eq!(
            app.sessions.draft.answer(&key_of(&app, uids[0])),
            Answer::Worked
        );
        said(&mut app, Answer::Didnt);
        assert_eq!(
            app.sessions.draft.answer(&key_of(&app, uids[0])),
            Answer::Didnt
        );
        assert_eq!(app.sessions.draft.answered(), 1);
        said(&mut app, Answer::Unknown);
        assert_eq!(app.sessions.draft.answered(), 0);
        let outside = app.mods.list(Side::Inactive)[0];
        assert!(
            app.apply(&Action::SurveyAnswer {
                target: format!("#{outside}"),
                answer: Answer::Worked,
            })
            .is_err(),
            "a mod that wasn't in that game"
        );
        let json = describe(&app);
        assert_eq!(json["survey_rows"]["answered"], 0);
    }

    #[test]
    fn the_first_fifteen_show_until_show_all_and_search_finds_the_rest() {
        let (mut app, _) = surveyed(20);
        let (first, total) = shown(&app);
        assert_eq!((first.len(), total), (FIRST_ROWS, 20));
        let all = rows(&app);
        app.apply(&Action::SurveyShowAll).unwrap();
        assert_eq!(shown(&app).0.len(), 20);
        let word = all[17].name.to_lowercase();
        app.apply(&Action::SurveySearch { text: word.clone() })
            .unwrap();
        let found = shown(&app).0;
        assert!(found.iter().any(|r| r.uid == all[17].uid));
        assert!(found.iter().all(|r| r.name.to_lowercase().contains(&word)));
        app.apply(&Action::SurveySearch {
            text: "zzzz no such".into(),
        })
        .unwrap();
        assert!(shown(&app).0.is_empty());
        // Searching reaches past the first 15 even before Show all.
        let (mut app, _) = surveyed(20);
        let word = rows(&app)[18].name.to_lowercase();
        app.apply(&Action::SurveySearch { text: word }).unwrap();
        assert!(app.sessions.draft.all);
    }

    #[test]
    fn an_earlier_answer_shows_as_a_hint_and_a_new_one_replaces_it() {
        let (mut app, uids) = surveyed(3);
        let key = rule_key(app.mods.get(uids[1]).unwrap());
        app.sessions.said.insert((key.clone(), "1.6".into()), true);
        app.sessions.said.insert((key, "1.5".into()), false);
        let row = rows(&app)
            .iter()
            .find(|r| r.uid == uids[1])
            .cloned()
            .unwrap();
        assert_eq!(row.hint, Some(true), "this game's answer only");
        assert_eq!(
            app.sessions.draft.answer(&key_of(&app, uids[1])),
            Answer::Unknown
        );
    }

    #[test]
    fn survey_actions_need_an_open_survey() {
        let mut app = App::demo();
        assert!(app.apply(&Action::SurveyShowAll).is_err());
        assert!(
            app.apply(&Action::SurveySearch { text: "a".into() })
                .is_err()
        );
        assert!(
            app.apply(&Action::SurveyAnswer {
                target: "#0".into(),
                answer: Answer::Worked
            })
            .is_err()
        );
    }

    #[test]
    fn a_launch_in_about_xmls_spelling_still_matches_the_installed_mods() {
        let mut app = App::demo();
        let uid = app.mods.list(Side::Active)[0];
        app.mods.learn(|u, m| {
            if u == uid {
                m.id = "Ann.Roads_steam".into();
            }
            u == uid
        });
        let launches = [
            launch(10, &["Ludeon.RimWorld", "Ann.Roads"]),
            launch(
                1000,
                &[
                    "Ludeon.RimWorld",
                    "Ann.Roads_steam",
                    "Ludeon.RimWorld.Royalty",
                ],
            ),
        ];
        let mut found = started(&launches, &[], 1010).unwrap();
        assert_eq!(
            found.ids,
            ["ann.roads"],
            "folded, `_steam` dropped, base game out"
        );
        assert_eq!(found.before, ["ann.roads"]);
        found.ended = 1100;
        found.game = "1.6".into();
        app.sessions.prompt = Some(found);
        app.apply(&Action::SurveyOpen).unwrap();
        let rows = rows(&app);
        assert_eq!(rows.len(), 1, "the installed mod is found");
        assert_ne!(rows[0].note, Note::New, "and isn't called new");
        assert_eq!(rows[0].key, "ann.roads");
    }

    #[test]
    fn closing_the_panel_cancels_the_survey_and_a_saved_workspace_never_holds_it() {
        let (mut app, _) = surveyed(3);
        assert!(app.layout.is_maximized(&Panel::Survey));
        let w = app.workspace();
        assert!(w.screens.values().all(|l| !l.contains(&Panel::Survey)));
        assert!(w.screens.values().all(|l| l.maximized().is_none()));
        let mut kept = app.workspace();
        kept.screens.get_mut(&app.screen).unwrap().dock_at_root(
            Panel::Survey,
            DockEdge::Right,
            0.5,
        );
        app.restore_workspace(kept);
        assert!(!app.layout.contains(&Panel::Survey), "never restored");

        let (mut app, _) = surveyed(3);
        app.apply(&Action::Close {
            panel: Panel::Survey,
        })
        .unwrap();
        assert!(app.sessions.survey.is_none());
        assert_eq!(app.sessions.draft.answered(), 0);
        assert!(!app.layout.contains(&Panel::Survey));
        assert!(app.layout.maximized().is_none());
        // A panel with no survey behind it (an old layout) still closes.
        app.layout.dock_at_root(Panel::Survey, DockEdge::Right, 0.5);
        app.apply(&Action::SurveyCancel).unwrap();
        assert!(!app.layout.contains(&Panel::Survey));
    }

    #[test]
    fn a_changed_version_marks_a_mod_updated_even_without_a_steam_time() {
        let (mut app, uids) = surveyed(4);
        let key = key_of(&app, uids[1]);
        app.mods.learn(|u, m| {
            if u == uids[1] {
                m.version = "2.0".into();
                m.updated = None;
            }
            u == uids[1]
        });
        let session = app.sessions.survey.as_mut().unwrap();
        session
            .before_versions
            .insert(key.clone(), "1.0".to_string());
        let row = rows(&app)
            .iter()
            .find(|r| r.uid == uids[1])
            .cloned()
            .unwrap();
        assert_eq!(row.note, Note::Updated(None));
        // A mod whose version wasn't noted isn't a change.
        let session = app.sessions.survey.as_mut().unwrap();
        session.before_versions.remove(&key);
        let row = rows(&app)
            .iter()
            .find(|r| r.uid == uids[1])
            .cloned()
            .unwrap();
        assert_ne!(row.note, Note::Updated(None));
    }

    #[test]
    fn answers_are_kept_by_package_id_with_the_mod_version_and_names_resolve_among_the_rows() {
        let (mut app, uids) = surveyed(3);
        app.mods.learn(|u, m| {
            if u == uids[0] {
                m.version = "3.1".into();
            }
            u == uids[0]
        });
        let key = key_of(&app, uids[0]);
        let name = app.mods.get(uids[0]).unwrap().name.clone();
        app.apply(&Action::SurveyAnswer {
            target: name.to_uppercase(),
            answer: Answer::Worked,
        })
        .unwrap();
        let given = &app.sessions.draft.answers[&key];
        assert_eq!(
            (given.answer, given.mod_version.as_str()),
            (Answer::Worked, "3.1")
        );
        app.apply(&Action::SurveyAnswer {
            target: key.clone(),
            answer: Answer::Didnt,
        })
        .unwrap();
        assert_eq!(app.sessions.draft.answer(&key), Answer::Didnt);
        let err = app
            .apply(&Action::SurveyAnswer {
                target: "No Such Mod".into(),
                answer: Answer::Worked,
            })
            .unwrap_err();
        assert!(err.contains("isn't one of the mods in that game"), "{err}");
    }

    #[test]
    fn nothing_is_unlisted_when_the_game_version_is_unknown() {
        assert!(unlisted("1.4", "1.6"));
        assert!(unlisted("", "1.6"));
        assert!(!unlisted("1.6", "1.6"));
        assert!(!unlisted("", ""), "no game to compare with");
        assert!(!unlisted("1.4", ""));
    }

    #[test]
    fn rows_are_built_once_until_something_they_use_changes() {
        let (mut app, uids) = surveyed(5);
        let first = rows(&app);
        assert!(Arc::ptr_eq(&first, &rows(&app)), "kept between frames");
        app.mods.learn(|u, m| {
            if u == uids[0] {
                m.latest_game = "1.0".into();
            }
            u == uids[0]
        });
        let after = rows(&app);
        assert!(
            !Arc::ptr_eq(&first, &after),
            "rebuilt when the mods changed"
        );
        assert!(
            after
                .iter()
                .any(|r| r.uid == uids[0] && r.note == Note::Unlisted)
        );
        app.sessions
            .said
            .insert(("some.mod".into(), "1.6".into()), true);
        assert!(
            !Arc::ptr_eq(&after, &rows(&app)),
            "and when what was said did"
        );
    }

    #[test]
    fn the_versions_of_a_launch_are_kept_bounded_and_found_for_the_next_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::launches::Store {
            dir: dir.path().to_path_buf(),
        };
        let ids = vec!["Ann.Roads".to_string()];
        let versions = vec![
            ("ann.roads".to_string(), "1.0".to_string()),
            ("no.version".to_string(), String::new()),
        ];
        store.record_with_versions(&ids, &versions, 100).unwrap();
        store
            .record_with_versions(&ids, &[("ann.roads".into(), "1.1".into())], 200)
            .unwrap();
        let noted = crate::launches::read_versions(&store.versions_file());
        assert_eq!(noted.len(), 2);
        assert_eq!(noted[0].1.len(), 1, "a mod without a version isn't noted");
        let launches = rimstack_core::kept::launches::read(&store.file());
        let found = started(&launches, &noted, 210).unwrap();
        assert_eq!(found.before_time, 100);
        assert_eq!(found.before_versions["ann.roads"], "1.0");
        for at in 0..40 {
            store
                .record_with_versions(&ids, &versions, 300 + at)
                .unwrap();
        }
        assert_eq!(
            crate::launches::read_versions(&store.versions_file()).len(),
            30
        );
    }
}
