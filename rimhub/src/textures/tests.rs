//! The Textures screen's actions, through `App::apply`: on made-up mods (nothing on disk), and on
//! a made-up game in a temp folder (never the real one) for what changes files.

use super::*;
use crate::game::Game;
use crate::model::Mods;
use rimstack_core::mods::demo;
use rimstack_core::mods::library::Library;
use rimstack_core::rimworld::paths::ModRoot;

/// 120 made-up mods, every fourth active.
fn made_up() -> App {
    let (mut active, mut inactive) = (Vec::new(), Vec::new());
    for (i, m) in demo::generate(120).into_iter().enumerate() {
        match i % 4 {
            0 => active.push(m),
            _ => inactive.push(m),
        }
    }
    App::with(Mods::new(active, inactive), "test")
}

fn on(a: &mut App, action: Action) -> String {
    a.apply(&action)
        .unwrap_or_else(|e| panic!("{action:?}: {e}"));
    a.notice.clone()
}

#[test]
fn showing_the_screen_reads_made_up_conflicts_and_picks_the_first() {
    let mut a = made_up();
    on(
        &mut a,
        Action::Screen {
            screen: Screen::Textures,
        },
    );
    let t = &a.textures;
    assert!(t.made_up() && !t.pairs().is_empty());
    assert_eq!((t.pair, t.texture), (Some(0), Some(0)));
    assert!(t.lines.len() > t.pairs().len(), "the picked pair is open");
    let first = t.chosen().unwrap().name.clone();
    // Home and End step further than any list is long, and stop at the ends.
    on(
        &mut a,
        Action::TexturesStep {
            by: i32::MAX as isize,
        },
    );
    assert_eq!(a.textures.pair, Some(a.textures.pairs().len() - 1));
    on(
        &mut a,
        Action::TexturesStep {
            by: i32::MIN as isize,
        },
    );
    assert_eq!((a.textures.pair, a.textures.texture), (Some(0), Some(0)));
    let said = on(&mut a, Action::TexturesStep { by: 1 });
    assert_ne!(a.textures.chosen().unwrap().name, first);
    assert!(said.contains("is used"), "{said}");
    // Stepping past a pair's last texture goes on into the next pair.
    let n = a.textures.chosen_pair().unwrap().textures.len();
    for _ in 0..n {
        on(&mut a, Action::TexturesStep { by: 1 });
    }
    assert_eq!(a.textures.pair, Some(1));
}

#[test]
fn keeping_the_earlier_texture_sets_the_later_aside_and_keeping_the_later_puts_it_back() {
    let mut a = made_up();
    on(&mut a, Action::TexturesRead);
    let pair = a.textures.pairs()[0].clone();
    let (first, then) = (format!("#{}", pair.later), format!("#{}", pair.earlier));
    on(&mut a, Action::TexturesPair { first, then });
    assert_eq!(a.textures.pair, Some(0), "either order names the pair");
    let name = pair.textures[0].file().to_string();
    on(&mut a, Action::TexturesSelect { texture: name });
    let said = on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    assert!(said.contains("set aside"), "{said}");
    assert!(a.textures.chosen().unwrap().keeps_earlier());
    assert_eq!(a.textures.chosen_pair().unwrap().kept_earlier(), 1);
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: true,
        },
    );
    let all = a.textures.chosen_pair().unwrap();
    assert_eq!(all.kept_earlier(), all.textures.len());
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Later,
            all: true,
        },
    );
    assert_eq!(a.textures.chosen_pair().unwrap().kept_earlier(), 0);
    assert!(
        a.apply(&Action::TexturesSelect {
            texture: "no/such/texture".into()
        })
        .is_err()
    );
}

#[test]
fn a_made_up_texture_put_back_in_the_files_tab_shows_as_used_here() {
    let mut a = made_up();
    on(
        &mut a,
        Action::Screen {
            screen: Screen::Textures,
        },
    );
    let (later, name) = {
        let pair = &a.textures.pairs()[0];
        (pair.later, pair.textures[0].name.clone())
    };
    let file = format!("Textures/{name}.png");
    on(
        &mut a,
        Action::HideFile {
            name: format!("#{later}"),
            file: file.clone(),
        },
    );
    let shown = |a: &App| a.textures.pairs()[0].textures[0].clone();
    assert!(shown(&a).later_hidden && shown(&a).keeps_earlier());
    on(
        &mut a,
        Action::UnhideFile {
            name: format!("#{later}"),
            file,
        },
    );
    assert!(!shown(&a).later_hidden, "no Read again needed");
}

#[test]
fn the_difference_is_worked_out_and_the_filter_narrows_the_pairs() {
    let mut a = made_up();
    on(&mut a, Action::TexturesRead);
    on(
        &mut a,
        Action::TexturesLook {
            look: Look::Difference,
        },
    );
    let (_, diff) = a.textures.difference.as_ref().expect("made in place");
    let diff = diff.as_ref().unwrap();
    assert!(diff.differing > 0 && diff.differing <= diff.total);
    let name = a.textures.chosen().unwrap().name.clone();
    let word = name.rsplit('/').next().unwrap().to_string();
    on(&mut a, Action::TexturesFilter { text: word.clone() });
    let shown: Vec<Line> = a.textures.lines.clone();
    assert!(!shown.is_empty());
    for line in shown {
        if let Line::Texture(p, t) = line {
            assert!(a.textures.pairs()[p].textures[t].name.contains(&word));
        }
    }
    on(
        &mut a,
        Action::TexturesFilter {
            text: "zzz-nothing".into(),
        },
    );
    assert!(a.textures.lines.is_empty());
    assert!(a.apply(&Action::TexturesStep { by: 1 }).is_err());
}

