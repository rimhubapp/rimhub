use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};

use rimstack_core::base::watch;
use rimstack_core::sources::changes::{self, AtLaunch, Fetching, Note};
use rimstack_core::sources::downloads::{self, Changed};

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Screen;
use crate::model::Side;
use crate::tr_n;

pub mod applied;
pub mod remote;

const MOST_ASKED: usize = 40;
const MOST_NOTES: usize = 4;
pub const PAGE_SIZE: usize = 40;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Only {
    #[default]
    All,
    Active,
    Inactive,
}

#[derive(Default)]
pub struct Updates {
    file: Option<PathBuf>,
    input: Option<(PathBuf, u64)>,
    pending: Option<Receiver<Scan>>,
    rows: Vec<Changed>,
    based_on_launch: bool,
    /// Seconds since the Unix epoch, from a captured launch or the game's log.
    pub last_start: Option<u64>,
    launched: Option<u64>,
    pub only: Only,
    pub page: usize,
    fetching: Option<(Receiver<Fetching>, mpsc::Sender<()>)>,
    pub progress: Option<(usize, usize)>,
    pub refused: bool,
    notes: BTreeMap<String, Vec<Note>>,
    /// Updates waiting upstream: Steam and Git asked (`remote`).
    pub remote: remote::Remote,
}

struct Scan {
    rows: Vec<Changed>,
    last_start: Option<u64>,
    based_on_launch: bool,
}

pub fn attach(app: &mut App, headless: bool) {
    app.mod_updates = Updates {
        file: (!headless && app.game.is_some())
            .then(|| crate::lists::default_dirs().0)
            .flatten()
            .and_then(|lists| Some(lists.parent()?.join("at-launch.json"))),
        ..Updates::default()
    };
    remote::attach(app, headless);
}

pub fn launched(app: &mut App) {
    if app.mod_updates.file.is_none() {
        return;
    }
    app.mod_updates.launched = Some(now());
    let _ = poll(app);
}

