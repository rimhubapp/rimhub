//! Downloads through `App::apply`, with the fake downloader: nothing here touches the network.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rimstack_core::mods::demo;

use super::*;
use crate::model::{Mods, Side};

fn app() -> App {
    App::with(Mods::new(demo::generate(10), demo::generate(20)), "test")
}

/// Applies `action` and returns what the status bar says.
fn go(a: &mut App, action: Action) -> String {
    a.apply(&action).unwrap();
    a.notice.clone()
}

fn paste(a: &mut App, text: &str) -> String {
    go(a, Action::DownloadsPaste { text: text.into() })
}

fn states(a: &App) -> Vec<(Kind, &str)> {
    a.downloads
        .entries
        .iter()
        .map(|e| (e.kind, e.state.label()))
        .collect()
}

#[test]
fn a_paste_says_what_each_link_is_before_anything_starts() {
    let mut a = app();
    a.downloads.installed.insert("1884025115".into());
    let said = paste(
        &mut a,
        "https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\n\
         2009463001 1884025115 2009463404 https://github.com/ann/Roads.git \
         2009463077 hello",
    );
    let lines: Vec<(Kind, Standing)> = a
        .downloads
        .pasted
        .iter()
        .map(|p| (p.kind, p.standing))
        .collect();
    assert_eq!(
        lines,
        [
            (Kind::Item, Standing::New),
            (Kind::Collection, Standing::New),
            (Kind::Workshop, Standing::Installed),
            (Kind::Workshop, Standing::Unknown),
            (Kind::Git, Standing::New),
            (Kind::Item, Standing::Repeated),
        ]
    );
    assert_eq!(a.downloads.pasted[1].children, Some(5));
    assert!(a.downloads.pasted[0].title.is_some(), "Steam's title shows");
    assert_eq!(a.downloads.not_understood, ["hello"]);
    assert_eq!(said, "3 of 6 pasted links to download");
    assert!(
        a.downloads.entries.is_empty(),
        "nothing queued before Start"
    );
}

#[test]
fn start_downloads_the_new_links_and_puts_them_among_inactive_mods() {
    let mut a = app();
    let inactive = a.mods.list(Side::Inactive).len();
    paste(
        &mut a,
        "2009463077 2009463001 2009463013 https://github.com/ann/Roads 2009463404",
    );
    let said = go(&mut a, Action::DownloadsStart);
    assert_eq!(said, "Downloads finished: 7 done, 1 failed");
    assert_eq!(
        states(&a),
        [
            (Kind::Item, "Done"),
            (Kind::Collection, "Done"),
            (Kind::Item, "Done"),
            (Kind::Item, "Done"),
            (Kind::Item, "Done"),
            (Kind::Item, "Done"),
            (Kind::Item, "Done"),
            (Kind::Item, "Failed"),
            (Kind::Git, "Done"),
        ],
        "the unknown id was never queued; the collection's five sit under it"
    );
    assert_eq!(a.mods.list(Side::Inactive).len(), inactive + 7);
    let first = &a.downloads.entries[0];
    let uid = first.uid.expect("the finished row knows its mod");
    assert_eq!(
        a.mods.place(uid).map(|(side, _)| side),
        Some(Side::Inactive)
    );
    assert_eq!(a.mods.get(uid).unwrap().name, first.title);
    let State::Failed { why } = &a.downloads.entries[7].state else {
        panic!("failed")
    };
    assert!(why.contains("Timeout"), "says why: {why}");
    assert!(a.downloads.pasted.is_empty(), "the paste box empties");
    // Pasting the same links again: they're installed now.
    paste(&mut a, "2009463077 https://github.com/ann/Roads");
    let standings: Vec<_> = a.downloads.pasted.iter().map(|p| p.standing).collect();
    assert_eq!(standings, [Standing::Installed, Standing::Installed]);
}

#[test]
fn retry_cancel_and_clear_finished() {
    let mut a = app();
    paste(&mut a, "2009463013 2009463077 2009463079");
    // Queue without running, as if the window were busy with the first.
    a.downloads.take_paste();
    let ids: Vec<u32> = a.downloads.entries.iter().map(|e| e.id).collect();
    assert_eq!(
        go(&mut a, Action::DownloadsCancel { id: ids[1] }),
        format!("Cancelled {}", a.downloads.entries[1].title)
    );
    assert!(
        a.apply(&Action::DownloadsRetry { id: ids[2] }).is_err(),
        "not failed"
    );
    a.apply(&Action::DownloadsStart).unwrap();
    assert_eq!(
        states(&a),
        [
            (Kind::Item, "Failed"),
            (Kind::Item, "Cancelled"),
            (Kind::Item, "Done")
        ]
    );
    a.apply(&Action::DownloadsRetry { id: ids[1] }).unwrap();
    assert_eq!(a.downloads.entries[1].state, State::Done);
    a.apply(&Action::DownloadsRetry { id: ids[0] }).unwrap();
    assert!(matches!(a.downloads.entries[0].state, State::Failed { .. }));

    let said = go(&mut a, Action::DownloadsClearFinished);
    assert_eq!(said, "Cleared 2 finished downloads");
    assert_eq!(
        states(&a),
        [(Kind::Item, "Failed")],
        "failures stay to retry"
    );
    assert!(a.apply(&Action::DownloadsClearFinished).is_err());
    a.apply(&Action::DownloadsCancel { id: ids[0] }).unwrap();
    assert!(
        a.downloads.entries.is_empty(),
        "cancel removes a finished row"
    );
    assert!(a.apply(&Action::DownloadsCancel { id: 99 }).is_err());
    assert!(a.apply(&Action::DownloadsStart).is_err(), "nothing to do");
}