#[test]
fn up_to_1_6_made_up_textures_convert_skip_and_are_removed_after_asking() {
    let mut a = made_up();
    a.mods.set_game("1.6");
    on(&mut a, Action::TexturesPart { part: Part::Dds });
    assert!(a.textures.converts());
    let waiting = a
        .textures
        .rows()
        .iter()
        .find(|r| r.sum.not_converted() > 0)
        .map(|r| r.uid)
        .unwrap();
    let name = format!("#{waiting}");
    on(
        &mut a,
        Action::TexturesPick {
            name: Some(name.clone()),
        },
    );
    on(
        &mut a,
        Action::TexturesConvert {
            name: Some(name.clone()),
        },
    );
    let row = a.textures.picked_row().unwrap();
    assert_eq!((row.sum.not_converted(), row.sum.out_of_date), (0, 0));
    assert!(row.made() > 0);
    on(&mut a, Action::TexturesRemove { name: name.clone() });
    assert_eq!(a.textures.picked_row().unwrap().made(), 0);

    on(
        &mut a,
        Action::TexturesSkip {
            name: name.clone(),
            on: true,
        },
    );
    assert!(a.textures.picked_row().unwrap().skipped);
    on(&mut a, Action::TexturesConvert { name: None });
    assert!(
        a.textures.picked_row().unwrap().sum.not_converted() > 0,
        "skipped"
    );
    assert!(
        a.textures
            .rows()
            .iter()
            .all(|r| r.skipped || !r.waits(true))
    );

    assert!(a.apply(&Action::TexturesConfirm).is_err(), "nothing asked");
    on(
        &mut a,
        Action::TexturesAsk {
            ask: Ask::RemoveAll,
        },
    );
    on(&mut a, Action::TexturesCancelAsk);
    assert!(
        a.textures.rows().iter().any(|r| r.made() > 0),
        "cancel keeps them"
    );
    on(
        &mut a,
        Action::TexturesAsk {
            ask: Ask::RemoveAll,
        },
    );
    on(&mut a, Action::TexturesConfirm);
    assert!(a.textures.rows().iter().all(|r| r.made() == 0));
    assert!(a.textures.ask.is_none());
}

#[test]
fn from_1_7_nothing_converts_and_spare_and_refused_files_are_found_and_cleared() {
    let mut a = made_up();
    a.mods.set_game("1.7");
    on(&mut a, Action::TexturesPart { part: Part::Dds });
    assert_eq!(
        a.apply(&Action::TexturesConvert { name: None }),
        Err(NO_CONVERSION.to_string())
    );
    assert!(
        a.apply(&Action::TexturesAsk {
            ask: Ask::DeleteSpare
        })
        .is_err()
    );
    on(&mut a, Action::TexturesFindSpare);
    let found = a.textures.found.clone().unwrap();
    assert_eq!(found.kind, FoundKind::Spare);
    assert!(found.files() > 0 && found.bytes() > 0);
    on(&mut a, Action::TexturesFold { group: 0 });
    assert!(a.textures.found.as_ref().unwrap().lines().len() > found.groups.len());
    let before: usize = a
        .textures
        .scan
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|r| r.sum.shipped)
        .sum();
    on(
        &mut a,
        Action::TexturesAsk {
            ask: Ask::DeleteSpare,
        },
    );
    let said = on(&mut a, Action::TexturesConfirm);
    assert!(said.contains("deleted"), "{said}");
    assert!(a.textures.found.is_none());
    let after: usize = a
        .textures
        .scan
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|r| r.sum.shipped)
        .sum();
    assert_eq!(before - after, found.files());

    on(&mut a, Action::TexturesAudit);
    assert!(a.textures.found.as_ref().unwrap().files() > 0);
    on(&mut a, Action::TexturesAsk { ask: Ask::SetAside });
    on(&mut a, Action::TexturesConfirm);
    assert_eq!(a.textures.found.as_ref().unwrap().files(), 0);
    on(&mut a, Action::TexturesCloseFound);
    assert!(a.textures.found.is_none());
}

// ---------------------------------------------------------------------------------------------
// A made-up game in a temp folder.

fn about(dir: &Path, id: &str) {
    std::fs::create_dir_all(dir.join("About")).unwrap();
    std::fs::write(
        dir.join("About/About.xml"),
        format!("<ModMetaData><packageId>{id}</packageId><name>{id}</name></ModMetaData>"),
    )
    .unwrap();
}

fn png(at: &Path, shade: u8) -> Vec<u8> {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let picture = RgbaImage::from_fn(16, 16, |x, y| {
        image::Rgba([(x * 12) as u8 ^ shade, (y * 12) as u8, shade, 255])
    });
    picture.save(at).unwrap();
    std::fs::read(at).unwrap()
}

/// Two local mods, both active, that ship `Textures/Things/rock.png`, on game `version`;
/// `tmp/data` stands in for `<data>`.
fn installed(tmp: &Path, version: &str) -> App {
    let mods = tmp.join("Mods");
    for (folder, id, shade) in [("a", "test.rocka", 10u8), ("b", "test.rockb", 200)] {
        about(&mods.join(folder), id);
        png(&mods.join(folder).join("Textures/Things/rock.png"), shade);
    }
    let roots = [ModRoot {
        path: mods.clone(),
        source: Source::Local,
    }];
    let mut library = Library::default();
    library.installed = rimstack_core::mods::library::scan(&roots);
    library.game_version = version.to_string();
    let mut active = Vec::new();
    for folder in ["a", "b"] {
        let (id, inst) = library.ids().find(|(_, m)| m.folder == folder).unwrap();
        let mut m = demo::generate(1).remove(0);
        m.name = inst.display_name().to_string();
        m.id = inst.key().unwrap();
        m.installed = Some(id);
        active.push(m);
    }
    let mut a = App::with(Mods::new(active, Vec::new()), "test");
    a.game = Some(Game::at(tmp.join("Config/ModsConfig.xml"), library));
    a.textures.files = Some(Files {
        own: tmp.join("data/RimHub"),
        theirs: tmp.join("data/RimStack"),
    });
    a
}

#[test]
fn an_installed_pair_is_kept_by_renaming_the_later_file_and_put_back_by_renaming_it_again() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.6.4633 rev1260");
    on(&mut a, Action::TexturesRead);
    assert_eq!(a.textures.pairs().len(), 1);
    let shared = a.textures.chosen().unwrap().clone();
    assert_eq!(shared.name, "things/rock");
    assert_eq!(shared.later_size, Some((16, 16)));
    assert!(shared.later_bytes > 0);
    let later = tmp.path().join("Mods/b/Textures/Things/rock.png");
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    assert!(!later.exists(), "the later mod's file is renamed");
    let mut hidden_name = later.clone().into_os_string();
    hidden_name.push(hidden::SUFFIX);
    assert!(PathBuf::from(&hidden_name).is_file());
    assert!(tmp.path().join("data/RimHub/hidden.json").is_file());
    assert!(
        !tmp.path().join("data/RimStack").exists(),
        "RimStack's folder is never written"
    );
    assert!(a.textures.chosen().unwrap().keeps_earlier());
    // Read again from disk, the choice is still there.
    on(&mut a, Action::TexturesRead);
    assert!(a.textures.chosen().unwrap().keeps_earlier());
    on(
        &mut a,
        Action::TexturesLook {
            look: Look::Difference,
        },
    );
    let (_, diff) = a.textures.difference.as_ref().unwrap();
    assert!(diff.as_ref().unwrap().differing > 0);
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Later,
            all: true,
        },
    );
    assert!(later.is_file(), "put back under its own name");
    assert!(!a.textures.chosen().unwrap().chosen());
}

