use super::*;
use std::fs;
use std::process::Command;

use rimstack_core::rimworld::paths::Paths;

/// Steam's made-up answers; Git asked for real, of a remote in the temp folder.
struct Fixed(Result<Vec<Details>, String>);

impl Ask for Fixed {
    fn details(&self, ids: &[String]) -> Result<Vec<Details>, String> {
        let all = self.0.clone()?;
        Ok(all.into_iter().filter(|d| ids.contains(&d.id)).collect())
    }

    fn behind(&self, checkout: &Path) -> Result<u64, String> {
        behind_by_git(checkout)
    }
}

fn details(id: &str, title: &str, updated: u64) -> Details {
    Details {
        id: id.into(),
        title: title.into(),
        updated,
        ..Details::default()
    }
}

fn about(folder: &Path, id: &str) {
    fs::create_dir_all(folder.join("About")).unwrap();
    fs::write(
        folder.join("About/About.xml"),
        format!("<ModMetaData><name>{id}</name><packageId>{id}</packageId></ModMetaData>"),
    )
    .unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let ran = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(ran.status.success(), "git {args:?}: {ran:?}");
}

/// A made-up install in the temp folder: a Git checkout one commit behind its (local, bare)
/// remote, a SteamCMD copy and a Steam Workshop mod each older than Steam's made-up answer.
fn installed(root: &Path) -> App {
    let paths = Paths {
        game: Some(root.join("Game")),
        config: Some(root.join("Player")),
        workshop: Some(root.join("steamapps/workshop/content/294100")),
        game_version: Some("1.6".into()),
        ..Default::default()
    };
    let config = paths.mods_config().unwrap();
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "<ModsConfigData><activeMods /></ModsConfigData>").unwrap();
    let mods = root.join("Game/Mods");

    let checkout = mods.join("Roads");
    about(&checkout, "test.roads");
    let bare = root.join("roads.git");
    fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "--bare", "-q", "-b", "main"]);
    git(&checkout, &["init", "-q", "-b", "main"]);
    git(&checkout, &["add", "."]);
    git(&checkout, &["commit", "-q", "-m", "First"]);
    git(
        &checkout,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    );
    git(&checkout, &["push", "-q", "-u", "origin", "main"]);
    let other = root.join("other");
    git(
        root,
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    fs::write(other.join("Changes.txt"), "newer").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["commit", "-q", "-m", "Second"]);
    git(&other, &["push", "-q", "origin", "HEAD:main"]);

    about(&mods.join("1234567"), "test.copy");
    about(&paths.workshop.as_ref().unwrap().join("123"), "test.steam");
    fs::write(
        paths.steam_record().unwrap(),
        r#""WorkshopItemsInstalled" { "123" { "timeupdated" "5" } }"#,
    )
    .unwrap();
    let data = root.join("RimHub");
    fs::create_dir_all(&data).unwrap();
    fs::write(
        data.join("steamcmd-copies.json"),
        r#"{"1234567": {"manifest": 0, "updated": 10}}"#,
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
    app.mod_updates.remote.dir = Some(data);
    app
}

fn git_here() -> bool {
    git::installed().is_some()
}

