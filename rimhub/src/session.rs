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
//! **What the prompt leads to.** "Yes" makes the session the survey target (`Sessions::survey`);
//! the survey itself is a later package, so for now that is all it does. Nothing here sends
//! anything or touches the network.

use rimstack_core::kept::launches::Launch;
use rimstack_core::rimworld::official::{LoadRank, load_rank};

use crate::app::{Action, App};
use crate::language::tr;

/// A launch recorded this long before the game appeared still counts as its start: Steam can
/// take a while to start the process after Play records the launch.
const START_WINDOW_SECS: u64 = 300;

/// One game started from RimHub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// When RimHub launched it, in seconds since 1970.
    pub time: u64,
    /// The mods that were loaded, in order, without the base game and its expansions.
    pub ids: Vec<String>,
    /// When the game exited, in seconds since 1970; 0 until it has.
    pub ended: u64,
    /// The game version it ran on ("1.6"); empty until it has ended.
    pub game: String,
}

impl Session {
    pub fn from_launch(launch: &Launch) -> Session {
        Session {
            time: launch.time,
            ids: launch
                .ids
                .iter()
                .filter(|id| !matches!(load_rank(id), LoadRank::Core | LoadRank::Expansion))
                .cloned()
                .collect(),
            ended: 0,
            game: String::new(),
        }
    }
}

/// The session a game that just appeared belongs to: the newest recorded launch, if it was
/// recorded shortly before `now`. Older than that, or none, means the game was started elsewhere.
pub fn started(launches: &[Launch], now: u64) -> Option<Session> {
    let last = launches.last()?;
    (now.saturating_sub(last.time) <= START_WINDOW_SECS && last.time <= now + START_WINDOW_SECS)
        .then(|| Session::from_launch(last))
}

#[derive(Debug, Default)]
pub struct Sessions {
    /// The game is running, as of the last update.
    was_running: bool,
    /// The newest launch already taken as a session: one launch can't be asked about twice, as
    /// when the game is started again from Steam soon after.
    last_used: u64,
    /// The RimHub-started game that is running now.
    under_way: Option<Session>,
    /// A finished session the player hasn't answered: the banner.
    pub prompt: Option<Session>,
    /// The session the player agreed to answer questions about (the survey is a later package).
    pub survey: Option<Session>,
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
            // The survey itself arrives in a later package: this is where it opens.
            Ok(tr("Thanks. The questions aren't ready yet").into())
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
            if s.sessions.survey.take().is_none() {
                return Err(tr("There is no survey open").into());
            }
            Ok(tr("Survey closed").into())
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

    fn session(time: u64) -> Session {
        Session {
            time,
            ids: vec!["test.first".into()],
            ended: 0,
            game: String::new(),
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
        let found = started(&launches, 1030).unwrap();
        assert_eq!(found.time, 1000);
        assert_eq!(
            found.ids,
            ["test.first"],
            "the base game and DLC are left out"
        );
        assert_eq!(started(&launches, 1000 + START_WINDOW_SECS + 1), None);
        assert_eq!(started(&[], 5), None);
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
}