#[test]
fn a_texture_kept_is_journaled_and_taken_back_only_while_the_files_are_as_left() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.6.4633 rev1260");
    on(&mut a, Action::TexturesRead);
    let later = tmp.path().join("Mods/b/Textures/Things/rock.png");
    let keep = |a: &mut App, from| {
        on(a, Action::TexturesKeep { from, all: false });
        a.history.kept.journal.last().unwrap().clone()
    };
    let set_aside = keep(&mut a, Keep::Earlier);
    assert_eq!(set_aside.kind, JOURNAL);
    assert!(!later.exists());
    on(&mut a, Action::HistoryTakeBack { id: set_aside.id });
    assert!(later.is_file(), "put back under its own name");
    assert!(a.history.entry(set_aside.id).unwrap().taken_back);
    assert!(!a.textures.chosen().unwrap().chosen());
    assert!(
        !tmp.path().join("data/RimStack").exists(),
        "RimStack's folder is never written"
    );

    // A texture put back by keeping the later one is set aside again by taking that back.
    let again = keep(&mut a, Keep::Earlier);
    assert_ne!(again.id, set_aside.id);
    let put_back = keep(&mut a, Keep::Later);
    assert!(later.is_file());
    on(&mut a, Action::HistoryTakeBack { id: put_back.id });
    assert!(!later.exists(), "set aside again");

    // The set-aside file is changed outside RimHub: refused, and nothing moves.
    let aside = PathBuf::from({
        let mut name = later.clone().into_os_string();
        name.push(hidden::SUFFIX);
        name
    });
    std::fs::write(&aside, b"edited by someone else").unwrap();
    a.apply(&Action::HistoryTakeBack { id: again.id }).unwrap();
    assert!(a.notice.contains("isn't as RimHub left it"), "{}", a.notice);
    assert!(!later.exists() && aside.is_file());
    assert!(!a.history.entry(again.id).unwrap().taken_back);
}

#[test]
fn a_made_up_texture_kept_is_taken_back_in_memory() {
    let mut a = made_up();
    on(
        &mut a,
        Action::Screen {
            screen: Screen::Textures,
        },
    );
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: true,
        },
    );
    let entry = a.history.kept.journal.last().unwrap().clone();
    assert!(entry.what.starts_with("Set aside"), "{}", entry.what);
    assert_eq!(
        a.textures.chosen_pair().unwrap().kept_earlier(),
        a.textures.chosen_pair().unwrap().textures.len()
    );
    on(&mut a, Action::HistoryTakeBack { id: entry.id });
    assert_eq!(a.textures.chosen_pair().unwrap().kept_earlier(), 0);
    let err = a
        .apply(&Action::HistoryTakeBack { id: entry.id })
        .unwrap_err();
    assert!(err.contains("already"), "{err}");
}

#[test]
fn up_to_1_6_an_installed_mod_converts_writes_the_manifest_first_and_removes_only_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.6.4633 rev1260");
    let dds = tmp.path().join("Mods/a/Textures/Things/rock.dds");
    let theirs = tmp.path().join("Mods/b/Textures/Things/rock.dds");
    std::fs::write(&theirs, b"shipped by the mod").unwrap();
    on(&mut a, Action::TexturesPart { part: Part::Dds });
    assert!(a.textures.converts());
    on(&mut a, Action::TexturesConvert { name: None });
    assert!(dds.is_file());
    assert!(tmp.path().join("data/RimHub/textures.json").is_file());
    assert_eq!(std::fs::read(&theirs).unwrap(), b"shipped by the mod");
    // The reading after converting counts it as made.
    let row = |a: &App, folder: &str| {
        a.textures
            .scan
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .find(|r| r.key.ends_with(folder))
            .cloned()
            .unwrap()
    };
    assert_eq!(row(&a, "rocka").made(), 1);
    assert_eq!(row(&a, "rockb").sum.shipped, 1);
    on(
        &mut a,
        Action::TexturesAsk {
            ask: Ask::RemoveAll,
        },
    );
    on(&mut a, Action::TexturesConfirm);
    assert!(!dds.exists(), "the one RimHub made is deleted");
    assert!(theirs.is_file(), "the mod's own is left");
    assert_eq!(row(&a, "rocka").made(), 0);
}

#[test]
fn from_1_7_an_installed_mod_s_bad_dds_is_set_aside_by_renaming() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.7.5005 rev1082");
    let bad = tmp.path().join("Mods/a/Textures/Things/rock.dds");
    std::fs::write(&bad, b"not a dds at all").unwrap();
    on(&mut a, Action::TexturesPart { part: Part::Dds });
    assert!(!a.textures.converts());
    on(&mut a, Action::TexturesAudit);
    let found = a.textures.found.clone().unwrap();
    assert_eq!(found.files(), 1);
    assert_eq!(found.groups[0].items[0].shown, "Textures/Things/rock.dds");
    on(&mut a, Action::TexturesAsk { ask: Ask::SetAside });
    on(&mut a, Action::TexturesConfirm);
    assert!(!bad.exists());
    assert!(
        tmp.path()
            .join("Mods/a/Textures/Things/rock.dds.rimstack-bad")
            .is_file()
    );
    assert_eq!(
        a.textures.found.as_ref().unwrap().files(),
        0,
        "checked again"
    );
}

#[test]
fn from_1_7_a_workshop_mod_s_spare_dds_is_deleted_only_after_asking() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.7.5005 rev1082");
    // Made into a Workshop mod: Steam brings its files back, so its spare DDS may go.
    let workshop = tmp.path().join("workshop");
    about(&workshop.join("2000"), "test.hats");
    let hat = workshop.join("2000/Textures/hat.png");
    std::fs::create_dir_all(hat.parent().unwrap()).unwrap();
    // RimStack's own test picture: a gradient its DXT1 keeps close enough to count as the same.
    RgbaImage::from_fn(32, 32, |x, y| {
        image::Rgba([(x * 4) as u8, (y * 4) as u8, 90, 255])
    })
    .save(&hat)
    .unwrap();
    let picture = std::fs::read(&hat).unwrap();
    let spare_dds = hat.with_extension("dds");
    std::fs::write(&spare_dds, core::encode(&picture).unwrap()).unwrap();
    let game = a.game.as_mut().unwrap();
    let found = rimstack_core::mods::library::scan(&[ModRoot {
        path: workshop,
        source: Source::Workshop,
    }]);
    game.library.installed.extend(found);
    let (id, inst) = game
        .library
        .ids()
        .find(|(_, m)| m.folder == "2000")
        .unwrap();
    let mut m = demo::generate(1).remove(0);
    m.name = "Hats".into();
    m.id = inst.key().unwrap();
    m.installed = Some(id);
    let mut active: Vec<_> = a
        .mods
        .list(Side::Active)
        .iter()
        .map(|&u| a.mods.get(u).unwrap().clone())
        .collect();
    active.push(m);
    let game = a.game.take();
    let files = a.textures.files.clone();
    a = App::with(Mods::new(active, Vec::new()), "test");
    a.game = game;
    a.textures.files = files;

    on(&mut a, Action::TexturesPart { part: Part::Dds });
    on(&mut a, Action::TexturesFindSpare);
    let found = a.textures.found.clone().unwrap();
    assert_eq!((found.kind, found.files()), (FoundKind::Spare, 1));
    assert_eq!(found.groups[0].name, "Hats");
    assert!(spare_dds.is_file(), "finding deletes nothing");
    on(
        &mut a,
        Action::TexturesAsk {
            ask: Ask::DeleteSpare,
        },
    );
    assert!(spare_dds.is_file(), "asking deletes nothing");
    let said = on(&mut a, Action::TexturesConfirm);
    assert!(said.starts_with("1 DDS file deleted"), "{said}");
    assert!(!spare_dds.exists() && hat.is_file());
}

