use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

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

fn wait_for(app: &mut App, ready: impl Fn(&App) -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while !ready(app) {
        assert!(Instant::now() < until, "{}", app.notice);
        app.poll();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn git_news_folds_pending_commits_and_turns_the_same_row_into_a_pull() {
    if !git_here() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut app = installed(tmp.path());
    let other = tmp.path().join("other");
    for change in 0..21 {
        git(
            &other,
            &[
                "commit",
                "--allow-empty",
                "-qm",
                &format!("chore: pass {change}"),
            ],
        );
    }
    for subject in [
        "Merge paperwork",
        "Bump patch",
        "ci: refresh",
        "chore: tidy",
    ] {
        git(&other, &["commit", "--allow-empty", "-qm", subject]);
    }
    git(&other, &["branch", "side"]);
    git(
        &other,
        &[
            "commit",
            "--allow-empty",
            "-qm",
            "Improve signposts",
            "-m",
            "Details about signposts",
        ],
    );
    git(&other, &["switch", "-q", "side"]);
    git(
        &other,
        &["commit", "--allow-empty", "-qm", "chore: one side change"],
    );
    git(&other, &["switch", "-q", "main"]);
    git(
        &other,
        &["merge", "--no-ff", "-qm", "Combine the changes", "side"],
    );
    git(&other, &["push", "-q", "origin", "HEAD:main"]);
    app.hub.attach(Some(tmp.path().join("hub")));
    app.hub.read(None);
    app.mod_updates.remote.ask = Some(Arc::new(Fixed(Ok(Vec::new()))));
    app.apply(&Action::ModUpdatesCheck).unwrap();
    wait_for(&mut app, |app| {
        app.hub
            .items
            .iter()
            .any(|i| crate::hub::state(app, i) == crate::hub::State::Pending)
    });
    let item = app
        .hub
        .items
        .iter()
        .find(|i| i.source == crate::hub::Source::Commit)
        .unwrap();
    let id = item.id.clone();
    let change = item.git.as_ref().unwrap();
    assert_eq!((change.count, change.smaller), (29, 28));
    assert_eq!(item.body(), "Improve signposts · and 28 smaller commits");
    assert!(item.full_body().contains("Details about signposts"));
    assert!(app.hub.is_unread(item));
    app.apply(&Action::HubForget).unwrap();
    app.apply(&Action::HubRefresh {
        name: Some("test.roads".into()),
    })
    .unwrap();
    wait_for(&mut app, |app| {
        app.hub.items.iter().any(|item| item.id == id)
    });

    let game = app.game.as_ref().unwrap();
    let backend = crate::downloads::Real::for_test(game.paths.clone(), game.home.clone());
    app.downloads = crate::downloads::Downloads::new(Arc::new(backend));
    app.waker = Some(Arc::new(|| {}));
    app.apply(&Action::HubUpdate { id: id.clone() }).unwrap();
    app.waker = None;
    wait_for(&mut app, |app| {
        app.hub
            .items
            .iter()
            .any(|i| i.id == id && i.state == crate::hub::State::Installed)
    });
    let rows: Vec<_> = app
        .hub
        .items
        .iter()
        .filter(|i| i.source == crate::hub::Source::Commit)
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id);
    assert!(!app.hub.is_unread(rows[0]));

    app.hub.settle();
    let mut reopened = installed_without_writing(tmp.path(), &app);
    reopened.hub.attach(Some(tmp.path().join("hub")));
    reopened.hub.read(None);
    let folder = tmp.path().join("Game/Mods/Roads");
    let subject = "é".repeat(250);
    git(
        &folder,
        &[
            "commit",
            "--allow-empty",
            "-qm",
            &subject,
            "-m",
            &"x".repeat(1500),
        ],
    );
    reopened.apply(&Action::ModsReread).unwrap();
    wait_for(&mut reopened, |app| {
        app.hub
            .items
            .iter()
            .filter(|i| i.source == crate::hub::Source::Commit)
            .count()
            == 2
    });
    let new = reopened
        .hub
        .items
        .iter()
        .find(|i| i.source == crate::hub::Source::Commit && i.id != id)
        .unwrap();
    assert_eq!(new.state, crate::hub::State::Installed);
    assert_eq!(new.body.len(), 240);
    assert_eq!(
        new.git
            .as_ref()
            .unwrap()
            .details
            .lines()
            .last()
            .unwrap()
            .len(),
        1024
    );
    assert!(reopened.hub.is_unread(new));
}

fn installed_without_writing(root: &Path, app: &App) -> App {
    let game =
        crate::game::Game::load(root.to_path_buf(), &app.game.as_ref().unwrap().paths).unwrap();
    let mut app = App::with(
        crate::model::Mods::new(game.library.active.clone(), game.library.inactive.clone()),
        "test",
    );
    app.game = Some(game);
    app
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
    updated(&mut app, Kind::Git, &checkout, "Tribal", false, None);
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

/// Steam answering for the watched item and failing for the installed one.
struct Half;

impl Ask for Half {
    fn details(&self, _: &[String]) -> Result<Vec<Details>, String> {
        Err("asked for a whole answer".into())
    }

    fn details_partly(&self, _: &[String]) -> Answer {
        Answer {
            found: vec![details("777", "Watched", 12)],
            unasked: vec!["123".into()],
            problem: Some("Steam couldn't be reached".into()),
        }
    }

    fn behind(&self, _: &Path) -> Result<u64, String> {
        Ok(0)
    }
}

#[test]
fn a_check_answered_in_part_takes_that_part_and_keeps_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = installed(tmp.path());
    app.settings.prefs.workshop_watched.insert("777".into(), 10);
    app.mod_updates.remote.ask = Some(Arc::new(Fixed(Ok(vec![details("123", "Steam", 9)]))));
    app.apply(&Action::ModUpdatesCheck).unwrap();
    assert!(shown_of(&app, Via::Steam).is_some());

    app.mod_updates.remote.ask = Some(Arc::new(Half));
    app.apply(&Action::ModUpdatesCheck).unwrap();
    assert!(shown_of(&app, Via::Steam).is_some());
    assert!(shown_of(&app, Via::Watched).is_some());
    let r = &app.mod_updates.remote.report;
    assert_eq!(r.problem.as_deref(), Some("Steam couldn't be reached"));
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
        r.unchecked[0].problem.starts_with("git:unreachable:"),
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
    assert_eq!(rows.len(), 6);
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

    // The rest at once; the watched item isn't installed, so it isn't among them. A Steam
    // update only asks Steam, so its row stays, "Sent to Steam", until a check finds it done.
    app.apply(&Action::ModUpdateAll).unwrap();
    assert!(app.notice.contains('4'), "{}", app.notice);
    let left: Vec<Via> = shown(&app).iter().map(|s| s.row.via).collect();
    assert_eq!(left.iter().filter(|v| **v == Via::Steam).count(), 2);
    assert_eq!(left.iter().filter(|v| **v == Via::Watched).count(), 1);
    assert_eq!(left.len(), 3);
    assert_eq!(app.mod_updates.remote.asked.len(), 2);
    let watched = shown(&app)
        .iter()
        .find(|s| s.row.via == Via::Watched)
        .unwrap()
        .name();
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
fn nothing_updates_until_the_player_asks_and_each_list_has_its_own_update_all() {
    let mut app = App::demo();
    app.apply(&Action::ModUpdatesCheck).unwrap();
    assert!(app.downloads.entries.is_empty(), "a check only shows");
    assert!(app.history.kept.journal.is_empty());

    app.apply(&Action::ModUpdateGroup {
        group: Group::SteamCmd,
    })
    .unwrap();
    let queued: Vec<_> = app.downloads.entries.iter().map(|e| e.update).collect();
    assert_eq!(queued, [true, true], "both SteamCMD copies, nothing else");
    assert!(app.downloads.entries.iter().all(|e| !e.steam_subscription));
    assert_eq!(shown(&app).len(), 4);
    let again = app
        .apply(&Action::ModUpdateGroup {
            group: Group::SteamCmd,
        })
        .unwrap_err();
    assert!(again.contains("No mod in that list"), "{again}");
}

#[test]
fn every_applied_update_is_in_the_journal_with_its_source_and_old_and_new() {
    let mut app = App::demo();
    app.apply(&Action::ModUpdatesCheck).unwrap();
    app.apply(&Action::ModUpdateGroup {
        group: Group::Steam,
    })
    .unwrap();
    app.apply(&Action::ModUpdateGroup {
        group: Group::SteamCmd,
    })
    .unwrap();
    app.apply(&Action::ModUpdateGroup { group: Group::Git })
        .unwrap();
    let journal = app.history.kept.journal.clone();
    assert_eq!(journal.len(), 5);
    let said = |needle: &str| -> Vec<&crate::history::Entry> {
        journal.iter().filter(|e| e.what.contains(needle)).collect()
    };
    for entry in said("Steam") {
        if entry.what.contains("SteamCMD") {
            continue;
        }
        assert!(
            entry.what.contains("Workshop") && entry.what.contains(" → "),
            "{}",
            entry.what
        );
        assert!(entry.undo.is_null(), "Steam updates are only recorded");
    }
    assert_eq!(said("with SteamCMD").len(), 2);
    assert!(said("with SteamCMD").iter().all(|e| e.undo.is_null()));
    let git = said("from Git");
    assert_eq!(git.len(), 1);
    assert!(git[0].what.contains("1a2b3c4 → 9f8e7d6"), "{}", git[0].what);
    assert!(app.history.takes_back(git[0]));
    assert!(
        journal
            .iter()
            .all(|e| e.kind == crate::mod_updates::applied::JOURNAL)
    );

    // Made-up mods have nothing on disk: taking the pull back only marks it.
    let id = git[0].id;
    app.apply(&Action::HistoryTakeBack { id }).unwrap();
    assert!(app.history.entry(id).unwrap().taken_back);
    assert!(app.apply(&Action::HistoryTakeBack { id }).is_err());
}

/// A real checkout in the temp folder, cloned from a local remote that then moved one commit on:
/// the folder, the commit it was on, and the one a pull leaves.
fn pulled_checkout(root: &Path) -> (PathBuf, String, String) {
    let remote = root.join("remote");
    fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "--quiet", "-b", "main"]);
    fs::write(remote.join("a.txt"), "one").unwrap();
    git(&remote, &["add", "."]);
    git(&remote, &["commit", "--quiet", "-m", "first"]);
    let mods = root.join("Mods");
    fs::create_dir_all(&mods).unwrap();
    git(
        &mods,
        &["clone", "--quiet", remote.to_str().unwrap(), "Tool"],
    );
    let folder = mods.join("Tool");
    let from = git::head(&folder).unwrap();
    fs::write(remote.join("a.txt"), "two").unwrap();
    git(&remote, &["commit", "--quiet", "-am", "second"]);
    git::update(&folder).unwrap();
    let to = git::head(&folder).unwrap();
    assert_ne!(from, to);
    (folder, from, to)
}

