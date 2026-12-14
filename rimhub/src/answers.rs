//! The answers page and local marks: saying "worked" or "didn't work" at any time, without a game
//! having run. The marks live in `reports::Store::pending`, the same place a survey's answers are
//! kept, so a mark shows in the mod menu, the About card, a survey and the answers page alike.
//! Nothing is sent from here: Review and Send are `crate::reports`' flow.

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::{Panel, Screen};
use crate::model::{Side, is_official, rule_key};
use crate::reports::{MarkState, PendingAnswer, clean_version};
use crate::session::{Answer, Given};
use crate::{tr, tr_n};
use serde::{Deserialize, Serialize};

/// Which mods the answers page lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    /// Not yet sent for this game version: unmarked, pending and waiting ones.
    #[default]
    ToAnswer,
    /// Marked in any way, to look over or change.
    Answered,
    All,
}

impl Filter {
    pub const ALL: [Filter; 3] = [Filter::ToAnswer, Filter::Answered, Filter::All];

    fn keeps(self, state: Option<MarkState>) -> bool {
        match self {
            Filter::ToAnswer => !matches!(state, Some(MarkState::Sent { .. })),
            Filter::Answered => state.is_some(),
            Filter::All => true,
        }
    }
}

/// The order of the answers page's list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    LoadOrder,
    Name,
    /// Didn't work first, then worked, then unmarked.
    MyAnswer,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::LoadOrder, Sort::Name, Sort::MyAnswer];
}

#[derive(Default)]
pub struct Answers {
    /// Bumped whenever the rows the answers page draws change, for virtual rows.
    pub revision: u64,
    pub filter: Filter,
    pub sort: Sort,
    /// The list shows something else now: the window puts it back at the top.
    pub scroll_reset: bool,
}

impl Answers {
    fn relist(&mut self) {
        self.revision += 1;
        self.scroll_reset = true;
    }
}

/// One active mod on the answers page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub uid: u32,
    pub key: String,
    pub name: String,
    pub id: String,
    pub version: String,
    pub state: Option<MarkState>,
}

/// The rows the answers page shows: the active mods the filter keeps, searched by name or
/// package ID, in the chosen order.
pub struct Shown {
    pub rows: Vec<Row>,
    /// Active mods marked in any way, whether shown or not.
    pub answered: usize,
    /// Active mods with nothing sent for this game version.
    pub to_answer: usize,
    /// All active mods, before the search and the filter.
    pub total: usize,
}

pub fn all_rows(s: &App) -> Vec<Row> {
    let mut rows = Vec::new();
    for &uid in s.mods.list(Side::Active) {
        let Some(m) = s.mods.get(uid) else {
            continue;
        };
        if is_official(m) {
            continue;
        }
        rows.push(Row {
            uid,
            key: rule_key(m),
            name: m.name.clone(),
            id: m.id.clone(),
            version: clean_version(&m.version).unwrap_or_default(),
            state: crate::reports::mark_state(s, uid),
        });
    }
    rows
}

