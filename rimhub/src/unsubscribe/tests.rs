//! Unsubscribing through `App::apply`: made-up mods with the fake Steam, and a throwaway game in
//! the temp folder with a stand-in Recycle Bin. Nothing here reaches Steam or the real game.

use std::fs;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rimstack_core::mods::demo;
use rimstack_core::rimworld::paths::Paths;

use super::*;
use crate::confirm::skipped;
use crate::downloads::{Downloader, Downloads, Found, Job, Kind, Landed, State, Unsubscribed};
use crate::game::Game;
use crate::model::{Mods, Row};

/// Ten active and twenty inactive made-up mods; those with an odd uid are from the Workshop.
fn app() -> App {
    let made = |n: usize, first: usize| {
        let mut mods = demo::generate(n);
        for (i, m) in mods.iter_mut().enumerate() {
            m.workshop = (first + i) % 2 == 1;
        }
        mods
    };
    let (active, inactive) = (made(10, 0), made(20, 10));
    App::with(Mods::new(active, inactive), "test")
}

fn shown(a: &App, uid: u32) -> bool {
    Side::ALL
        .into_iter()
        .any(|side| a.mods.rows(side).contains(&Row::Mod(uid)))
}

fn on(a: &App, side: Side, workshop: bool) -> Vec<u32> {
    a.mods
        .list(side)
        .iter()
        .copied()
        .filter(|&u| workshop_id(a, u).is_some() == workshop)
        .collect()
}

fn name(uid: u32) -> String {
    format!("#{uid}")
}

/// Steam held until the test says, then answering as `answer` does.
struct Gate {
    open: Mutex<Receiver<()>>,
    answer: fn(&[String]) -> Unsubscribed,
}

impl Gate {
    fn new(answer: fn(&[String]) -> Unsubscribed) -> (Arc<Gate>, Sender<()>) {
        let (tx, rx) = channel();
        let gate = Gate {
            open: Mutex::new(rx),
            answer,
        };
        (Arc::new(gate), tx)
    }
}

impl Downloader for Gate {
    fn look_up(&self, _: &[String]) -> Result<Vec<Found>, String> {
        Ok(Vec::new())
    }