#[test]
fn a_busy_job_refuses_another_and_stop_needs_a_job() {
    let mut a = made_up();
    assert!(a.apply(&Action::TexturesStop).is_err());
    on(&mut a, Action::TexturesRead);
    assert!(!a.textures.is_running(), "headless runs in place");
    assert!(describe(&a)["pairs"].as_u64().unwrap() > 0);
}

#[test]
fn with_a_window_reading_runs_on_a_thread_that_poll_lands() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.6.4633 rev1260");
    let woken = Arc::new(AtomicUsize::new(0));
    let count = woken.clone();
    a.waker = Some(Arc::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
    }));
    let said = on(&mut a, Action::TexturesRead);
    assert!(said.starts_with("Reading textures"), "{said}");
    assert!(a.textures.is_running());
    assert!(
        a.apply(&Action::TexturesAudit).is_err(),
        "one job at a time"
    );
    let start = std::time::Instant::now();
    while a.textures.is_running() {
        a.poll();
        assert!(start.elapsed().as_secs() < 20, "the reading never landed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(woken.load(Ordering::Relaxed) > 0);
    assert_eq!(a.textures.pairs().len(), 1);
    assert!(a.notice.starts_with("Textures read"), "{}", a.notice);
}

#[test]
fn comparison_actions_move_the_split_and_clamp_the_shared_view() {
    let mut app = made_up();
    on(&mut app, Action::TexturesLook { look: Look::Wipe });
    assert_eq!(app.textures.look, Look::Wipe);
    on(&mut app, Action::TexturesSplit { at: -1.0 });
    assert_eq!(app.textures.view.split, 0.0);
    on(&mut app, Action::TexturesSplit { at: 2.0 });
    assert_eq!(app.textures.view.split, 1.0);
    on(
        &mut app,
        Action::TexturesZoom {
            scale: 40.0,
            around: None,
        },
    );
    assert_eq!(app.textures.view.zoom, MOST_ZOOM);
    on(
        &mut app,
        Action::TexturesZoom {
            scale: 2.0,
            around: None,
        },
    );
    assert_eq!(
        app.textures.view.pan(),
        [0.0, 0.0],
        "zooming on the middle keeps it"
    );
    on(&mut app, Action::TexturesPan { x: 5.0, y: -5.0 });
    assert_eq!(
        app.textures.view.pan(),
        [0.5, -0.5],
        "never past the picture's edge"
    );
    on(
        &mut app,
        Action::TexturesZoom {
            scale: 0.5,
            around: None,
        },
    );
    assert_eq!(app.textures.view.zoom, 1.0);
    assert_eq!(
        app.textures.view.pan(),
        [0.0, 0.0],
        "the whole picture can't be moved"
    );
    // Zooming on the left edge keeps the left edge where it is.
    on(
        &mut app,
        Action::TexturesZoom {
            scale: 2.0,
            around: Some([0.0, 0.5]),
        },
    );
    assert_eq!(app.textures.view.pan(), [0.5, 0.0]);
    for bad in [
        Action::TexturesZoom {
            scale: f32::NAN,
            around: None,
        },
        Action::TexturesZoom {
            scale: 2.0,
            around: Some([f32::INFINITY, 0.0]),
        },
        Action::TexturesSplit { at: f32::NAN },
        Action::TexturesPan {
            x: 0.0,
            y: f32::NAN,
        },
    ] {
        assert!(app.apply(&bad).is_err(), "{bad:?}");
    }
    on(
        &mut app,
        Action::TexturesLook {
            look: Look::Difference,
        },
    );
    assert_eq!(
        app.textures.view.zoom, 2.0,
        "the view is shared by every look"
    );
    on(&mut app, Action::TexturesResetView);
    assert_eq!(app.textures.view, TextureView::default());
}

#[test]
fn the_slider_shows_the_earlier_left_of_the_line_and_zoom_samples_both_alike() {
    let red = |r: u8| [r, 0, 0, 255];
    let line = [1, 2, 3, 255];
    let earlier = Pixels::from_rgba(1, 1, red(20).to_vec());
    let later = Pixels::from_rgba(2, 1, [red(40), red(60)].concat());
    let at = |p: &Pixels, x: u32| {
        let (w, h) = p.size();
        assert_eq!(
            (w, h),
            (512, 256),
            "the later picture's shape, at a fixed size"
        );
        let i = x as usize * 4;
        p.rgba()[i..i + 4].to_vec()
    };
    let mut view = TextureView::default();
    let wipe = view.wipe(&later, &earlier, line).unwrap();
    assert_eq!(at(&wipe, 100), red(20));
    assert_eq!(at(&wipe, 256), line);
    assert_eq!(at(&wipe, 300), red(60));
    view.split = 0.0;
    let wipe = view.wipe(&later, &earlier, line).unwrap();
    assert_eq!(at(&wipe, 100), red(40), "all the later one's");
    view.zoom_to(2.0, [0.5, 0.5]);
    view.move_by(1.0, 0.0);
    assert_eq!(
        at(&view.picture(&later).unwrap(), 500),
        red(40),
        "the left half fills it"
    );
    view.split = 1.0;
    let wipe = view.wipe(&later, &earlier, line).unwrap();
    assert_eq!(
        at(&wipe, 300),
        red(20),
        "all the earlier one's, zoomed alike"
    );

    // A rebuild that changes nothing reuses the picture drawn.
    let mut app = made_up();
    app.textures.view = view;
    let first = app.textures.framed(&later, Some((&earlier, line))).unwrap();
    let again = app.textures.framed(&later, Some((&earlier, line))).unwrap();
    assert_eq!(first.signature(), again.signature());
    app.textures.view.split = 0.5;
    let moved = app.textures.framed(&later, Some((&earlier, line))).unwrap();
    assert_ne!(first.signature(), moved.signature());
    app.textures.view = TextureView::default();
    let whole = app.textures.framed(&later, None).unwrap();
    assert_eq!(
        whole.signature(),
        later.signature(),
        "unzoomed shows the texture itself"
    );
}

// ---------------------------------------------------------------------------------------------
// Replaces the game's.

/// A zip holding the files as they are.
fn pack(at: &Path, files: &[(&str, &[u8])]) {
    let (mut bytes, mut listed) = (Vec::new(), Vec::new());
    for (name, held) in files {
        let start = bytes.len() as u32;
        let length = (held.len() as u32).to_le_bytes();
        let named = (name.len() as u16).to_le_bytes();
        bytes.extend(0x0403_4b50u32.to_le_bytes());
        bytes.extend([0u8; 14]);
        bytes.extend([&length[..], &length, &named, &[0; 2]].concat());
        bytes.extend(name.as_bytes());
        bytes.extend(*held);
        listed.extend(0x0201_4b50u32.to_le_bytes());
        listed.extend([0u8; 16]);
        listed.extend([&length[..], &length, &named, &[0; 12]].concat());
        listed.extend(start.to_le_bytes());
        listed.extend(name.as_bytes());
    }
    let start = bytes.len() as u32;
    bytes.extend(&listed);
    bytes.extend(0x0605_4b50u32.to_le_bytes());
    bytes.extend([0u8; 8]);
    bytes.extend((listed.len() as u32).to_le_bytes());
    bytes.extend(start.to_le_bytes());
    bytes.extend([0u8; 2]);
    std::fs::write(at, bytes).unwrap();
}

/// A texture of one colour as the game packs it.
fn packed_square(side: u32, colour: [u8; 4]) -> Vec<u8> {
    let mut dds = vec![0u8; 148];
    dds[..4].copy_from_slice(b"DDS ");
    dds[12..16].copy_from_slice(&side.to_le_bytes());
    dds[16..20].copy_from_slice(&side.to_le_bytes());
    dds[84..88].copy_from_slice(b"DX10");
    dds[128] = 28;
    dds.extend(colour.repeat((side * side) as usize));
    dds
}

fn solid_png(at: &Path, colour: [u8; 4]) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    RgbaImage::from_pixel(16, 16, image::Rgba(colour))
        .save(at)
        .unwrap();
}