pub fn shown(s: &App) -> Shown {
    let all = all_rows(s);
    let total = all.len();
    let answered = all
        .iter()
        .filter(|r| Filter::Answered.keeps(r.state))
        .count();
    let to_answer = all
        .iter()
        .filter(|r| Filter::ToAnswer.keeps(r.state))
        .count();
    let word = s.reports.search.text.trim().to_lowercase();
    let mut rows: Vec<Row> = all
        .into_iter()
        .filter(|r| {
            if !s.answers.filter.keeps(r.state) {
                return false;
            }
            word.is_empty()
                || r.name.to_lowercase().contains(&word)
                || r.id.to_lowercase().contains(&word)
                || r.key.contains(&word)
        })
        .collect();
    // Stable, so mods that tie keep their load order.
    match s.answers.sort {
        Sort::LoadOrder => {}
        Sort::Name => rows.sort_by_key(|r| r.name.to_lowercase()),
        Sort::MyAnswer => rows.sort_by_key(|r| match r.state.map(MarkState::worked) {
            Some(false) => 0,
            Some(true) => 1,
            None => 2,
        }),
    }
    Shown {
        rows,
        answered,
        to_answer,
        total,
    }
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::AnswersOpen => {
            if s.screen != Screen::Answers {
                s.reports.reviewing = None;
            }
            s.reports.queue_open = false;
            s.show(Screen::Answers);
            if !s.layout.contains(&Panel::Answers) {
                s.layout = Screen::Answers.default_layout();
                s.layout_changed();
            }
            Ok(tr("Mod answers").into())
        }
        Action::AnswersSearch { text } => {
            if s.reports.search.text != *text {
                s.reports.search = rune::TextEdit::new(text.as_str());
                s.answers.relist();
            }
            Ok(String::new())
        }
        Action::AnswersFilter { show } => {
            s.answers.filter = *show;
            s.answers.relist();
            Ok(match show {
                Filter::ToAnswer => tr("Showing mods still to answer").into(),
                Filter::Answered => tr("Showing answered mods").into(),
                Filter::All => tr("Showing every mod").into(),
            })
        }
        Action::AnswersSort { by } => {
            s.answers.sort = *by;
            s.answers.relist();
            Ok(String::new())
        }
        Action::ModAnswer { mods, answer } => mark(s, mods, *answer),
        _ => unreachable!("only answer actions reach here"),
    }
}