fn noted_pull(app: &mut App, folder: &Path, from: &str, to: &str) -> u64 {
    // As `applied::log` writes it for an installed game.
    let undo = serde_json::json!({"folder": folder, "from": from, "to": to});
    app.history.note(
        crate::mod_updates::applied::JOURNAL,
        "download",
        "Pulled Tool from Git".into(),
        undo,
    )
}

#[test]
fn a_pull_is_taken_back_only_while_the_checkout_is_clean_and_where_the_pull_left_it() {
    if !git_here() {
        eprintln!("git isn't installed: skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (folder, from, to) = pulled_checkout(tmp.path());
    let mut app = App::demo();
    let id = noted_pull(&mut app, &folder, &from, &to);

    // Changes of its own: refused, and nothing is touched or marked.
    fs::write(folder.join("mine.txt"), "mine").unwrap();
    let said = app.apply(&Action::HistoryTakeBack { id }).unwrap_err();
    assert!(said.contains("changes of its own"), "{said}");
    assert_eq!(git::head(&folder).unwrap(), to);
    assert!(!app.history.entry(id).unwrap().taken_back);
    fs::remove_file(folder.join("mine.txt")).unwrap();

    // Moved on since the pull: refused.
    fs::write(folder.join("a.txt"), "three").unwrap();
    git(&folder, &["commit", "--quiet", "-am", "mine"]);
    let moved = git::head(&folder).unwrap();
    let said = app.apply(&Action::HistoryTakeBack { id }).unwrap_err();
    assert!(said.contains("moved on"), "{said}");
    assert_eq!(git::head(&folder).unwrap(), moved);
    assert!(!app.history.entry(id).unwrap().taken_back);
    git(&folder, &["reset", "--quiet", "--hard", &to]);

    // As the pull left it: back to the old commit, and only now marked taken back.
    app.apply(&Action::HistoryTakeBack { id }).unwrap();
    assert_eq!(git::head(&folder).unwrap(), from);
    assert!(app.history.entry(id).unwrap().taken_back);
}

#[test]
fn a_take_back_on_a_thread_marks_the_entry_only_when_its_job_has_worked() {
    if !git_here() {
        eprintln!("git isn't installed: skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (folder, from, to) = pulled_checkout(tmp.path());
    let mut app = App::demo();
    let id = noted_pull(&mut app, &folder, &from, &to);
    let woke = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = woke.clone();
    app.waker = Some(std::sync::Arc::new(move || {
        flag.store(true, std::sync::atomic::Ordering::SeqCst)
    }));
    app.apply(&Action::HistoryTakeBack { id }).unwrap();
    assert!(
        !app.history.entry(id).unwrap().taken_back,
        "not marked while the job is running"
    );
    let busy = app.apply(&Action::HistoryTakeBack { id }).unwrap_err();
    assert!(busy.contains("already"), "{busy}");
    let start = Instant::now();
    while app.mod_updates.remote.taking.is_some() && start.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(20));
        crate::mod_updates::applied::land(&mut app);
    }
    assert!(woke.load(std::sync::atomic::Ordering::SeqCst));
    assert!(app.history.entry(id).unwrap().taken_back);
    assert_eq!(git::head(&folder).unwrap(), from);
}

#[test]
fn a_refused_steam_update_says_so_and_steam_not_running_shows() {
    let mut app = App::demo();
    app.apply(&Action::ModUpdatesCheck).unwrap();
    assert!(!steam_waits(&app));
    let row = shown(&app)
        .iter()
        .find(|s| s.row.via == Via::Steam)
        .map(|s| (s.name(), s.row.id.clone()))
        .unwrap();
    app.downloads.made_up_failed(
        Kind::Item,
        &row.1,
        "Made-up",
        true,
        "Steam didn't start the update: Steam is not running",
    );
    assert!(steam_waits(&app));
    assert!(refused(&app, &row.1).unwrap().contains("not running"));
    assert!(refused(&app, "nothing").is_none());
    app.apply(&Action::ModUpdatesStartSteam).unwrap();
    assert!(app.opening.iter().any(|o| matches!(
        o,
        crate::info::Opening::Page(url) if url == "steam://open/main"
    )));
}

#[test]
fn the_screens_folds_copies_and_show_are_actions() {
    let mut app = App::demo();
    app.apply(&Action::ModUpdatesCheck).unwrap();
    assert!(
        app.mod_updates.remote.open.is_empty(),
        "inactive mods are collapsed"
    );
    app.apply(&Action::ModUpdatesFold {
        section: "steam-inactive".into(),
    })
    .unwrap();
    assert!(app.mod_updates.remote.open.contains("steam-inactive"));
    app.apply(&Action::ModUpdatesFold {
        section: "steam-inactive".into(),
    })
    .unwrap();
    assert!(app.mod_updates.remote.open.is_empty());
    assert!(
        app.apply(&Action::ModUpdatesFold {
            section: "other".into()
        })
        .is_err()
    );

    // A copy whose version isn't known is downloaded again through the queue, and then isn't
    // listed; an unlisted one is only shown.
    let report = &app.mod_updates.remote.report;
    assert_eq!((report.unknown.len(), report.unlisted.len()), (1, 1));
    assert_eq!(report.git.len(), 3);
    let unknown = report.unknown[0].id.clone();
    app.apply(&Action::ModUpdatesTrack).unwrap();
    assert!(
        app.downloads
            .entries
            .iter()
            .any(|e| e.source == unknown && e.update && !e.steam_subscription)
    );
    assert!(app.mod_updates.remote.report.unknown.is_empty());
    assert!(app.apply(&Action::ModUpdatesTrack).is_err());

    let uid = app.mods.list(crate::model::Side::Inactive)[3];
    app.apply(&Action::ModUpdatesShow {
        name: format!("#{uid}"),
    })
    .unwrap();
    assert_eq!(app.selected, Some(uid));
}

#[test]
fn the_mod_menu_offers_update_for_a_mod_with_one_waiting_of_any_source() {
    let mut app = App::demo();
    let steam_cmd = {
        app.apply(&Action::ModUpdatesCheck).unwrap();
        let row = shown(&app);
        row.iter()
            .find(|s| s.row.via == Via::SteamCmd)
            .unwrap()
            .uid
            .unwrap()
    };
    let entries = crate::mod_menu::mod_entries(&app, steam_cmd);
    let update = entries.iter().find_map(|e| match e {
        crate::mod_menu::Entry::Item(i) if i.id == "update" => Some(i.clone()),
        _ => None,
    });
    let update = update.expect("a mod with an update waiting has Update in its menu");
    assert_eq!(
        update.action,
        Action::ModUpdate {
            name: format!("#{steam_cmd}")
        }
    );
    app.apply(&update.action).unwrap();
    assert!(app.downloads.entries.iter().any(|e| e.update));
    // One with nothing waiting has none.
    let other = app.mods.list(crate::model::Side::Active)[7];
    let entries = crate::mod_menu::mod_entries(&app, other);
    assert!(
        !entries
            .iter()
            .any(|e| matches!(e, crate::mod_menu::Entry::Item(i) if i.id == "update"))
    );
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
    app.downloads.section = crate::downloads::Section::Updates;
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

#[test]
fn describe_lists_each_update_action_in_a_form_that_runs() {
    let described = crate::agent::describe(&App::demo());
    let listed = described["actions"].as_array().unwrap();
    for name in [
        "mod_update_group",
        "mod_updates_track",
        "mod_updates_fold",
        "mod_updates_start_steam",
        "mod_updates_show",
    ] {
        let example = listed
            .iter()
            .find(|a| a["do"] == name)
            .unwrap_or_else(|| panic!("{name} is described"));
        serde_json::from_value::<Action>(example.clone())
            .unwrap_or_else(|e| panic!("{name} doesn't read back: {e}"));
    }
    let state = &described["mod_updates"];
    for field in ["sent_to_steam", "steam_waits", "unknown", "unlisted", "git"] {
        assert!(state.get(field).is_some(), "{field}");
    }
}

#[test]
fn the_updates_screen_has_keyed_groups_and_cards_and_updates_only_on_a_press() {
    let mut app = App::demo();
    scene_open(&mut app);
    let mut rt = rune::Runtime::new(
        app,
        crate::ui::view,
        (1440.0, 880.0),
        rune::Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.settle_all();
    for key in [
        "downloads-updates-steam",
        "downloads-updates-steam-all",
        "downloads-updates-steamcmd-all",
        "downloads-updates-git-all",
        "downloads-updates-steam-inactive",
        "downloads-git",
        "downloads-git-fold",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    assert!(
        rt.state.downloads.entries.is_empty(),
        "showing updates nothing"
    );
    rt.click("downloads-updates-steamcmd-all");
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state
            .downloads
            .entries
            .iter()
            .filter(|e| e.update)
            .count(),
        2
    );
    rt.click("downloads-updates-steam-inactive");
    rt.frame(2.0 / 60.0);
    assert!(!rt.state.mod_updates.remote.open.contains("steam-inactive"));
}

#[test]
fn a_refused_pull_is_still_said_after_a_restart_until_the_checkout_is_current() {
    if !git_here() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut app = installed(tmp.path());
    app.mod_updates.remote.ask = Some(Arc::new(Fixed(Ok(Vec::new()))));
    app.apply(&Action::ModUpdatesCheck).unwrap();
    let checkout = app.mod_updates.remote.report.git[0].id.clone();
    let file = tmp.path().join("RimHub/updates.json");
    let kept = || LastCheck::read(&file).checkouts[&checkout].refused.clone();
    let why = "Not possible to fast-forward, aborting.";
    let fail = |app: &mut App| crate::downloads::fail_update(app, Kind::Git, &checkout, why);

    fail(&mut app);
    assert_eq!(kept().as_deref(), Some(why));
    // As after a restart: an empty queue, and the report read back from the file.
    app.downloads.entries.clear();
    app.mod_updates.remote.report = Default::default();
    start(&mut app, false);
    assert_eq!(refused(&app, &checkout).as_deref(), Some(why));
    // The remote moving further on doesn't mend the checkout.
    let other = tmp.path().join("other");
    git(&other, &["commit", "-q", "--allow-empty", "-m", "Third"]);
    git(&other, &["push", "-q", "origin", "HEAD:main"]);
    app.apply(&Action::ModUpdatesCheck).unwrap();
    assert_eq!(app.mod_updates.remote.report.git[0].behind, Some(2));
    assert_eq!(refused(&app, &checkout).as_deref(), Some(why));

    updated(&mut app, Kind::Git, &checkout, "Roads", false, None);
    assert_eq!((kept(), refused(&app, &checkout)), (None, None));

    // Pulled by hand: the next check finds it current and forgets the refusal.
    fail(&mut app);
    git(Path::new(&checkout), &["pull", "-q", "--ff-only"]);
    app.downloads.entries.clear();
    app.apply(&Action::ModUpdatesCheck).unwrap();
    assert_eq!((kept(), refused(&app, &checkout)), (None, None));
}