#[test]
fn a_made_up_replacements_list_shows_boost_and_undo() {
    let mut a = made_up();
    a.mods.set_game("1.7");
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    assert!(!a.textures.replacements().is_empty());
    let first = a.textures.picked_replacement().unwrap().clone();
    assert_eq!(first.name, MADE_UP_FAINT);
    let prepared = a.textures.prepared_for(&first).unwrap();
    assert!(prepared.mod_opacity.as_ref().unwrap().raised.is_some());
    on(&mut a, Action::TexturesBoost { on: true });
    assert!(a.textures.boost);
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    assert!(a.textures.picked_replacement().unwrap().hidden);
    let entry = a.history.kept.journal.last().unwrap().clone();
    assert_eq!(entry.kind, JOURNAL);
    on(&mut a, Action::HistoryTakeBack { id: entry.id });
    assert!(!a.textures.picked_replacement().unwrap().hidden);

    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: true,
        },
    );
    assert!(
        a.textures
            .replacements()
            .iter()
            .filter(|r| r.uid == first.uid)
            .all(|r| r.hidden)
    );
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Later,
            all: true,
        },
    );
    assert!(
        a.textures
            .replacements()
            .iter()
            .filter(|r| r.uid == first.uid)
            .all(|r| !r.hidden)
    );

    let mut old = made_up();
    old.mods.set_game("1.6");
    on(
        &mut old,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    assert!(old.textures.replacements().is_empty());
}

#[test]
fn from_1_7_a_mod_texture_matching_the_game_s_pack_is_listed_and_kept_either_way() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.7.5005 rev1082");
    let game = tmp.path().join("game");
    let wall = tmp.path().join("Mods/a/Textures/Things/Wall.png");
    solid_png(&wall, [200, 90, 40, 255]);
    let packed_wall = packed_square(16, [196, 90, 40, 255]);
    std::fs::create_dir_all(&game).unwrap();
    pack(
        &game.join("Assets.zip"),
        &[("Resources/Textures/Things/Wall.psd.dds", &packed_wall)],
    );
    a.game.as_mut().unwrap().game_dir = Some(game);

    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    assert_eq!(a.textures.replacements().len(), 1);
    let repl = a.textures.picked_replacement().unwrap().clone();
    assert_eq!(repl.name, "things/wall");
    assert!(repl.packed.is_some());
    assert_eq!(repl.size, Some((16, 16)));

    // The game's compression moves pixels a little: still the same within compressed tolerance.
    on(
        &mut a,
        Action::TexturesLook {
            look: Look::Difference,
        },
    );
    let (_, diff) = a.textures.difference.as_ref().unwrap();
    assert_eq!(diff.as_ref().unwrap().differing, 0);

    let hidden_file = tmp.path().join("data/RimHub/hidden.json");
    let hidden_wall = set_aside_name(&wall);
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    assert!(!wall.exists());
    assert!(hidden_wall.is_file());
    assert!(hidden_file.is_file());
    assert!(a.textures.game_used(&repl));
    let record = Hidden::read(&hidden_file);
    assert_eq!(record.in_mod(&tmp.path().join("Mods/a")), [wall.as_path()]);

    // The change is in the journal and taking it back puts the mod's file back.
    let entry = a.history.kept.journal.last().unwrap().clone();
    assert_eq!(entry.kind, JOURNAL);
    on(&mut a, Action::HistoryTakeBack { id: entry.id });
    assert!(wall.is_file());
    assert!(!hidden_wall.exists());
    assert!(!a.textures.game_used(&repl));

    // Keep the game's again, read again (hidden ones still listed), then keep the mod's.
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    assert!(hidden_wall.is_file());
    on(&mut a, Action::TexturesRead);
    assert_eq!(a.textures.replacements().len(), 1);
    let repl = a.textures.replacements()[0].clone();
    assert!(a.textures.game_used(&repl));
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Later,
            all: false,
        },
    );
    assert!(wall.is_file());
    assert!(!hidden_wall.exists());
    let repl = a.textures.replacements()[0].clone();
    assert!(!a.textures.game_used(&repl));
    assert!(
        Hidden::read(&hidden_file)
            .in_mod(&tmp.path().join("Mods/a"))
            .is_empty()
    );

    // Before 1.7 the same packed texture is not listed.
    let mut old = installed(tmp.path(), "1.6.4633 rev1260");
    old.game.as_mut().unwrap().game_dir = Some(tmp.path().join("game"));
    on(
        &mut old,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    assert!(old.textures.replacements().is_empty());
}