/// Marks each mod worked or didn't work for the current RimWorld version, or removes its local
/// mark. Saved to `reports.json` at once. Marking doesn't need Ask after games or a game run.
fn mark(s: &mut App, mods: &[String], answer: Answer) -> Result<String, String> {
    let mut uids = Vec::new();
    for name in mods {
        uids.push(s.named(name)?);
    }
    let game = s.mods.current_game();
    let now = crate::launches::now();
    let mut marked = 0usize;
    let mut removed = 0usize;
    let mut already_pending = false;
    let mut already_sent = false;
    let mut any = false;
    let mut single_name = String::new();
    let mut synced: Vec<(String, Option<Given>)> = Vec::new();
    let mut to_set: Vec<(String, PendingAnswer, String)> = Vec::new();
    let mut to_remove: Vec<String> = Vec::new();

    for uid in uids {
        let Some(m) = s.mods.get(uid) else {
            continue;
        };
        if is_official(m) {
            continue;
        }
        any = true;
        let key = rule_key(m);
        let name = m.name.clone();
        single_name = name.clone();
        let version = clean_version(&m.version).unwrap_or_default();
        let workshop = crate::unsubscribe::workshop_id(s, uid).unwrap_or_default();
        match answer {
            Answer::Unknown => {
                if s.reports.store.pending_for(&key, &game).is_some() {
                    to_remove.push(key);
                }
            }
            Answer::Worked | Answer::Didnt => {
                let worked = answer == Answer::Worked;
                let pending = s.reports.store.pending_for(&key, &game);
                if pending.is_some_and(|p| {
                    p.worked == worked
                        && clean_version(&p.mod_version).unwrap_or_default() == version
                        && p.workshop_id == workshop
                }) {
                    already_pending = true;
                    continue;
                }
                if pending.is_none() && s.reports.store.sent_exact(&key, &game, worked, &version) {
                    already_sent = true;
                    continue;
                }
                let record = PendingAnswer {
                    package_id: key.clone(),
                    game: game.clone(),
                    worked,
                    mod_version: version.clone(),
                    workshop_id: workshop.clone(),
                    time: now,
                };
                to_set.push((key.clone(), record, name));
                synced.push((
                    key,
                    Some(Given {
                        answer,
                        mod_version: version,
                        workshop_id: workshop,
                    }),
                ));
            }
        }
    }
    if !any {
        return Err(tr("Core and DLC can't be marked").into());
    }
    for key in to_remove {
        if s.reports.store.remove_pending(&key, &game) {
            removed += 1;
            synced.push((key, None));
        }
    }
    for (_key, record, name) in to_set {
        if s.reports.store.set_pending(record) {
            marked += 1;
            single_name = name;
        }
    }
    if marked == 0 && removed == 0 {
        if already_sent {
            return Ok(tr("That mark is already sent").into());
        }
        if already_pending {
            return Ok(tr("That mark is already set").into());
        }
        return Err(tr("No mark to remove").into());
    }
    // An open survey for this game sees the shared store's answer too.
    if let Some(session) = &s.sessions.survey {
        let survey_game = if session.game.is_empty() {
            game.clone()
        } else {
            session.game.clone()
        };
        if survey_game == game {
            let ids = session.ids.clone();
            let mut changed = false;
            for (key, given) in &synced {
                if !ids.iter().any(|id| id == key) {
                    continue;
                }
                match given {
                    None => changed |= s.sessions.draft.answers.remove(key).is_some(),
                    Some(g) => {
                        if s.sessions.draft.answers.get(key) != Some(g) {
                            s.sessions.draft.answers.insert(key.clone(), g.clone());
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                s.sessions.draft.revision += 1;
            }
        }
    }
    s.reports.reviewing = None;
    s.answers.revision += 1;
    crate::reports::save_now(s);
    if removed > 0 && marked == 0 {
        return Ok(tr_n!(
            removed,
            "Removed the mark from {} mod",
            "Removed the mark from {} mods"
        ));
    }
    let worked = answer == Answer::Worked;
    if marked == 1 && mods.len() == 1 {
        return Ok(match worked {
            true => tr!("Marked {} as worked on RimWorld {}", single_name, game),
            false => tr!("Marked {} as didn't work on RimWorld {}", single_name, game),
        });
    }
    Ok(match worked {
        true => tr_n!(
            marked,
            "Marked {} mod as worked on RimWorld {}",
            "Marked {} mods as worked on RimWorld {}",
            game
        ),
        false => tr_n!(
            marked,
            "Marked {} mod as didn't work on RimWorld {}",
            "Marked {} mods as didn't work on RimWorld {}",
            game
        ),
    })
}

/// The answers page in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let shown = shown(s);
    serde_json::json!({
        "open": s.screen == Screen::Answers,
        "search": s.reports.search.text,
        "show": s.answers.filter,
        "sort": s.answers.sort,
        "pending": crate::reports::pending_count(s),
        "answered": shown.answered,
        "total": shown.total,
        "rows": shown.rows.iter().map(|r| serde_json::json!({
            "mod": r.name,
            "uid": r.uid,
            "package_id": r.id,
            "state": r.state.map(|x| x.key()),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::reports::{Fake, MarkState, Store};
    use crate::session::Answer;
    use rune::{Env, Runtime};
    use std::sync::Arc;

    fn active(s: &App, n: usize) -> Vec<u32> {
        s.mods
            .list(Side::Active)
            .iter()
            .copied()
            .filter(|&u| s.mods.get(u).is_some_and(|m| !is_official(m)))
            .take(n)
            .collect()
    }

    /// Give selected mods package IDs and versions a report can carry.
    fn named(s: &mut App, uids: &[u32]) {
        let picked = uids.to_vec();
        s.mods.learn(|uid, m| {
            let Some(at) = picked.iter().position(|&u| u == uid) else {
                return false;
            };
            m.id = format!("madeup.answer{at}");
            m.version = format!("1.{}", at);
            true
        });
    }

    fn served() -> (App, Arc<Fake>) {
        let mut app = App::demo();
        let fake = Arc::new(Fake::default());
        app.reports.use_sender(fake.clone());
        app.apply(&Action::ReportsUrl {
            url: "https://reports.example".into(),
        })
        .unwrap();
        (app, fake)
    }

    fn step(rt: &mut Runtime<App>) {
        for n in 0..3 {
            rt.frame(f64::from(n) / 60.0);
            rt.settle_all();
        }
    }

    #[test]
    fn marking_from_the_menu_marks_removes_and_follows_selection() {
        let mut app = App::demo();
        let uids = active(&app, 2);
        let uid = uids[0];
        let offers = |app: &App| {
            crate::mod_menu::mod_entries(app, uid)
                .iter()
                .any(|e| matches!(e, crate::mod_menu::Entry::Item(i) if i.id == "answer-worked"))
        };
        // A mod that says it supports this version has nothing to mark in its menu.
        app.mods.learn(|u, m| {
            if uids.contains(&u) {
                m.latest_game = "1.6".into();
            }
            uids.contains(&u)
        });
        assert!(!offers(&app));
        app.mods.learn(|u, m| {
            if uids.contains(&u) {
                m.latest_game = "1.4".into();
            }
            uids.contains(&u)
        });
        assert!(offers(&app));
        app.apply(&Action::Select {
            name: format!("#{uid}"),
        })
        .unwrap();
        let entries = crate::mod_menu::mod_entries(&app, uid);
        let worked = entries
            .iter()
            .find_map(|e| match e {
                crate::mod_menu::Entry::Item(i) if i.id == "answer-worked" => Some(i.clone()),
                _ => None,
            })
            .expect("worked entry on a mod's menu");
        assert_eq!(worked.title, "Worked on RimWorld 1.6");
        assert!(matches!(
            worked.action,
            Action::ModAnswer {
                answer: Answer::Worked,
                ..
            }
        ));
        let didnt = entries
            .iter()
            .find_map(|e| match e {
                crate::mod_menu::Entry::Item(i) if i.id == "answer-didnt" => Some(i.clone()),
                _ => None,
            })
            .expect("didn't work entry");
        assert_eq!(didnt.title, "Didn't work on RimWorld 1.6");
        // Marking works with Ask after games off.
        assert!(!app.settings.prefs.ask_after_games);
        app.apply(&worked.action).unwrap();
        assert_eq!(app.reports.store.pending.len(), 1);
        assert_eq!(crate::reports::pending_count(&app), 1);
        assert_eq!(
            crate::reports::mark_state(&app, uid),
            Some(MarkState::Pending { worked: true })
        );
        let entries = crate::mod_menu::mod_entries(&app, uid);
        assert!(entries.iter().any(|e| matches!(
            e,
            crate::mod_menu::Entry::Item(i) if i.id == "answer-remove" && i.title == "Remove the mark"
        )));
        assert!(entries.iter().any(|e| matches!(
            e,
            crate::mod_menu::Entry::Item(i) if i.id == "answer-worked" && i.checked
        )));
        app.apply(&Action::ModAnswer {
            mods: vec![format!("#{uid}")],
            answer: Answer::Unknown,
        })
        .unwrap();
        assert!(app.reports.store.pending.is_empty());
        // Multi-selection labels say how many mods are marked.
        let names: Vec<String> = uids.iter().map(|u| format!("#{u}")).collect();
        app.apply(&Action::SelectMods {
            mods: names,
            how: crate::selection::How::Only,
        })
        .unwrap();
        let entries = crate::mod_menu::mod_entries(&app, uid);
        let title = entries
            .iter()
            .find_map(|e| match e {
                crate::mod_menu::Entry::Item(i) if i.id == "answer-worked" => Some(i.title.clone()),
                _ => None,
            })
            .unwrap();
        assert!(
            title.contains("2 mods") && title.contains("RimWorld 1.6"),
            "{title}"
        );
    }

    #[test]
    fn the_about_card_has_the_same_controls_and_state() {
        let mut app = App::demo();
        let uid = active(&app, 1)[0];
        app.apply(&Action::Select {
            name: format!("#{uid}"),
        })
        .unwrap();
        app.apply(&Action::DetailsTab {
            tab: crate::workbench::DetailsTab::About,
        })
        .unwrap();
        let mut rt = Runtime::new(app, crate::ui::view, (1920.0, 1080.0), Env::new(true, 1.0));
        step(&mut rt);
        assert!(rt.find("details-mark-state").is_some());
        assert!(rt.find("details-mark-worked").is_some());
        assert!(rt.find("details-mark-didnt").is_some());
        rt.click("details-mark-worked");
        step(&mut rt);
        assert_eq!(
            crate::reports::mark_state(&rt.state, uid),
            Some(MarkState::Pending { worked: true })
        );
        assert!(rt.find("details-mark-remove").is_some());
        rt.click("details-mark-remove");
        step(&mut rt);
        assert_eq!(crate::reports::mark_state(&rt.state, uid), None);
    }

    #[test]
    fn marks_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::demo();
        app.reports.dir = Some(dir.path().to_path_buf());
        let uid = active(&app, 1)[0];
        let key = rule_key(app.mods.get(uid).unwrap());
        app.apply(&Action::ModAnswer {
            mods: vec![format!("#{uid}")],
            answer: Answer::Didnt,
        })
        .unwrap();
        let read = Store::read(dir.path());
        let kept = read.pending_for(&key, "1.6").expect("pending on disk");
        assert!(!kept.worked);
        let mut again = App::demo();
        again.reports.store = read;
        assert_eq!(
            crate::reports::mark_state(&again, uid),
            Some(MarkState::Pending { worked: false })
        );
    }

    #[test]
    fn the_indicator_counts_pending_answers_and_its_queue_opens_the_page() {
        let app = App::demo();
        let uids = active(&app, 3);
        let mut rt = Runtime::new(app, crate::ui::view, (1440.0, 880.0), Env::new(true, 1.0));
        step(&mut rt);
        assert!(rt.find("answers-indicator").is_none());
        rt.update(|s, _| {
            for (at, &uid) in uids.iter().enumerate() {
                s.apply(&Action::ModAnswer {
                    mods: vec![format!("#{uid}")],
                    answer: if at == 1 {
                        Answer::Didnt
                    } else {
                        Answer::Worked
                    },
                })
                .unwrap();
            }
        });
        rt.frame(0.0);
        rt.settle_all();
        let badge = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("answers-indicator"))
            .expect("indicator shows");
        assert_eq!(badge.label.as_deref(), Some("3 answers to send"));
        // The indicator opens the send queue; from there, the page.
        rt.click("answers-indicator");
        step(&mut rt);
        assert!(rt.state.reports.queue_open);
        rt.click("answers-queue-page");
        step(&mut rt);
        assert_eq!(rt.state.screen, Screen::Answers);
        assert!(rt.find("answers-title").is_some());
        assert!(rt.find("answers-filter").is_some());
        let first = uids[0];
        assert!(rt.find(&format!("answers-row-{first}")).is_some());
    }

    #[test]
    fn sent_answers_are_hidden_until_shown_and_a_version_change_makes_them_untouched_again() {
        let (mut app, fake) = served();
        let uids = active(&app, 1);
        let uid = uids[0];
        named(&mut app, &uids);
        let key = rule_key(app.mods.get(uid).unwrap());
        app.apply(&Action::ModAnswer {
            mods: vec![format!("#{uid}")],
            answer: Answer::Worked,
        })
        .unwrap();
        app.apply(&Action::AnswersOpen).unwrap();
        app.apply(&Action::SurveyPreview).unwrap();
        app.apply(&Action::SurveySend).unwrap();
        assert_eq!(fake.posted.lock().unwrap().len(), 1);
        assert!(app.reports.store.pending.is_empty());
        assert_eq!(
            app.reports.store.sent_answer(&key, "1.6", "1.0"),
            Some(true)
        );
        let view = shown(&app);
        assert_eq!(view.answered, 1);
        assert!(view.rows.iter().all(|r| r.uid != uid), "hidden by default");
        app.apply(&Action::AnswersFilter {
            show: Filter::Answered,
        })
        .unwrap();
        let view = shown(&app);
        assert_eq!(
            view.rows
                .iter()
                .find(|r| r.uid == uid)
                .and_then(|r| r.state),
            Some(MarkState::Sent { worked: true })
        );
        app.apply(&Action::AnswersFilter {
            show: Filter::ToAnswer,
        })
        .unwrap();
        // The mod updates: the old answer no longer counts for this version.
        app.mods.learn(|u, m| {
            if u == uid {
                m.version = "2.0".into();
            }
            u == uid
        });
        let view = shown(&app);
        assert_eq!(view.answered, 0);
        assert!(view.rows.iter().any(|r| r.uid == uid && r.state.is_none()));
    }

    #[test]
    fn review_then_send_works_from_the_answers_page() {
        let (mut app, fake) = served();
        let uids = active(&app, 2);
        named(&mut app, &uids);
        for (at, &uid) in uids.iter().enumerate() {
            app.apply(&Action::ModAnswer {
                mods: vec![format!("#{uid}")],
                answer: if at == 0 {
                    Answer::Worked
                } else {
                    Answer::Didnt
                },
            })
            .unwrap();
        }
        assert!(fake.posted.lock().unwrap().is_empty());
        app.apply(&Action::AnswersOpen).unwrap();
        app.apply(&Action::SurveyPreview).unwrap();
        let reviewed = app.reports.reviewing.clone().expect("review on show");
        assert!(reviewed.page);
        assert_eq!(reviewed.lines.len(), 2);
        assert!(
            fake.posted.lock().unwrap().is_empty(),
            "nothing sent before Send"
        );
        app.apply(&Action::SurveySend).unwrap();
        let posted = fake.posted.lock().unwrap().clone();
        assert_eq!(posted.len(), 1);
        assert_eq!(posted[0].1, reviewed.body);
        assert!(app.reports.store.pending.is_empty());
        assert!(app.reports.store.outbox.is_empty());
        assert_eq!(app.reports.store.sent.len(), 1);
        assert_eq!(crate::reports::pending_count(&app), 0);
        assert!(matches!(
            app.reports.sends.last().unwrap().state,
            crate::reports::Delivery::Sent
        ));
    }

    #[test]
    fn marks_and_survey_answers_share_one_store() {
        let mut app = App::demo();
        let uids = active(&app, 2);
        named(&mut app, &uids);
        let keys: Vec<String> = uids
            .iter()
            .map(|&u| rule_key(app.mods.get(u).unwrap()))
            .collect();
        app.apply(&Action::ModAnswer {
            mods: vec![format!("#{}", uids[0])],
            answer: Answer::Worked,
        })
        .unwrap();
        app.sessions.prompt = Some(crate::session::Session {
            time: 1_000,
            ids: keys,
            ended: 2_000,
            game: "1.6".into(),
            ..Default::default()
        });
        app.apply(&Action::SurveyOpen).unwrap();
        assert_eq!(
            app.sessions
                .draft
                .answer(&rule_key(app.mods.get(uids[0]).unwrap())),
            Answer::Worked,
            "a manual mark opens in the banner's survey"
        );
        app.apply(&Action::SurveyAnswer {
            target: format!("#{}", uids[1]),
            answer: Answer::Didnt,
        })
        .unwrap();
        assert_eq!(
            crate::reports::mark_state(&app, uids[1]),
            Some(MarkState::Pending { worked: false }),
            "a survey answer shows on the answers page and About card"
        );
        assert_eq!(crate::reports::pending_count(&app), 2);
    }

    #[test]
    fn nothing_is_sent_before_review_and_the_privacy_note_names_manual_marks() {
        let (mut app, fake) = served();
        let uid = active(&app, 1)[0];
        assert!(!app.settings.prefs.ask_after_games);
        app.apply(&Action::ModAnswer {
            mods: vec![format!("#{uid}")],
            answer: Answer::Worked,
        })
        .unwrap();
        assert!(fake.posted.lock().unwrap().is_empty());
        assert!(app.reports.store.outbox.is_empty());
        let err = app.apply(&Action::SurveySend).unwrap_err();
        assert!(err.contains("See what will be sent"), "{err}");
        assert!(fake.posted.lock().unwrap().is_empty());
        let note = crate::reports::privacy_note().join(" ");
        assert!(note.contains("mod's menu"), "{note}");
        assert!(note.contains("answers page"), "{note}");
        assert!(
            note.contains("nothing is sent until you press Send"),
            "{note}"
        );
    }
}