#[test]
fn a_row_cancelled_while_steam_is_asked_stays_cancelled() {
    let mut a = app();
    let d = &mut a.downloads;
    let id = d.push(Kind::Workshop, "2009463077".into(), "x".into(), None);
    d.entry_mut(id).unwrap().state = State::Resolving;
    d.busy = Some((None, Arc::new(AtomicBool::new(false))));
    a.apply(&Action::DownloadsCancel { id }).unwrap();
    land(
        &mut a,
        Msg::LookedUp {
            asked: vec!["2009463077".into()],
            entries: vec![id],
            answer: Ok(Fake::instant().look_up(&["2009463077".into()]).unwrap()),
        },
    );
    assert_eq!(a.downloads.entries[0].state, State::Cancelled);
    assert!(!a.downloads.is_busy());
}

#[test]
fn the_queue_survives_a_restart() {
    let dir = std::env::temp_dir().join(format!("rimhub-downloads-{}", std::process::id()));
    let file = dir.join("downloads.json");
    let _ = std::fs::remove_file(&file);
    let mut a = app();
    a.downloads.keep_in(file.clone());
    paste(&mut a, "2009463077 2009463079 2009463013");
    a.apply(&Action::DownloadsStart).unwrap();
    // As if the app closed mid-download.
    a.downloads.entries[1].state = State::Downloading {
        progress: Some(0.4),
    };
    a.downloads.changed(true);

    let mut b = app();
    b.downloads.keep_in(file.clone());
    let read: Vec<_> = b
        .downloads
        .entries
        .iter()
        .map(|e| e.state.label())
        .collect();
    assert_eq!(read, ["Done", "Queued", "Failed"]);
    assert_eq!(
        b.downloads.entries[1].note,
        "Interrupted when the app closed"
    );
    assert!(!b.downloads.started, "waits to be resumed");
    let said = go(&mut b, Action::DownloadsStart);
    assert_eq!(said, "Downloads finished: 2 done, 1 failed");
    let next = b.downloads.push(Kind::Git, "x".into(), "x".into(), None);
    assert_eq!(next, 4, "ids carry on from the kept queue");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_queue_file_is_an_empty_queue() {
    let dir = std::env::temp_dir().join(format!("rimhub-damaged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("downloads.json");
    std::fs::write(&file, "{ not json").unwrap();
    let mut a = app();
    a.downloads.keep_in(file);
    assert!(a.downloads.entries.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn with_a_window_downloads_run_on_threads_and_land_in_poll() {
    let mut a = app();
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    a.waker = Some(Arc::new(move || {
        w.fetch_add(1, Ordering::Relaxed);
    }));
    a.downloads = Downloads::new(Arc::new(Fake {
        pace: Duration::from_millis(2),
    }));
    paste(&mut a, "2009463077 https://github.com/ann/broken-Roads");
    assert!(
        a.downloads.is_looking_up(),
        "Steam is asked off the UI thread"
    );
    a.apply(&Action::DownloadsStart).unwrap();
    assert!(a.downloads.is_busy());
    let mut saw_progress = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while a.downloads.entries.iter().any(|e| !e.state.finished()) {
        assert!(Instant::now() < deadline, "finishes: {:?}", states(&a));
        a.poll();
        saw_progress |= a
            .downloads
            .entries
            .iter()
            .any(|e| matches!(e.state, State::Downloading { progress: Some(_) }));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(saw_progress, "progress showed while it ran");
    assert!(woken.load(Ordering::Relaxed) > 0);
    assert_eq!(states(&a)[1], (Kind::Git, "Failed"));
    assert_eq!(a.downloads.entries[0].state, State::Done);
}

#[test]
fn a_failed_look_up_is_not_asked_again_on_every_edit() {
    let mut a = app();
    a.downloads = Downloads::new(Arc::new(wiring::Unavailable("offline".into())));
    paste(&mut a, "2009463077");
    assert_eq!(a.downloads.look_up_error.as_deref(), Some("offline"));
    assert!(a.downloads.unasked().is_empty());
    a.apply(&Action::DownloadsStart).unwrap();
    assert_eq!(
        a.downloads.entries[0].state,
        State::Failed {
            why: "offline".into()
        }
    );
}

#[test]
fn downloads_actions_read_from_json() {
    let actions: Vec<Action> = serde_json::from_str(
        r#"[{"do":"downloads_paste","text":"2009463077"},{"do":"downloads_start"},
            {"do":"downloads_retry","id":1},{"do":"downloads_cancel","id":1},
            {"do":"downloads_clear_finished"}]"#,
    )
    .unwrap();
    assert_eq!(actions.len(), 5);
}

#[test]
fn the_real_downloader_puts_mods_in_the_game_folder_the_player_chose() {
    // Detecting only reads (Steam's library lists); the chosen folder is a temp dir.
    let dir = tempfile::tempdir().unwrap();
    let folders = crate::first_run::Folders {
        game: Some(dir.path().to_string_lossy().into_owned()),
        ..Default::default()
    };
    let Some(real) = Real::detect(&folders.overrides()) else {
        return; // No config folder on this system to keep downloads in.
    };
    let mods = real.mods_folder().unwrap();
    assert!(mods.ends_with("Mods"));
    assert_eq!(
        std::fs::canonicalize(mods.parent().unwrap()).unwrap(),
        std::fs::canonicalize(dir.path()).unwrap()
    );
}