#[test]
fn the_keep_mods_and_keep_game_s_buttons_follow_which_texture_is_used() {
    use crate::ui;
    use rune::{Env, Runtime};

    let build = |a: App| {
        let mut rt = Runtime::new(a, ui::view, (1440.0, 880.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        rt
    };
    let button = |rt: &Runtime<App>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is laid out"))
    };
    let mut a = made_up();
    a.mods.set_game("1.7");
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    // The picked mod's copy is used: keeping it is greyed out, keeping the game's is live.
    let rt = build(a);
    assert!(
        button(&rt, "textures-replace-keep-game").focusable,
        "Keeping the game's is enabled while the mod's is used"
    );
    assert!(
        !button(&rt, "textures-replace-keep-mod").focusable,
        "Keeping the mod's is greyed while its copy is already used"
    );
    let folders: Vec<[f32; 4]> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("textures-replace-folder-"))
        })
        .map(|e| e.rect)
        .collect();
    assert!(!folders.is_empty(), "folder rows are laid out");
    for rect in folders {
        assert!(
            (24.0..=32.0).contains(&rect[3]),
            "a folder row is compact, not a texture row: {rect:?}"
        );
    }

    // Set the mod's aside: now the game's is used, so the buttons swap.
    let mut a = rt.state;
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    let rt = build(a);
    assert!(
        !button(&rt, "textures-replace-keep-game").focusable,
        "Keeping the game's is greyed while it is used"
    );
    assert!(
        button(&rt, "textures-replace-keep-mod").focusable,
        "Keeping the mod's is live once its file is set aside"
    );
}

#[test]
fn two_mods_replacing_one_name_have_one_winner_and_keep_the_game_s_hides_both_in_one_step() {
    let mut a = made_up();
    a.mods.set_game("1.7");
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    let steel: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.name == "things/item/resource/steel")
        .cloned()
        .collect();
    assert_eq!(steel.len(), 2, "both made-up mods replace steel");
    let (earlier, later) = (steel[0].clone(), steel[1].clone());
    let (earlier_name, later_name) = (name_of(&a)(earlier.uid), name_of(&a)(later.uid));
    assert_ne!(earlier.uid, later.uid);

    // Both mods' copies are in place, so the later one wins and the earlier one loses.
    assert!(!earlier.hidden && !later.hidden);
    assert!(!a.textures.game_used(&earlier));
    assert!(a.textures.replacement_used(&later));
    assert!(!a.textures.replacement_used(&earlier));
    assert_eq!(
        a.textures.loses_to(&earlier).map(|w| w.uid),
        Some(later.uid)
    );
    let pick = |a: &mut App, repl: &Replaced| {
        on(
            a,
            Action::TexturesReplacePick {
                texture: repl.name.clone(),
                name: Some(format!("#{}", repl.uid)),
            },
        )
    };
    let described = describe(&a);
    let rows = described["replaces"].as_array().unwrap();
    let losing = rows
        .iter()
        .find(|r| r["mod"] == earlier_name && r["name"] == "things/item/resource/steel")
        .unwrap();
    assert_eq!(losing["loses_to"], later_name);
    assert_eq!(losing["used"], false);

    // Keeping the losing mod's says why and leaves both files and the record alone.
    pick(&mut a, &earlier);
    let err = a
        .apply(&Action::TexturesKeep {
            from: Keep::Later,
            all: false,
        })
        .unwrap_err();
    assert!(
        err.contains(&later_name) && err.contains("loads later"),
        "{err}"
    );
    assert!(!earlier.hidden && !later.hidden, "nothing changed");

    // Keeping the game's hides every active mod's copy of the name in one undo step.
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    let steel_now: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.name == "things/item/resource/steel")
        .cloned()
        .collect();
    assert!(steel_now.iter().all(|r| r.hidden), "{steel_now:?}");
    assert!(steel_now.iter().all(|r| a.textures.game_used(r)));
    assert!(
        a.textures
            .replacement_winner("things/item/resource/steel")
            .is_none()
    );
    let entry = a.history.kept.journal.last().unwrap().clone();
    assert_eq!(entry.kind, JOURNAL);
    on(&mut a, Action::HistoryTakeBack { id: entry.id });
    let steel_back: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.name == "things/item/resource/steel")
        .cloned()
        .collect();
    assert!(
        steel_back.iter().all(|r| !r.hidden),
        "one undo puts both copies back: {steel_back:?}"
    );
    assert!(a.textures.replacement_used(&later));
}

#[test]
fn keeping_the_game_s_for_all_counts_only_what_changes_and_uses_put_it_back_once() {
    let mut a = made_up();
    a.mods.set_game("1.7");
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    let steel: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.name == "things/item/resource/steel")
        .cloned()
        .collect();
    let later = steel[1].clone();
    assert!(!later.hidden, "the later mod's steel starts in place");
    let mod_textures_before: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.uid == later.uid)
        .cloned()
        .collect();
    let already_aside: Vec<String> = mod_textures_before
        .iter()
        .filter(|r| r.hidden)
        .map(|r| r.name.clone())
        .collect();
    assert_eq!(already_aside, ["things/plant/tree_oak"]);
    let mod_name = name_of(&a)(later.uid);
    on(
        &mut a,
        Action::TexturesReplacePick {
            texture: later.name.clone(),
            name: Some(format!("#{}", later.uid)),
        },
    );
    let said = on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: true,
        },
    );
    assert_eq!(
        said,
        format!(
            "Set aside 1 texture of {mod_name}: the game's is used (Keep the mod's to put it back). 1 copy from another mod was set aside too"
        )
    );
    let mod_textures: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.uid == later.uid)
        .cloned()
        .collect();
    assert!(mod_textures.iter().all(|r| r.hidden));
    // The earlier mod's copy of the shared steel was hidden too, and one undo restores both mods.
    let earlier_steel = steel[0].clone();
    assert!(
        a.textures
            .replacements()
            .iter()
            .find(|r| r.uid == earlier_steel.uid && r.name == earlier_steel.name)
            .is_some_and(|r| r.hidden)
    );
    let entry = a.history.kept.journal.last().unwrap().clone();
    on(&mut a, Action::HistoryTakeBack { id: entry.id });
    let earlier_back = a
        .textures
        .replacements()
        .iter()
        .find(|r| r.uid == earlier_steel.uid && r.name == earlier_steel.name)
        .cloned()
        .unwrap();
    let later_steel_back = a
        .textures
        .replacements()
        .iter()
        .find(|r| r.uid == later.uid && r.name == later.name)
        .cloned()
        .unwrap();
    let later_oak_back = a
        .textures
        .replacements()
        .iter()
        .find(|r| r.uid == later.uid && r.name == "things/plant/tree_oak")
        .cloned()
        .unwrap();
    assert!(!earlier_back.hidden, "the shared copy is put back");
    assert!(
        !later_steel_back.hidden,
        "the later mod's steel is put back"
    );
    assert!(later_oak_back.hidden, "what was already set aside stays so");
}