impl Updates {
    pub fn log_changed(&mut self) {
        if !self.based_on_launch {
            self.input = None;
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn poll(app: &mut App) -> bool {
    let mut changed = remote::poll(app);
    let s = &mut app.mod_updates;
    if let (Some(game), Some(file)) = (&app.game, &s.file) {
        let input = (game.config.clone(), game.mod_stamp);
        // Serialize capture and refresh so a late write can't replace a newer baseline.
        if s.pending.is_none() && (s.input.as_ref() != Some(&input) || s.launched.is_some()) {
            let file = file.clone();
            let log = game.settings_dir().join("Player.log");
            let steam = game.paths.steam_record();
            let library = game.library.clone();
            let launched = s.launched.take();
            let wake = app.waker.clone();
            let (tx, rx) = mpsc::channel();
            s.input = Some(input);
            s.pending = Some(rx);
            s.rows.clear();
            s.page = 0;
            s.notes.clear();
            s.fetching = None;
            s.progress = None;
            s.refused = false;
            changed = true;
            std::thread::spawn(move || {
                let times = steam
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .map(|record| rimstack_core::rimworld::workshop::installed_times(&record));
                let baseline = launched.map(|time| AtLaunch {
                    time,
                    workshop: times.clone().unwrap_or_default(),
                });
                if let Some(record) = &baseline
                    && let Err(why) = record.write(&file)
                {
                    eprintln!("rimhub: {why}");
                }
                let baseline = baseline.or_else(|| AtLaunch::read(&file));
                let logged = watch::changed_at(&log) / 1000;
                let last = changes::counted_from(launched, Some(logged).filter(|&time| time > 0));
                let times = times.unwrap_or_default();
                let mut rows = Vec::new();
                if let Some((time, updated)) = changes::since(baseline.as_ref(), last, &times) {
                    let items = downloads::items(&library, &HashSet::new());
                    rows = downloads::changed(&items, &updated, &times);
                    for (mod_id, m) in library.ids().filter(|(_, m)| m.git) {
                        let mut notes = changes::git_notes(&m.path, time);
                        if let Some(newest) = notes.first().map(|n| n.time) {
                            notes.truncate(MOST_NOTES);
                            rows.push(Changed {
                                git: true,
                                id: m.path.to_string_lossy().into_owned(),
                                mod_id,
                                name: m.display_name().to_string(),
                                active: false,
                                was: time,
                                now: Some(newest),
                                notes,
                            });
                        }
                    }
                }
                let _ = tx.send(Scan {
                    rows,
                    last_start: baseline.as_ref().map(|record| record.time).or(last),
                    based_on_launch: baseline.is_some(),
                });
                if let Some(wake) = wake {
                    wake();
                }
            });
        }
    }
    if let Some(rx) = &s.pending {
        match rx.try_recv() {
            Ok(scan) => {
                if s.launched.is_none()
                    && app.game.as_ref().is_some_and(|game| {
                        s.input.as_ref() == Some(&(game.config.clone(), game.mod_stamp))
                    })
                {
                    s.rows = scan.rows;
                    s.based_on_launch = scan.based_on_launch;
                    s.last_start = scan.last_start;
                }
                s.pending = None;
                changed = true;
                if let Some(wake) = &app.waker {
                    wake();
                }
            }
            Err(TryRecvError::Disconnected) => {
                s.pending = None;
                changed = true;
            }
            Err(TryRecvError::Empty) => {}
        }
    }
    let mut finished = false;
    if let Some((rx, _stop)) = &s.fetching {
        loop {
            let event = match rx.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            };
            changed = true;
            match event {
                Fetching::Fetched { id, notes } => {
                    s.notes.insert(id, notes);
                }
                Fetching::Under { done } => {
                    s.refused = false;
                    if let Some((_, total)) = s.progress {
                        s.progress = Some((done, total));
                        finished = done == total;
                    }
                }
                Fetching::Waiting { .. } => {
                    s.refused = true;
                }
                Fetching::GaveUp { .. } => {
                    s.refused = true;
                    finished = true;
                }
            }
        }
    }
    if finished {
        s.progress = None;
        s.fetching = None;
        changed = true;
    }
    changed
}

pub struct Row<'a> {
    pub uid: u32,
    pub active: bool,
    pub day: String,
    pub changed: &'a Changed,
    pub notes: &'a [Note],
}

pub fn count(app: &App) -> usize {
    app.mod_updates.rows.len()
}

pub fn workshop_available(app: &App) -> bool {
    app.mod_updates.rows.iter().any(|row| !row.git)
}

pub fn rows(app: &App) -> Vec<Row<'_>> {
    let installed: std::collections::HashMap<_, _> = Side::ALL
        .into_iter()
        .flat_map(|side| {
            app.mods.list(side).iter().filter_map(move |&uid| {
                let id = if app.game.is_none() {
                    rimstack_core::mods::library::ModId::new(uid, 0)
                } else {
                    app.mods.get(uid)?.installed?
                };
                Some((id, (uid, side == Side::Active)))
            })
        })
        .collect();
    let mut rows: Vec<_> = app
        .mod_updates
        .rows
        .iter()
        .filter_map(|changed| {
            let &(uid, active) = installed.get(&changed.mod_id)?;
            match app.mod_updates.only {
                Only::Active if !active => return None,
                Only::Inactive if active => return None,
                _ => {}
            }
            let day = changed
                .now
                .and_then(|time| chrono::DateTime::from_timestamp(i64::try_from(time).ok()?, 0))
                .map_or_else(String::new, |date| {
                    date.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d")
                        .to_string()
                });
            let notes = if changed.git {
                &changed.notes
            } else {
                app.mod_updates
                    .notes
                    .get(&changed.id)
                    .map_or(&[][..], Vec::as_slice)
            };
            Some(Row {
                uid,
                active,
                day,
                changed,
                notes,
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        b.day
            .cmp(&a.day)
            .then(b.active.cmp(&a.active))
            .then(b.changed.now.cmp(&a.changed.now))
            .then(a.uid.cmp(&b.uid))
    });
    rows
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::ChangedOpen => {
            app.show(Screen::Downloads);
            app.downloads.section = crate::downloads::Section::Updates;
            app.run(&Action::Open {
                panel: crate::layout::Panel::Downloads,
            })?;
        }
        Action::ChangedFilter { only } => {
            app.mod_updates.only = *only;
            app.mod_updates.page = 0;
        }
        Action::ChangedPage { page } => {
            let last = rows(app).len().saturating_sub(1) / PAGE_SIZE;
            app.mod_updates.page = (*page).min(last);
        }
        Action::ChangedShow { uid } => {
            if !rows(app).iter().any(|row| row.uid == *uid) {
                return Err(tr("That mod is no longer in the update list.").into());
            }
            app.show(Screen::Mods);
            let panel = if app
                .mods
                .place(*uid)
                .is_some_and(|(side, _)| side == Side::Active)
            {
                crate::layout::Panel::Active
            } else {
                crate::layout::Panel::Inactive
            };
            app.run(&Action::Open { panel })?;
            return app.run(&Action::Select {
                name: format!("#{uid}"),
            });
        }
        Action::ChangedOpenNotes { uid } => {
            let id = rows(app)
                .into_iter()
                .find(|row| row.uid == *uid && !row.changed.git)
                .map(|row| row.changed.id.clone())
                .ok_or_else(|| {
                    tr("There is no Workshop change notes page for this mod.").to_owned()
                })?;
            app.opening.push(crate::info::Opening::Page(format!(
                "https://steamcommunity.com/sharedfiles/filedetails/changelog/{id}"
            )));
        }
        Action::ChangedFetchNotes => {
            let s = &mut app.mod_updates;
            if s.fetching.is_some() {
                return Err(tr("Already fetching change notes.").into());
            }
            if s.file.is_none() {
                return Err(tr("Fetching change notes needs an installed game.").into());
            }
            let mut asked: Vec<_> = s
                .rows
                .iter()
                .filter(|r| {
                    !r.git
                        && s.notes
                            .get(&r.id)
                            .is_none_or(|notes| notes.iter().any(|note| note.time == 0))
                })
                .map(|r| (r.id.clone(), r.was, r.now))
                .collect();
            asked.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
            let asked: Vec<_> = asked
                .into_iter()
                .take(MOST_ASKED)
                .map(|(id, was, _)| (id, was))
                .collect();
            let total = asked.len();
            if total == 0 {
                return Ok(tr("No Workshop change notes to fetch.").into());
            }
            let (tx, rx) = mpsc::channel();
            let (stop, alive) = mpsc::channel::<()>();
            let wake = app.waker.clone();
            s.fetching = Some((rx, stop));
            s.progress = Some((0, total));
            s.refused = false;
            std::thread::spawn(move || {
                changes::fetch_notes(
                    &asked,
                    MOST_NOTES,
                    &|id| {
                        if alive.try_recv() == Err(TryRecvError::Disconnected) {
                            return Err(changes::NotesProblem::Refused { wait: None });
                        }
                        changes::fetch_steam_notes(id)
                    },
                    &|delay| {
                        let _ = alive.recv_timeout(delay);
                    },
                    &now,
                    &mut |event| {
                        if tx.send(event).is_ok()
                            && let Some(wake) = &wake
                        {
                            wake();
                        }
                    },
                )
            });
            return Ok(tr_n!(
                total,
                "Fetching notes for {} mod",
                "Fetching notes for {} mods"
            ));
        }
        _ => unreachable!(),
    }
    Ok(tr_n!(
        count(app),
        "{} mod changed since the game was last started",
        "{} mods changed since the game was last started"
    ))
}

pub fn scene(app: &mut App) {
    use rimstack_core::mods::library::ModId;
    for (idx, side) in [Side::Active, Side::Inactive].into_iter().enumerate() {
        let uid = app.mods.list(side)[0];
        let name = app.mods.get(uid).unwrap().name.clone();
        app.mod_updates.rows.push(Changed {
            git: idx == 0,
            id: (2009463077 + idx).to_string(),
            mod_id: ModId::new(uid, 0),
            name,
            active: side == Side::Active,
            was: 1_760_000_000,
            now: Some(1_760_086_400 - idx as u64 * 60),
            notes: if idx == 0 {
                vec![Note {
                    time: 1_760_086_400,
                    text: "Fixed an issue loading saved settings.".into(),
                }]
            } else {
                Vec::new()
            },
        });
    }
    app.show(Screen::Downloads);
    app.downloads.section = crate::downloads::Section::Updates;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_baseline_ignores_new_subscriptions_and_reports_changed_versions() {
        use rimstack_core::rimworld::paths::Paths;
        use std::fs;
        use std::sync::Arc;
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let paths = Paths {
            game: Some(root.join("Game")),
            config: Some(root.join("Player")),
            workshop: Some(root.join("workshop/content/294100")),
            game_version: Some("1.6".into()),
            ..Default::default()
        };
        let config = paths.mods_config().unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "<ModsConfigData><activeMods /></ModsConfigData>").unwrap();
        for (id, key) in [("123", "test.first"), ("456", "test.second")] {
            let about = paths.workshop.as_ref().unwrap().join(id).join("About");
            fs::create_dir_all(&about).unwrap();
            fs::write(
                about.join("About.xml"),
                format!(
                    "<ModMetaData><name>{key}</name><packageId>{key}</packageId></ModMetaData>"
                ),
            )
            .unwrap();
        }
        let stamp = paths.steam_record().unwrap();
        fs::write(
            &stamp,
            r#""WorkshopItemsInstalled" { "123" { "timeupdated" "11" } }"#,
        )
        .unwrap();
        let install = crate::game::Game::load(root.to_path_buf(), &paths).unwrap();
        let mut app = App::with(
            crate::model::Mods::new(
                install.library.active.clone(),
                install.library.inactive.clone(),
            ),
            "test",
        );
        app.game = Some(install);
        let file = root.join("RimHub/at-launch.json");
        app.mod_updates.file = Some(file.clone());
        let (wake, woke) = mpsc::channel();
        app.waker = Some(Arc::new(move || {
            let _ = wake.send(());
        }));
        let settle = |app: &mut App| {
            while app.mod_updates.pending.is_some() {
                woke.recv_timeout(Duration::from_secs(5)).unwrap();
                poll(app);
            }
        };
        launched(&mut app);
        settle(&mut app);
        let record = AtLaunch::read(&file).unwrap();
        assert_eq!(record.workshop["123"], 11);
        assert_eq!(app.mod_updates.last_start, Some(record.time));
        assert_eq!(count(&app), 0);

        fs::write(
            &stamp,
            r#""WorkshopItemsInstalled" {
            "123" { "timeupdated" "12" } "456" { "timeupdated" "13" }
        }"#,
        )
        .unwrap();
        app.game.as_mut().unwrap().mod_stamp += 1;
        poll(&mut app);
        settle(&mut app);
        let found = rows(&app);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].changed.id, "123");
        assert_eq!(found[0].changed.now, Some(12));

        fs::remove_file(stamp).unwrap();
        app.game.as_mut().unwrap().mod_stamp += 1;
        poll(&mut app);
        settle(&mut app);
        assert_eq!(count(&app), 0);
        assert_eq!(AtLaunch::read(&file).unwrap().workshop["123"], 11);
    }

    #[test]
    fn a_scan_from_an_earlier_library_cannot_change_the_alert_card() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("ModsConfig.xml");
        let mut app = App::demo();
        let (tx, rx) = mpsc::channel();
        app.game = Some(crate::game::Game::at(config.clone(), Default::default()));
        app.mod_updates.input = Some((config, 0));
        app.mod_updates.pending = Some(rx);
        app.game.as_mut().unwrap().mod_stamp = 1;
        tx.send(Scan {
            rows: Vec::new(),
            last_start: Some(77),
            based_on_launch: true,
        })
        .unwrap();
        assert!(poll(&mut app));
        assert_eq!(app.mod_updates.last_start, None);
    }

    #[test]
    fn a_steam_refusal_shows_and_a_successful_retry_clears_it() {
        let mut app = App::demo();
        let (tx, rx) = mpsc::channel();
        let (stop, _alive) = mpsc::channel();
        app.mod_updates.fetching = Some((rx, stop));
        app.mod_updates.progress = Some((0, 1));
        tx.send(Fetching::Waiting {
            done: 0,
            resume: 30,
        })
        .unwrap();
        assert!(poll(&mut app));
        assert!(app.mod_updates.refused);
        tx.send(Fetching::Under { done: 1 }).unwrap();
        assert!(poll(&mut app));
        assert!(!app.mod_updates.refused);
        assert_eq!(app.mod_updates.progress, None);
    }

    #[test]
    fn update_filters_follow_the_current_load_order_and_show_the_mod() {
        let mut app = App::demo();
        scene(&mut app);
        let shown = rows(&app);
        assert_eq!(shown.len(), 2);
        assert!(shown[0].active);
        let uid = shown[1].uid;
        app.apply(&Action::ChangedFilter {
            only: Only::Inactive,
        })
        .unwrap();
        assert_eq!(rows(&app)[0].uid, uid);
        app.apply(&Action::ChangedOpenNotes { uid }).unwrap();
        assert!(
            matches!(&app.opening[0], crate::info::Opening::Page(url) if url.ends_with("/2009463078"))
        );
        app.apply(&Action::ChangedShow { uid }).unwrap();
        assert_eq!(app.selected, Some(uid));
    }

    #[test]
    fn downloads_card_filters_and_opens_a_mod_with_pointer_controls() {
        let mut app = App::demo();
        scene(&mut app);
        let active = app.mods.list(Side::Active)[0];
        let inactive = app.mods.list(Side::Inactive)[0];
        let mut rt = rune::Runtime::new(
            app,
            crate::ui::view,
            (1440.0, 880.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        assert!(
            rt.find(&format!("downloads-changed-row-{active}"))
                .is_some()
        );
        rt.click("downloads-changed-filter-inactive");
        rt.frame(2.0 / 60.0);
        rt.settle_all();
        assert!(
            rt.find(&format!("downloads-changed-row-{active}"))
                .is_none()
        );
        rt.click(&format!("downloads-changed-show-{inactive}"));
        rt.frame(3.0 / 60.0);
        assert_eq!(rt.state.selected, Some(inactive));
        assert_eq!(rt.state.screen, Screen::Mods);
        assert!(rt.find("details-changed").is_some());
    }
}