    fn fetch(
        &self,
        _: &Job,
        _: &(dyn Fn(crate::downloads::Update) + Sync),
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<Landed, String> {
        Err("not here".into())
    }

    fn unsubscribe(&self, ids: &[String]) -> Unsubscribed {
        let _ = self.open.lock().unwrap().recv();
        (self.answer)(ids)
    }
}

fn all_accepted(ids: &[String]) -> Unsubscribed {
    Unsubscribed {
        accepted: ids.iter().cloned().collect(),
        problem: None,
    }
}

fn steam_not_running(_: &[String]) -> Unsubscribed {
    Unsubscribed::refused("Steam is not running, or does not own the game")
}

/// Lands the queue's messages until `done` says so.
fn wait(a: &mut App, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(a) {
        assert!(start.elapsed() < Duration::from_secs(20), "the job answers");
        crate::downloads::poll(a);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn row_states(a: &App) -> Vec<&'static str> {
    a.downloads
        .entries
        .iter()
        .filter(|e| e.kind == Kind::Unsubscribe)
        .map(|e| e.state.label())
        .collect()
}

#[test]
fn only_workshop_mods_are_asked_about_and_the_rest_are_named() {
    let mut a = app();
    let workshop = on(&a, Side::Inactive, true)[0];
    let local = on(&a, Side::Inactive, false)[0];
    let local_name = a.mods.get(local).unwrap().name.clone();
    a.apply(&Action::Unsubscribe {
        mods: vec![
            name(workshop),
            local_name.clone(),
            "No Such Mod".into(),
            name(workshop),
        ],
    })
    .unwrap();
    assert!(
        a.notice
            .contains(&format!("{local_name} isn't from the Steam Workshop")),
        "{}",
        a.notice
    );
    assert!(a.notice.contains("No mod is named"), "{}", a.notice);
    let asked: Vec<u32> = a.unsubscribe.asked().iter().map(|t| t.uid).collect();
    assert_eq!(asked, [workshop], "each Workshop mod once");
    let ask = a.confirm.as_ref().expect("the confirmation shows");
    assert_eq!(ask.go, Action::UnsubscribeConfirm);
    assert!(shown(&a, workshop), "nothing happens before the answer");

    // Nothing from the Workshop: nothing to ask.
    a.apply(&Action::ConfirmNo).unwrap();
    assert!(a.confirm.is_none() && a.unsubscribe.asked().is_empty());
    let err = a
        .apply(&Action::Unsubscribe {
            mods: vec![local_name],
        })
        .unwrap_err();
    assert!(err.contains("isn't from the Steam Workshop"), "{err}");
    assert!(a.confirm.is_none());
    assert!(a.apply(&Action::Unsubscribe { mods: vec![] }).is_err());
    assert!(
        a.apply(&Action::UnsubscribeConfirm).is_err(),
        "nothing asked"
    );
}

#[test]
fn confirming_hides_the_mods_at_once_and_the_queue_finishes_them() {
    let mut a = app();
    let (gate, open) = Gate::new(all_accepted);
    a.downloads = Downloads::new(gate);
    a.waker = Some(Arc::new(|| {}));
    let picked: Vec<u32> = on(&a, Side::Inactive, true).into_iter().take(3).collect();
    a.apply(&Action::Unsubscribe {
        mods: picked.iter().map(|&u| name(u)).collect(),
    })
    .unwrap();
    a.apply(&Action::ConfirmYes).unwrap();
    // The same frame: gone from the lists while Steam is still being asked.
    for &uid in &picked {
        assert!(!shown(&a, uid), "{uid} is hidden");
        assert!(a.mods.is_hidden(uid));
    }
    assert_eq!(row_states(&a), ["Asking Steam"; 3]);
    assert!(a.downloads.is_busy());
    assert!(
        a.apply(&Action::Unsubscribe {
            mods: vec![name(picked[0])]
        })
        .is_err(),
        "already going"
    );
    open.send(()).unwrap();
    wait(&mut a, |a| !a.downloads.is_busy());
    assert_eq!(row_states(&a), ["Done"; 3]);
    for &uid in &picked {
        assert!(a.mods.get(uid).is_none(), "made-up mods leave the lists");
    }
    assert!(
        a.notice.contains("Unsubscribed from 3 mods"),
        "{}",
        a.notice
    );
}

#[test]
fn active_mods_leave_the_load_order_as_one_undo_step() {
    let mut a = app();
    let (gate, _open) = Gate::new(all_accepted);
    a.downloads = Downloads::new(gate);
    a.waker = Some(Arc::new(|| {}));
    let active: Vec<u32> = on(&a, Side::Active, true).into_iter().take(2).collect();
    let inactive = on(&a, Side::Inactive, true)[0];
    let steps = a.mods.undo_len();
    let mut mods: Vec<String> = active.iter().map(|&u| name(u)).collect();
    mods.push(name(inactive));
    a.apply(&Action::Unsubscribe { mods }).unwrap();
    let lines = &a.confirm.as_ref().unwrap().lines;
    assert!(
        lines
            .iter()
            .any(|l| l.contains("2 of them are in the load order")),
        "{lines:?}"
    );
    a.apply(&Action::ConfirmYes).unwrap();
    assert_eq!(a.mods.undo_len(), steps + 1, "one undo step");
    for uid in active.iter().copied().chain([inactive]) {
        assert!(!a.mods.list(Side::Active).contains(&uid));
        assert!(!shown(&a, uid));
    }
    // Undo can't put a mod being unsubscribed back in the load order.
    a.apply(&Action::Undo).unwrap();
    for &uid in &active {
        assert!(!a.mods.list(Side::Active).contains(&uid));
        assert!(!shown(&a, uid));
    }
}

#[test]
fn a_mod_steam_refuses_comes_back_and_says_why() {
    let mut a = app();
    let (gate, open) = Gate::new(steam_not_running);
    a.downloads = Downloads::new(gate);
    a.waker = Some(Arc::new(|| {}));
    let active = on(&a, Side::Active, true)[0];
    a.apply(&Action::Unsubscribe {
        mods: vec![name(active)],
    })
    .unwrap();
    a.apply(&Action::ConfirmYes).unwrap();
    assert!(!shown(&a, active));
    open.send(()).unwrap();
    wait(&mut a, |a| !a.downloads.is_busy());
    assert!(shown(&a, active), "back among the mods");
    assert!(!a.mods.is_hidden(active));
    assert_eq!(a.mods.place(active).map(|(s, _)| s), Some(Side::Inactive));
    let e = &a.downloads.entries[0];
    assert!(
        matches!(&e.state, State::Failed { why } if why.contains("Steam is not running")),
        "{:?}",
        e.state
    );
    assert!(a.notice.contains("back among your mods"), "{}", a.notice);
    // Undo puts it back in the load order.
    a.apply(&Action::Undo).unwrap();
    assert_eq!(a.mods.place(active).map(|(s, _)| s), Some(Side::Active));
}

#[test]
fn the_fake_steam_refuses_one_and_the_others_finish() {
    let mut a = app();
    // Headless made-up mods: the queue runs in place.
    let all = on(&a, Side::Inactive, true);
    let refused = all
        .iter()
        .copied()
        .find(|&u| made_up_id(u).ends_with("13"))
        .unwrap_or_else(|| panic!("a made-up id ending in 13 among {all:?}"));
    let fine = all.iter().copied().find(|&u| u != refused).unwrap();
    a.apply(&Action::Unsubscribe {
        mods: vec![name(fine), name(refused)],
    })
    .unwrap();
    a.apply(&Action::ConfirmYes).unwrap();
    let rows: Vec<(String, &'static str)> = a
        .downloads
        .entries
        .iter()
        .map(|e| (e.source.clone(), e.state.label()))
        .collect();
    assert_eq!(
        rows,
        [(made_up_id(fine), "Done"), (made_up_id(refused), "Failed")]
    );
    let why = match &a.downloads.entries[1].state {
        State::Failed { why } => why.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(why, "Steam refused it, access denied (15)");
    assert!(a.mods.get(fine).is_none());
    assert!(shown(&a, refused));
    // Tried again, it hides once more while it runs, and is refused again.
    let id = a.downloads.entries[1].id;
    a.apply(&Action::DownloadsRetry { id }).unwrap();
    assert_eq!(row_states(&a), ["Done", "Failed"]);
    assert!(shown(&a, refused));
}

#[test]
fn dont_show_again_skips_the_question_until_settings_bring_it_back() {
    let mut a = app();
    assert!(a.settings.path.is_none(), "tests never write the settings");
    let (gate, _open) = Gate::new(all_accepted);
    a.downloads = Downloads::new(gate);
    a.waker = Some(Arc::new(|| {}));
    let mods = on(&a, Side::Inactive, true);
    a.apply(&Action::Unsubscribe {
        mods: vec![name(mods[0])],
    })
    .unwrap();
    a.apply(&Action::ConfirmDontAsk { on: true }).unwrap();
    assert!(a.confirm.as_ref().unwrap().dont_ask);
    a.apply(&Action::ConfirmYes).unwrap();
    assert!(skipped(&a, SETTING));

    // No question: hidden straight away.
    a.apply(&Action::Unsubscribe {
        mods: vec![name(mods[1])],
    })
    .unwrap();
    assert!(a.confirm.is_none());
    assert!(!shown(&a, mods[1]));

    // Settings' switch brings the question back.
    a.apply(&Action::AskBefore {
        what: SETTING.into(),
        on: true,
    })
    .unwrap();
    assert!(!skipped(&a, SETTING));
    a.apply(&Action::Unsubscribe {
        mods: vec![name(mods[2])],
    })
    .unwrap();
    assert!(a.confirm.is_some());
    assert!(shown(&a, mods[2]));
    // Cancelled with the box ticked: nothing is kept.
    a.apply(&Action::ConfirmDontAsk { on: true }).unwrap();
    a.apply(&Action::ConfirmNo).unwrap();
    assert!(!skipped(&a, SETTING));
    assert!(shown(&a, mods[2]));
    assert!(
        a.apply(&Action::AskBefore {
            what: "everything".into(),
            on: false
        })
        .is_err()
    );
}

#[test]
fn steam_s_answer_is_read_from_the_child_s_output() {
    let read = crate::downloads::read_child(
        b"starting\nunsubscribed:22\nunsubscribed: 333 \nunsubscribed:x9\n",
        b"",
        true,
    );
    assert_eq!(
        read.accepted,
        ["22".to_string(), "333".to_string()].into_iter().collect()
    );
    assert_eq!(read.problem, None);

    let said = "Steam did not do all it was asked: 4444: Steam refused it, access denied \
                (15), 55: Steam did not confirm it, 6: Steam refused it (77)";
    let read = crate::downloads::read_child(b"unsubscribed:1\n", said.as_bytes(), false);
    assert!(read.accepted.contains("1"));
    assert_eq!(read.why("4444"), "Steam refused it, access denied (15)");
    assert_eq!(read.why("55"), "Steam did not confirm it");
    assert_eq!(read.why("6"), "Steam refused it (77)");
    // An id only inside a longer one isn't its part.
    assert_eq!(read.why("44"), said);

    let read = crate::downloads::read_child(
        b"",
        b"Steam is not running, or does not own the game\n",
        false,
    );
    assert!(read.accepted.is_empty());
    assert_eq!(
        read.why("7"),
        "Steam is not running, or does not own the game"
    );
    let silent = crate::downloads::read_child(b"", b"", false);
    assert!(silent.why("7").contains("didn't say why"));
    assert_eq!(
        crate::downloads::read_child(b"", b"", true).why("7"),
        "Steam did not confirm it"
    );
}

fn write_mod(folder: &Path, mod_name: &str, package: &str) {
    fs::create_dir_all(folder.join("About")).unwrap();
    fs::write(
        folder.join("About/About.xml"),
        format!(
            "<ModMetaData><name>{mod_name}</name><packageId>{package}</packageId></ModMetaData>"
        ),
    )
    .unwrap();
}

/// Stands in for the Recycle Bin: moves the folder to `<temp>/Bin`, beside the Workshop folder.
fn fake_bin(path: &Path) -> Result<(), trash::Error> {
    let bin = path.parent().unwrap().parent().unwrap().join("Bin");
    fs::create_dir_all(&bin).unwrap();
    fs::rename(path, bin.join(path.file_name().unwrap())).unwrap();
    Ok(())
}

fn no_bin(path: &Path) -> Result<(), trash::Error> {
    panic!("{} may not be moved", path.display())
}

/// A throwaway game: one Workshop mod in the load order, one inactive, and a local mod.
fn installed() -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    let paths = Paths {
        game: Some(temp.path().join("RimWorld")),
        workshop: Some(temp.path().join("Workshop")),
        config: Some(temp.path().join("Settings")),
        ..Default::default()
    };
    fs::create_dir_all(temp.path().join("RimWorld/Data")).unwrap();
    let workshop = paths.workshop.clone().unwrap();
    write_mod(&workshop.join("900002"), "Active shop", "test.active");
    write_mod(&workshop.join("900003"), "Inactive shop", "test.inactive");
    write_mod(
        &paths.local_mods().unwrap().join("Roads"),
        "Local roads",
        "test.roads",
    );
    let config = paths.mods_config().unwrap();
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        "<ModsConfigData><activeMods><li>test.active</li></activeMods></ModsConfigData>",
    )
    .unwrap();
    let game = Game::load(temp.path().to_path_buf(), &paths).unwrap();
    let mut a = App::with(
        Mods::new(game.library.active.clone(), game.library.inactive.clone()),
        "fixture",
    );
    a.game = Some(game);
    (temp, a)
}

#[test]
fn an_installed_game_is_never_unsubscribed_headless() {
    let (temp, mut a) = installed();
    let err = a
        .apply(&Action::Unsubscribe {
            mods: vec!["Inactive shop".into()],
        })
        .unwrap_err();
    assert!(err.contains("only in the window"), "{err}");
    assert!(temp.path().join("Workshop/900003").is_dir());
}

#[test]
fn a_pending_mod_stays_hidden_through_a_rescan_and_its_leftover_folder_goes_to_the_bin() {
    let (temp, mut a) = installed();
    let (gate, open) = Gate::new(all_accepted);
    a.downloads = Downloads::new(gate);
    a.downloads.grace = Duration::ZERO;
    a.downloads.bin = fake_bin;
    a.waker = Some(Arc::new(|| {}));
    let shop = a.find("Active shop").unwrap();
    let local = a.find("Local roads").unwrap();
    assert_eq!(workshop_id(&a, local), None);
    a.apply(&Action::Unsubscribe {
        mods: vec!["Active shop".into(), "Local roads".into()],
    })
    .unwrap();
    a.apply(&Action::ConfirmYes).unwrap();
    assert!(!shown(&a, shop));
    assert!(!a.mods.list(Side::Active).contains(&shop));

    // The library read again while Steam is asked: the folder's still there, the mod stays hidden.
    let game = a.game.as_ref().unwrap();
    let fresh = Game::load(game.home.clone(), &game.paths).unwrap();
    crate::live::take_library(&mut a, fresh.library, fresh.mod_stamp + 1);
    assert!(a.find("Active shop").is_none());
    assert!(a.mods.get(shop).is_some(), "still installed");
    assert!(a.mods.is_hidden(shop));
    assert!(!shown(&a, shop));
    assert!(shown(&a, local));

    open.send(()).unwrap();
    wait(&mut a, |a| !a.downloads.is_busy());
    let e = &a.downloads.entries[0];
    assert_eq!(e.state, State::Done, "{:?}", e.state);
    assert!(e.note.contains("Recycle Bin"), "{}", e.note);
    assert!(!temp.path().join("Workshop/900002").exists());
    assert!(temp.path().join("Bin/900002/About/About.xml").exists());
    assert!(temp.path().join("Workshop/900003").is_dir(), "not asked");
    assert!(temp.path().join("RimWorld/Mods/Roads").is_dir());
    // Read again without it; the saved load order still names it until Save, so it isn't shown.
    assert!(!shown(&a, shop));
    assert!(
        a.mods.changes() > 0,
        "leaving the load order waits for Save"
    );
    let inactive = a.find("Inactive shop").unwrap();
    assert!(shown(&a, inactive));
}

#[test]
fn only_confirmed_items_inside_the_workshop_folder_are_tidied() {
    let temp = tempfile::tempdir().unwrap();
    let workshop = temp.path().join("Workshop");
    write_mod(&workshop.join("111"), "Confirmed", "t.one");
    write_mod(&workshop.join("222"), "Not asked", "t.two");
    write_mod(&temp.path().join("Outside"), "Outside", "t.out");
    write_mod(&temp.path().join("Mods/333"), "Local", "t.three");

    // Only what's named, only digits, only right inside the Workshop folder.
    let said = tidy(
        &workshop,
        &["111".into(), "../Outside".into(), "444".into()],
        Duration::ZERO,
        fake_bin,
    );
    assert!(said[0].1.as_ref().is_ok_and(|s| s.contains("Recycle Bin")));
    assert!(said[1].1.is_err(), "not an item's folder: kept");
    assert!(
        said[2]
            .1
            .as_ref()
            .is_ok_and(|s| s.contains("Steam removed"))
    );
    assert!(!workshop.join("111").exists());
    assert!(temp.path().join("Bin/111").is_dir());
    assert!(workshop.join("222").is_dir());
    assert!(temp.path().join("Outside").is_dir());
    assert!(temp.path().join("Mods/333").is_dir());

    // A file, or a relative Workshop folder, is never moved.
    fs::write(workshop.join("555"), "not a folder").unwrap();
    let said = tidy(&workshop, &["555".into()], Duration::ZERO, no_bin);
    assert!(said[0].1.is_err());
    assert!(leftover(Path::new("Workshop"), "222").is_none());
    assert!(leftover(&workshop, "..").is_none());
    assert!(leftover(&workshop, "").is_none());
}

#[test]
fn steam_gets_its_grace_before_a_folder_is_moved() {
    let temp = tempfile::tempdir().unwrap();
    let workshop = temp.path().join("Workshop");
    write_mod(&workshop.join("777"), "Slow", "t.slow");
    let folder = workshop.join("777");
    // Steam removes it a moment later, within the grace: nothing goes to the bin.
    let steam = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        fs::remove_dir_all(folder).unwrap();
    });
    let said = tidy(&workshop, &["777".into()], Duration::from_secs(10), no_bin);
    steam.join().unwrap();
    assert!(
        said[0]
            .1
            .as_ref()
            .is_ok_and(|s| s.contains("Steam removed"))
    );
}

#[cfg(windows)]
#[test]
fn a_junction_out_of_the_workshop_folder_is_never_followed() {
    let temp = tempfile::tempdir().unwrap();
    let workshop = temp.path().join("Workshop");
    fs::create_dir_all(&workshop).unwrap();
    let outside = temp.path().join("Outside");
    write_mod(&outside, "Outside", "t.out");
    let linked = workshop.join("888");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&linked)
        .arg(&outside)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let said = tidy(&workshop, &["888".into()], Duration::ZERO, no_bin);
    assert!(said[0].1.is_err());
    assert!(outside.join("About/About.xml").exists());
    fs::remove_dir(&linked).unwrap();
}