#[test]
fn installed_mods_replacing_one_packed_name_hide_both_and_keep_the_loser_honest() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.7.5005 rev1082");
    for (folder, shade) in [("a", 30u8), ("b", 210u8)] {
        png(
            &tmp.path()
                .join(format!("Mods/{folder}/Textures/Things/steel.png")),
            shade,
        );
    }
    let game = tmp.path().join("game");
    std::fs::create_dir_all(&game).unwrap();
    let packed_steel = packed_square(16, [120, 130, 140, 255]);
    pack(
        &game.join("Assets.zip"),
        &[("Resources/Textures/Things/steel.psd.dds", &packed_steel)],
    );
    a.game.as_mut().unwrap().game_dir = Some(game);
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    let steel: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.name == "things/steel")
        .cloned()
        .collect();
    assert_eq!(steel.len(), 2);
    let (earlier, later) = (steel[0].clone(), steel[1].clone());
    let earlier_file = earlier.file.clone();
    let later_file = later.file.clone();
    assert!(earlier_file.is_file() && later_file.is_file());
    assert!(a.textures.replacement_used(&later));
    assert_eq!(
        a.textures.loses_to(&earlier).map(|w| w.uid),
        Some(later.uid)
    );

    let pick = |a: &mut App, repl: &Replaced| {
        on(
            a,
            Action::TexturesReplacePick {
                texture: repl.name.clone(),
                name: Some(format!("#{}", repl.uid)),
            },
        );
    };
    pick(&mut a, &earlier);
    let hidden_file = tmp.path().join("data/RimHub/hidden.json");
    let err = a
        .apply(&Action::TexturesKeep {
            from: Keep::Later,
            all: false,
        })
        .unwrap_err();
    assert!(err.contains("loads later"), "{err}");
    assert!(
        earlier_file.is_file() && later_file.is_file() && !hidden_file.exists(),
        "the losing mod's action changes nothing"
    );

    pick(&mut a, &earlier);
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    assert!(!earlier_file.exists() && !later_file.exists());
    assert!(set_aside_name(&earlier_file).is_file());
    assert!(set_aside_name(&later_file).is_file());
    assert!(hidden_file.is_file());
    let record = Hidden::read(&hidden_file);
    assert_eq!(
        record.in_mod(&tmp.path().join("Mods/a")),
        [earlier_file.as_path()]
    );
    assert_eq!(
        record.in_mod(&tmp.path().join("Mods/b")),
        [later_file.as_path()]
    );
    let steel_now: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.name == "things/steel")
        .cloned()
        .collect();
    assert!(steel_now.iter().all(|r| a.textures.game_used(r)));

    let entry = a.history.kept.journal.last().unwrap().clone();
    assert_eq!(entry.kind, JOURNAL);
    on(&mut a, Action::HistoryTakeBack { id: entry.id });
    assert!(
        earlier_file.is_file() && later_file.is_file(),
        "one undo puts both mods' files back"
    );
    assert!(!set_aside_name(&earlier_file).exists());
    assert!(!set_aside_name(&later_file).exists());
    let record = Hidden::read(&hidden_file);
    assert!(record.in_mod(&tmp.path().join("Mods/a")).is_empty());
    assert!(record.in_mod(&tmp.path().join("Mods/b")).is_empty());
}

#[test]
fn the_lazy_unpack_writes_the_game_picture_only_to_the_cache_and_measures_opacity() {
    let tmp = tempfile::tempdir().unwrap();
    let game = tmp.path().join("game");
    std::fs::create_dir_all(&game).unwrap();
    let packed_wall = packed_square(16, [100, 120, 140, 255]);
    pack(
        &game.join("Assets.zip"),
        &[("Resources/Textures/Things/Wall.psd.dds", &packed_wall)],
    );
    let mod_file = tmp.path().join("Mods/a/Textures/Things/Wall.png");
    std::fs::create_dir_all(mod_file.parent().unwrap()).unwrap();
    RgbaImage::from_pixel(16, 16, image::Rgba([200, 90, 40, 60]))
        .save(&mod_file)
        .unwrap();
    let files = Files {
        own: tmp.path().join("data/RimHub"),
        theirs: tmp.path().join("data/RimStack"),
    };
    let packed = gametextures::packed(&game)
        .get("things/wall")
        .cloned()
        .unwrap();
    let repl = Replaced {
        uid: 1,
        name: "things/wall".into(),
        file: mod_file.clone(),
        hidden: false,
        bytes: std::fs::metadata(&mod_file).unwrap().len(),
        size: Some((16, 16)),
        packed: Some(packed),
        game_bytes: packed_wall.len() as u64,
        game_size: None,
    };
    let prepared = prepare_replacement(&files, &repl).unwrap();
    let cache = files.own.join("cache");
    let game_file = prepared.game_file.clone().unwrap();
    assert!(game_file.starts_with(&cache), "{}", game_file.display());
    assert!(game_file.is_file());
    assert!(
        game_file
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("game-texture-")
    );
    let entries: Vec<String> = std::fs::read_dir(&game)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        entries,
        ["Assets.zip"],
        "nothing is written to the game folder"
    );
    let game_opacity = prepared.game_opacity.clone().unwrap();
    assert_eq!(game_opacity.peak, 100);
    assert!(game_opacity.raised.is_none());
    let mod_opacity = prepared.mod_opacity.clone().unwrap();
    assert!(
        (20..=26).contains(&mod_opacity.peak),
        "opacity measured: {mod_opacity:?}"
    );
    let raised = mod_opacity.raised.clone().unwrap();
    assert!(raised.starts_with(&cache) && raised.is_file());

    // The raised copy is keyed by the mod's own path, not its set-aside name.
    let aside = set_aside_name(&mod_file);
    std::fs::rename(&mod_file, &aside).unwrap();
    let mut hidden = repl;
    hidden.hidden = true;
    let again = prepare_replacement(&files, &hidden).unwrap();
    assert_eq!(again.mod_opacity.unwrap().raised, Some(raised));
    assert!(aside.is_file(), "measuring leaves the set-aside file alone");
}