#[test]
fn a_check_finds_a_checkout_behind_an_old_copy_an_old_workshop_mod_and_a_watched_item() {
    if !git_here() {
        eprintln!("git isn't installed: skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut app = installed(tmp.path());
    app.settings
        .prefs
        .workshop_watched
        .extend([("999".into(), 100), ("998".into(), 0)]);
    app.mod_updates.remote.ask = Some(Arc::new(Fixed(Ok(vec![
        details("123", "Steam one", 9),
        details("1234567", "Copy", 20),
        details("999", "Watched one", 200),
        details("998", "Watched, first seen", 50),
    ]))));

    app.apply(&Action::ModUpdatesCheck).unwrap();
    let said = app.notice.clone();
    assert!(!app.mod_updates.remote.checking());
    let shown = shown(&app);
    let by = |via: Via| {
        shown.iter().find(|s| s.row.via == via).unwrap_or_else(|| {
            panic!(
                "no {via:?} row in {said}: {:?}",
                app.mod_updates.remote.report
            )
        })
    };
    assert_eq!(by(Via::Git).row.behind, 1);
    assert_eq!(
        (by(Via::SteamCmd).row.have, by(Via::SteamCmd).row.now),
        (10, 20)
    );
    assert_eq!((by(Via::Steam).row.have, by(Via::Steam).row.now), (5, 9));
    let watched = by(Via::Watched);
    assert_eq!((watched.uid, watched.name()), (None, "999".to_string()));
    assert_eq!(
        shown.len(),
        4,
        "a first sight of a watched item is only a baseline"
    );
    assert_eq!(app.settings.prefs.workshop_watched["999"], 200);
    assert_eq!(app.settings.prefs.workshop_watched["998"], 50);
    assert!(app.notice.contains("watched"), "{}", app.notice);
    let kept = LastCheck::read(&tmp.path().join("RimHub/updates.json"));
    assert!(kept.checked.is_some());
    assert_eq!(kept.now["1234567"], 20);

    // A pulled checkout is kept as caught up, and read back so at the next start.
    let checkout = by(Via::Git).row.id.clone();
    updated(&mut app, Kind::Git, &checkout);
    assert!(shown_of(&app, Via::Git).is_none());
    let kept = LastCheck::read(&tmp.path().join("RimHub/updates.json"));
    assert_eq!(kept.checkouts[&checkout].behind, Some(0));
}

fn shown_of(app: &App, via: Via) -> Option<String> {
    shown(app)
        .into_iter()
        .find(|s| s.row.via == via)
        .map(|s| s.name())
}

#[test]
fn an_offline_check_says_why_and_keeps_the_last_answer() {
    if !git_here() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut app = installed(tmp.path());
    app.mod_updates.remote.ask = Some(Arc::new(Fixed(Ok(vec![details("123", "Steam", 9)]))));
    app.apply(&Action::ModUpdatesCheck).unwrap();
    let checked = app.mod_updates.remote.report.checked;
    assert!(shown_of(&app, Via::Steam).is_some());

    app.mod_updates.remote.ask = Some(Arc::new(Fixed(Err("Steam couldn't be reached".into()))));
    app.apply(&Action::ModUpdatesCheck).unwrap();
    let said = &app.notice;
    assert!(said.contains("Steam couldn't be reached"), "{said}");
    let r = &app.mod_updates.remote.report;
    assert_eq!(r.checked, checked);
    assert_eq!(r.problem.as_deref(), Some("Steam couldn't be reached"));
    // Steam's last answer still stands, and Git was still asked.
    assert!(shown_of(&app, Via::Steam).is_some());
    assert!(shown_of(&app, Via::Git).is_some());
}

#[test]
fn a_checkout_git_cannot_reach_is_listed_as_not_checked() {
    if !git_here() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut app = installed(tmp.path());
    fs::remove_dir_all(tmp.path().join("roads.git")).unwrap();
    app.mod_updates.remote.ask = Some(Arc::new(Fixed(Ok(Vec::new()))));
    app.apply(&Action::ModUpdatesCheck).unwrap();
    let r = &app.mod_updates.remote.report;
    assert_eq!(r.unchecked.len(), 1);
    assert!(
        r.unchecked[0]
            .problem
            .starts_with("Git couldn't reach the remote"),
        "{}",
        r.unchecked[0].problem
    );
    assert!(shown_of(&app, Via::Git).is_none());
}

#[test]
fn an_installed_game_headless_is_never_checked() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::demo();
    app.game = Some(crate::game::Game::at(
        dir.path().join("ModsConfig.xml"),
        Default::default(),
    ));
    attach(&mut app, true);
    let why = app.apply(&Action::ModUpdatesCheck).unwrap_err();
    assert!(why.contains("headless"), "{why}");
    // Nothing is read back either, and nothing is due.
    assert!(!poll(&mut app));
    assert!(!app.mod_updates.remote.checking());
}

#[test]
fn made_up_updates_go_through_the_downloads_queue_and_leave_the_list() {
    let mut app = App::demo();
    app.apply(&Action::ModUpdatesCheck).unwrap();
    let rows = shown(&app);
    assert_eq!(rows.len(), 4);
    let git = rows.iter().find(|s| s.row.via == Via::Git).unwrap();
    let (name, folder) = (git.name(), git.row.id.clone());

    app.apply(&Action::ModUpdate { name }).unwrap();
    let entry = app
        .downloads
        .entries
        .iter()
        .find(|e| e.source == folder)
        .unwrap();
    assert!(entry.update && entry.kind == Kind::Git);
    assert_eq!(entry.state, crate::downloads::State::Done);
    assert!(shown_of(&app, Via::Git).is_none());

    // The rest at once; the watched item isn't installed, so it isn't among them.
    app.apply(&Action::ModUpdateAll).unwrap();
    assert!(app.notice.contains('2'), "{}", app.notice);
    assert_eq!(shown(&app).len(), 1);
    assert_eq!(shown(&app)[0].row.via, Via::Watched);
    let watched = shown(&app)[0].name();
    app.apply(&Action::ModUpdate { name: watched }).unwrap();
    assert!(
        app.downloads
            .entries
            .iter()
            .any(|e| e.source == "3100000002" && !e.update)
    );
    let why = app
        .apply(&Action::ModUpdate {
            name: "#999999".into(),
        })
        .unwrap_err();
    assert!(why.contains("no update waiting"), "{why}");
}

#[test]
fn checks_by_themselves_are_opt_in_and_keep_to_the_chosen_minutes() {
    let mut app = App::demo();
    assert!(!app.settings.prefs.mod_checks);
    app.apply(&Action::ModUpdatesAuto { on: true }).unwrap();
    assert!(app.settings.prefs.mod_checks);
    app.apply(&Action::ModUpdatesEvery { minutes: 30 }).unwrap();
    assert_eq!(app.settings.prefs.mod_check_minutes, 30);
    assert!(app.apply(&Action::ModUpdatesEvery { minutes: 7 }).is_err());
    assert_eq!(app.settings.prefs.mod_check_minutes, 30);

    // In a window with a game, the first one waits a moment after start, then every 30 minutes.
    let dir = tempfile::tempdir().unwrap();
    app.game = Some(crate::game::Game::at(
        dir.path().join("ModsConfig.xml"),
        Default::default(),
    ));
    app.mod_updates.remote.dir = Some(dir.path().to_path_buf());
    app.mod_updates.remote.ask = Some(Arc::new(Fixed(Ok(Vec::new()))));
    app.waker = Some(Arc::new(|| {}));
    poll(&mut app); // reads the kept answer back
    while app.mod_updates.remote.checking() {
        std::thread::sleep(Duration::from_millis(5));
        poll(&mut app);
    }
    poll(&mut app);
    let at = app.mod_updates.remote.next_at.unwrap();
    let wait = at.saturating_duration_since(Instant::now());
    assert!(
        wait > Duration::from_secs(10) && wait <= FIRST_WAIT,
        "{wait:?}"
    );

    // Off again: nothing is due.
    app.apply(&Action::ModUpdatesAuto { on: false }).unwrap();
    poll(&mut app);
    assert_eq!(app.mod_updates.remote.next_at, None);
}

#[test]
fn the_downloads_card_checks_and_updates_with_pointer_controls() {
    let mut app = App::demo();
    app.show(crate::layout::Screen::Downloads);
    let mut rt = rune::Runtime::new(
        app,
        crate::ui::view,
        (1440.0, 880.0),
        rune::Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.settle_all();
    assert!(
        rt.find("downloads-updates-note").is_some(),
        "says nothing is asked yet"
    );
    rt.click("downloads-updates-check");
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(2.0 / 60.0);
    let git = shown_of(&rt.state, Via::Git).unwrap();
    let key = format!("downloads-update-{}-go", git.trim_start_matches('#'));
    assert!(rt.find(&key).is_some());
    rt.click(&key);
    rt.frame(3.0 / 60.0);
    assert!(shown_of(&rt.state, Via::Git).is_none());
    assert!(rt.state.downloads.entries.iter().any(|e| e.update));
}