#[test]
fn the_made_up_replacement_flow_leaves_the_disk_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = made_up();
    a.mods.set_game("1.7");
    a.textures.files = Some(Files {
        own: tmp.path().join("data/RimHub"),
        theirs: tmp.path().join("data/RimStack"),
    });
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    let repl = a.textures.picked_replacement().unwrap().clone();
    assert!(a.textures.prepared_for(&repl).is_some());
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Earlier,
            all: false,
        },
    );
    on(&mut a, Action::TexturesBoost { on: true });
    on(
        &mut a,
        Action::TexturesKeep {
            from: Keep::Later,
            all: false,
        },
    );
    let entry = a.history.kept.journal.last().unwrap().clone();
    on(&mut a, Action::HistoryTakeBack { id: entry.id });
    assert!(
        !tmp.path().join("data").exists(),
        "made-up replacements never write a cache or record"
    );
}

#[test]
fn a_panicked_preparation_stops_the_spinner_with_a_plain_message() {
    let mut a = made_up();
    on(&mut a, Action::TexturesRead);
    let (tx, rx) = channel::<Result<Prepared, String>>();
    drop(tx);
    a.textures.preparing = Some(("key".into(), rx));
    assert!(poll(&mut a));
    assert!(a.textures.preparing.is_none(), "the spinner stops");
    match a.textures.prepared.as_ref() {
        Some((key, Err(why))) => {
            assert_eq!(key, "key");
            assert!(why.contains("stopped loading"), "{why}");
        }
        other => panic!("expected a plain error, got {other:?}"),
    }
}

#[test]
fn the_difference_reuses_the_prepared_game_picture() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.7.5005 rev1082");
    let game = tmp.path().join("game");
    let wall = tmp.path().join("Mods/a/Textures/Things/Wall.png");
    solid_png(&wall, [200, 90, 40, 255]);
    let packed_wall = packed_square(16, [196, 90, 40, 255]);
    std::fs::create_dir_all(&game).unwrap();
    pack(
        &game.join("Assets.zip"),
        &[("Resources/Textures/Things/Wall.psd.dds", &packed_wall)],
    );
    a.game.as_mut().unwrap().game_dir = Some(game.clone());
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    let repl = a.textures.picked_replacement().unwrap().clone();
    assert!(
        a.textures
            .prepared_for(&repl)
            .and_then(|p| p.game_file.as_ref())
            .is_some_and(|p| p.is_file()),
        "the game picture was unpacked"
    );
    std::fs::remove_file(game.join("Assets.zip")).unwrap();
    on(
        &mut a,
        Action::TexturesLook {
            look: Look::Difference,
        },
    );
    match a.textures.difference.as_ref().unwrap().1.as_ref() {
        Ok(diff) => assert_eq!(diff.differing, 0),
        Err(why) => panic!("the cached game picture wasn't reused: {why}"),
    }
}

#[test]
fn the_texture_cache_is_pruned_oldest_first_and_leaves_other_files() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let total = CACHE_FILES + 7;
    for i in 0..total {
        let path = cache.join(format!("game-texture-{i:016x}.png"));
        std::fs::write(&path, b"x").unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(base + std::time::Duration::from_secs(i as u64))
            .unwrap();
    }
    let raised = cache.join(format!("raised-texture-{:016x}.png", 1));
    std::fs::write(&raised, b"x").unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&raised)
        .unwrap();
    file.set_modified(base + std::time::Duration::from_secs(total as u64))
        .unwrap();
    let other = cache.join("notes.txt");
    std::fs::write(&other, b"keep").unwrap();
    let oldest = cache.join(format!("game-texture-{:016x}.png", 0));
    prune_cache(&cache, &[oldest.as_path()]);
    let left = |n: usize| cache.join(format!("game-texture-{n:016x}.png")).is_file();
    assert!(left(0), "the file just written is kept");
    assert!(!left(1) && !left(8), "the oldest ones go first");
    assert!(left(9), "the newer ones stay");
    assert!(raised.is_file() && other.is_file());
    let cached = std::fs::read_dir(&cache)
        .unwrap()
        .filter(|e| {
            let name = e.as_ref().unwrap().file_name();
            let name = name.to_string_lossy();
            name.starts_with("game-texture-") || name.starts_with("raised-texture-")
        })
        .count();
    assert_eq!(cached, CACHE_FILES);
}

#[test]
fn selecting_a_texture_always_goes_to_conflicts() {
    let mut a = made_up();
    on(&mut a, Action::TexturesRead);
    let name = a.textures.pairs()[0].textures[0].file().to_string();
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    let said = on(&mut a, Action::TexturesSelect { texture: name });
    assert_eq!(a.textures.part, Part::Conflicts);
    assert!(said.contains("is used"), "{said}");
}

#[test]
fn keep_the_mod_s_never_undoes_an_earlier_mod_kept_in_conflicts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = installed(tmp.path(), "1.7.5005 rev1082");
    for (folder, shade) in [("a", 30u8), ("b", 210u8)] {
        png(
            &tmp.path()
                .join(format!("Mods/{folder}/Textures/Things/steel.png")),
            shade,
        );
    }
    // Conflicts kept the earlier mod: the later one's copy is set aside.
    let later_file = tmp.path().join("Mods/b/Textures/Things/steel.png");
    std::fs::rename(&later_file, set_aside_name(&later_file)).unwrap();
    let game = tmp.path().join("game");
    std::fs::create_dir_all(&game).unwrap();
    let packed_steel = packed_square(16, [120, 130, 140, 255]);
    pack(
        &game.join("Assets.zip"),
        &[("Resources/Textures/Things/steel.psd.dds", &packed_steel)],
    );
    a.game.as_mut().unwrap().game_dir = Some(game);
    on(
        &mut a,
        Action::TexturesPart {
            part: Part::Replaces,
        },
    );
    let steel: Vec<Replaced> = a
        .textures
        .replacements()
        .iter()
        .filter(|r| r.name == "things/steel")
        .cloned()
        .collect();
    assert_eq!(steel.len(), 2);
    let (earlier, later) = (steel[0].clone(), steel[1].clone());
    assert!(later.hidden && a.textures.replacement_used(&earlier));

    on(
        &mut a,
        Action::TexturesReplacePick {
            texture: later.name.clone(),
            name: Some(format!("#{}", later.uid)),
        },
    );
    for all in [false, true] {
        let err = a
            .apply(&Action::TexturesKeep {
                from: Keep::Later,
                all,
            })
            .unwrap_err();
        assert!(err.contains("kept in Conflicts"), "{err}");
        assert!(!later_file.exists() && set_aside_name(&later_file).is_file());
    }
}
