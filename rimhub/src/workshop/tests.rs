//! The Workshop browser through `App::apply`, on made-up items: no network, no disk.

use super::*;
use crate::app::{Action, App};
use crate::downloads::{Kind, State};

fn app() -> App {
    let mut s = App::demo();
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    s
}

fn ids(s: &App) -> Vec<String> {
    s.workshop.rows.iter().map(|r| r.id.clone()).collect()
}

const EXTRAS: &str = "3100000002";
const BETTER: &str = "3100000001";

#[test]
fn watched_updates_advance_once_and_ignore_removed_watches() {
    let mut s = app();
    let toggle = |id: &str| Action::WorkshopWatch {
        id: Some(id.into()),
    };
    s.apply(&toggle(EXTRAS)).unwrap();
    s.apply(&toggle(BETTER)).unwrap();
    let before = s.settings.prefs.workshop_watched.clone();
    let steam = |id: &str, updated| rimstack_core::rimworld::workshop::Details {
        id: id.into(),
        updated,
        title: "Storage Extras".into(),
        ..Default::default()
    };
    s.apply(&toggle(BETTER)).unwrap();
    land(
        &mut s,
        Msg::Watched {
            before,
            answer: Ok(vec![steam(EXTRAS, 10), steam(BETTER, 10)]),
        },
    );
    assert_eq!(
        s.settings.prefs.workshop_watched,
        [(EXTRAS.into(), 10)].into()
    );
    let before = s.settings.prefs.workshop_watched.clone();
    for notice in ["Storage Extras was updated on the Workshop", "Unchanged"] {
        s.notice = "Unchanged".into();
        land(
            &mut s,
            Msg::Watched {
                before: before.clone(),
                answer: Ok(vec![steam(EXTRAS, 11)]),
            },
        );
        assert_eq!(s.notice, notice);
    }
}

#[test]
fn showing_the_screen_lists_the_made_up_items_newest_first() {
    let s = app();
    assert_eq!(s.workshop.origin(), Origin::MadeUp);
    assert_eq!(s.workshop.rows.len(), 7);
    assert_eq!(s.workshop.total, 7);
    assert_eq!(s.workshop.sort_id(), "recent");
    assert!(!s.workshop.searching && s.workshop.problem.is_none());
    // Every card gets a made-up picture, with no file and no network.
    assert_eq!(s.workshop.pictures.len(), 7);
    let types: Vec<(String, Option<usize>)> = s
        .workshop
        .sidebar
        .types
        .iter()
        .map(|f| (f.id.clone(), f.count))
        .collect();
    assert_eq!(types[0], ("Mod".to_string(), Some(5)));
}

#[test]
fn words_filters_and_sorts_narrow_and_order_the_results() {
    let mut s = app();
    s.apply(&Action::WorkshopSearch {
        text: Some("storage".into()),
    })
    .unwrap();
    assert_eq!(s.workshop.rows.len(), 2);
    assert_eq!(
        s.workshop.sort_id(),
        "relevance",
        "words sort by best match"
    );
    s.apply(&Action::WorkshopSearch {
        text: Some(String::new()),
    })
    .unwrap();
    s.apply(&Action::WorkshopTag {
        tag: "1.5".into(),
        include: true,
    })
    .unwrap();
    assert_eq!(s.workshop.rows.len(), 3);
    assert_eq!(s.workshop.sidebar.chips[0].id, "tag:1.5");
    s.apply(&Action::WorkshopTag {
        tag: "Mod".into(),
        include: false,
    })
    .unwrap();
    assert!(s.workshop.rows.is_empty());
    s.apply(&Action::WorkshopClear {
        chip: Some("tag:Mod".into()),
    })
    .unwrap();
    assert_eq!(s.workshop.rows.len(), 3);
    s.apply(&Action::WorkshopClear { chip: None }).unwrap();
    assert!(s.apply(&Action::WorkshopClear { chip: None }).is_err());
    s.apply(&Action::WorkshopSwitch {
        switch: Switch::HideUnowned,
        on: Some(true),
    })
    .unwrap();
    assert!(
        !ids(&s).contains(&"3100000004".to_string()),
        "needs an unowned expansion"
    );
    s.apply(&Action::WorkshopClear { chip: None }).unwrap();
    let newest = ids(&s);
    s.apply(&Action::WorkshopSort {
        sort: "subscribed".into(),
    })
    .unwrap();
    assert_ne!(ids(&s), newest);
    assert!(
        s.apply(&Action::WorkshopSort {
            sort: "trending1".into()
        })
        .is_err(),
        "only Steam trends"
    );
    assert!(
        s.apply(&Action::WorkshopSwitch {
            switch: Switch::Collections,
            on: Some(true)
        })
        .is_err()
    );
}

#[test]
fn results_come_a_page_at_a_time() {
    let mut s = App::demo();
    s.workshop.page = 3;
    s.apply(&Action::WorkshopSearch {
        text: Some(String::new()),
    })
    .unwrap();
    assert_eq!((s.workshop.rows.len(), s.workshop.more), (3, true));
    s.workshop.searching = true;
    assert!(s.apply(&Action::WorkshopMore).is_err());
    s.workshop.searching = false;
    s.apply(&Action::WorkshopMore).unwrap();
    s.apply(&Action::WorkshopMore).unwrap();
    assert_eq!((s.workshop.rows.len(), s.workshop.more), (7, false));
    assert!(s.apply(&Action::WorkshopMore).is_err());
}

#[test]
fn a_failed_next_page_keeps_the_results_and_can_be_retried() {
    let mut s = app();
    s.workshop.page = 3;
    s.apply(&Action::WorkshopSearch { text: None }).unwrap();
    let first = ids(&s);
    let generation = s.workshop.generation;
    land(
        &mut s,
        Msg::Found {
            generation,
            append: true,
            reached: 6,
            answer: Err("Fixture request failed".into()),
        },
    );
    assert_eq!(ids(&s), first);
    assert_eq!(s.workshop.reached, 3);
    assert!(s.workshop.can_load_more() && s.workshop.page_problem.is_some());
    s.apply(&Action::WorkshopMore).unwrap();
    assert_eq!(s.workshop.rows.len(), 6);
    assert!(s.workshop.page_problem.is_none());
}

#[test]
fn hide_installed_filters_loaded_rows_without_searching_again() {
    let mut s = keyed();
    let sort = s.workshop.sort_id();
    let before = ids(&s);
    let toggle = Action::WorkshopSwitch {
        switch: Switch::HideInstalled,
        on: None,
    };
    assert!(visible_rows(&s).any(|(_, row)| installed(&s, &row.id)));
    s.apply(&toggle).unwrap();
    assert!(s.settings.prefs.workshop_hide_installed);
    assert!(!visible_rows(&s).any(|(_, row)| installed(&s, &row.id)));
    assert_eq!(s.workshop.sort_id(), sort);
    assert_eq!(ids(&s), before);
    s.apply(&toggle).unwrap();
    assert_eq!(visible_rows(&s).count(), before.len());
}

#[test]
fn the_description_expands_collapses_and_resets_for_the_next_item() {
    let mut s = keyed();
    let select = |id: &str| Action::WorkshopSelect {
        id: Some(id.into()),
    };
    s.apply(&select(EXTRAS)).unwrap();
    let shown = s.workshop.shown.as_ref().unwrap();
    assert!(
        shown
            .description_text
            .contains("• Group supplies by purpose.")
    );
    assert!(shown.description_preview().is_some());
    let toggle = Action::WorkshopDescription { expanded: None };
    s.apply(&toggle).unwrap();
    assert!(s.workshop.description_expanded);
    s.apply(&toggle).unwrap();
    assert!(!s.workshop.description_expanded);
    s.apply(&Action::WorkshopDescription {
        expanded: Some(true),
    })
    .unwrap();
    s.apply(&select(BETTER)).unwrap();
    assert!(!s.workshop.description_expanded);
    assert!(s.apply(&toggle).is_err());
}

#[test]
fn changing_sort_starts_from_the_first_page() {
    let mut s = keyed();
    assert_eq!(s.workshop.sort_id(), "trending7");
    s.workshop.page = 2;
    s.apply(&Action::WorkshopSearch { text: None }).unwrap();
    s.apply(&Action::WorkshopMore).unwrap();
    assert_eq!(s.workshop.reached, 4);
    s.apply(&Action::WorkshopSort {
        sort: "popular-all".into(),
    })
    .unwrap();
    assert_eq!(s.workshop.sort_id(), "popular-all");
    assert_eq!(s.workshop.reached, 2);
    assert_eq!(s.workshop.rows.len(), 2);
}

#[test]
fn an_opened_item_shows_what_it_requires_and_its_related_lists() {
    let mut s = app();
    s.apply(&Action::WorkshopSelect {
        id: Some(EXTRAS.into()),
    })
    .unwrap();
    let shown = s.workshop.shown.clone().expect("opened");
    assert_eq!(shown.title, "Fixture Storage Extras");
    assert!(shown.loaded && !shown.stats.is_empty());
    assert_eq!(shown.requires.len(), 2);
    assert!(
        shown.unknown_said().is_some(),
        "one requirement isn't known"
    );
    assert!(s.workshop.hero.is_some());
    s.apply(&Action::WorkshopRelated {
        which: Related::Requires,
        id: None,
    })
    .unwrap();
    assert_eq!(s.workshop.rows.len(), 2);
    assert!(s.workshop.related.is_some() && !s.workshop.more);
    s.apply(&Action::WorkshopBack).unwrap();
    assert_eq!(s.workshop.rows.len(), 7);
    assert!(s.apply(&Action::WorkshopBack).is_err());
    s.apply(&Action::WorkshopOpenPage {
        id: None,
        change_notes: true,
    })
    .unwrap();
    assert!(
        matches!(s.opening.last(), Some(crate::info::Opening::Page(p)) if p.contains("changelog"))
    );
    s.apply(&Action::WorkshopSelect { id: None }).unwrap();
    assert!(s.workshop.shown.is_none());
    assert!(
        s.apply(&Action::WorkshopAdd {
            id: None,
            with_requirements: false
        })
        .is_err()
    );
}

#[test]
fn adding_queues_on_downloads_with_what_isnt_installed() {
    let mut s = app();
    s.apply(&Action::WorkshopAdd {
        id: Some(EXTRAS.into()),
        with_requirements: true,
    })
    .unwrap();
    let queued: Vec<&str> = s
        .downloads
        .entries
        .iter()
        .map(|e| e.source.as_str())
        .collect();
    // Harmony is installed; the unknown requirement isn't added.
    assert_eq!(queued, [EXTRAS, BETTER]);
    assert!(
        s.downloads
            .entries
            .iter()
            .all(|e| e.kind == Kind::Item && e.state == State::Queued)
    );
    assert_eq!(standing(&s, EXTRAS), Standing::Queued);
    assert_eq!(standing(&s, HARMONY_ID), Standing::Installed);
    assert!(s.notice.contains("isn't in the database"), "{}", s.notice);
    assert!(
        s.apply(&Action::WorkshopAdd {
            id: Some(BETTER.into()),
            with_requirements: false
        })
        .is_err(),
        "queued already"
    );
    assert!(
        s.apply(&Action::WorkshopAdd {
            id: Some(HARMONY_ID.into()),
            with_requirements: false
        })
        .is_err(),
        "installed"
    );
    // Downloads runs them as it runs a paste.
    s.apply(&Action::DownloadsStart).unwrap();
    assert_eq!(standing(&s, EXTRAS), Standing::Installed);
}

const HARMONY_ID: &str = "2009463077";

#[test]
fn a_made_up_key_searches_made_up_steam_and_is_never_shown() {
    let mut s = app();
    let secret = "SECRETKEY123";
    s.apply(&Action::WorkshopKeyKeep {
        key: Some(Secret(secret.into())),
    })
    .unwrap();
    assert_eq!(s.workshop.origin(), Origin::Steam);
    assert!(
        !s.settings.prefs.steam_key_kept,
        "a made-up key (in-memory store) never reaches the real settings"
    );
    let offered: Vec<&str> = s.workshop.sort_offers().iter().map(|o| o.id).collect();
    assert!(offered.contains(&"trending7"));
    s.apply(&Action::WorkshopSort {
        sort: "trending7".into(),
    })
    .unwrap();
    s.apply(&Action::WorkshopSwitch {
        switch: Switch::Collections,
        on: Some(true),
    })
    .unwrap();
    assert_eq!(ids(&s), [rimstack_core::sources::browse::COLLECTION]);
    s.apply(&Action::WorkshopSwitch {
        switch: Switch::Collections,
        on: Some(false),
    })
    .unwrap();
    assert!(!s.workshop.stars.is_empty(), "Steam's votes give stars");
    let action = Action::WorkshopKeyKeep {
        key: Some(Secret(secret.into())),
    };
    let described = serde_json::to_string(&describe(&s)).unwrap();
    for shown in [format!("{action:?}"), described, s.notice.clone()] {
        assert!(!shown.contains(secret), "{shown}");
    }
    s.apply(&Action::WorkshopKeyForget).unwrap();
    assert_eq!(s.workshop.origin(), Origin::MadeUp);
    assert!(!s.settings.prefs.steam_key_kept);
    assert!(s.apply(&Action::WorkshopKeyForget).is_err());
    assert!(
        s.apply(&Action::WorkshopKeyKeep {
            key: Some(Secret("  ".into()))
        })
        .is_err()
    );
}

#[test]
fn headless_on_a_game_never_searches() {
    let mut s = App::demo();
    s.workshop = Workshop::new(Mode::Off("only in the window".into()));
    let said = s.apply(&Action::WorkshopSearch {
        text: Some("x".into()),
    });
    assert_eq!(said, Err("only in the window".into()));
    assert!(s.apply(&Action::WorkshopDatabaseDownload).is_err());
    assert_eq!(s.workshop.origin(), Origin::Off);
}

#[test]
fn a_key_rimstack_kept_is_used_and_kept_as_rimhubs_once() {
    // A stand-in store: RimStack's entry holds a key, RimHub's none. Nothing reaches Steam,
    // since nothing is searched.
    let dir = tempfile::tempdir().unwrap();
    let secret = "RIMSTACKSECRET42";
    let vault = Arc::new(Memory::with_rimstacks(secret));
    let mut s = App::demo();
    s.workshop = Workshop::new(Mode::Window {
        own: Some(dir.path().join("own")),
        rimstack: Some(dir.path().join("theirs")),
    })
    .with_vault(vault.clone());
    s.workshop.rimstacks_key = true;
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    assert!(s.workshop.key.in_use, "{:?}", s.workshop.key);
    assert_eq!(s.workshop.origin(), Origin::Steam);
    assert!(s.settings.prefs.steam_key_kept);
    assert!(s.settings.prefs.rimstack_key_checked);
    assert_eq!(vault.get(), Ok(Some(secret.into())), "kept as RimHub's own");
    assert_eq!(
        vault.rimstacks(),
        Ok(Some(secret.into())),
        "RimStack's untouched"
    );
    let described = serde_json::to_string(&describe(&s)).unwrap();
    for shown in [described, s.notice.clone()] {
        assert!(!shown.contains(secret), "{shown}");
    }
    // Forgotten in RimHub, it stays forgotten: RimStack's isn't read again.
    s.apply(&Action::WorkshopKeyForget).unwrap();
    s.apply(&Action::Screen {
        screen: Screen::Mods,
    })
    .unwrap();
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    assert!(!s.workshop.key.in_use);
    assert_eq!(vault.get(), Ok(None));
}

#[test]
fn rimstacks_key_is_not_asked_for_when_rimhub_keeps_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::with_rimstacks("THEIRS"));
    vault.set("OURS").unwrap();
    let mut s = App::demo();
    s.settings.prefs.steam_key_kept = true;
    s.workshop = Workshop::new(Mode::Window {
        own: Some(dir.path().join("own")),
        rimstack: None,
    })
    .with_vault(vault.clone());
    s.workshop.rimstacks_key = true;
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    assert!(s.workshop.key.in_use);
    assert!(!s.settings.prefs.rimstack_key_checked, "never needed");
    assert_eq!(vault.get(), Ok(Some("OURS".into())));
}

#[test]
fn a_window_without_the_database_or_a_key_asks_for_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = App::demo();
    s.workshop = Workshop::new(Mode::Window {
        own: Some(dir.path().join("own")),
        rimstack: Some(dir.path().join("theirs")),
    });
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    assert_eq!(s.workshop.reading, Reading::Missing);
    assert_eq!(s.workshop.origin(), Origin::Nothing);
    let why = s.apply(&Action::WorkshopSearch { text: None }).unwrap_err();
    assert!(why.contains("Download the Workshop database"), "{why}");
}

#[test]
fn the_database_is_read_from_rimstacks_folder_when_rimhub_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let theirs = dir.path().join("theirs");
    std::fs::create_dir_all(&theirs).unwrap();
    let entry = |id: &str, title: &str| workshopindex::Entry {
        id: id.into(),
        title: title.into(),
        author: Some("Ann".into()),
        package_id: None,
        tags: vec!["Mod".into(), "1.6".into()],
        requires: Vec::new(),
        dlc: Vec::new(),
    };
    Index::new(vec![
        entry("1000001", "Quiet Orchards"),
        entry("1000002", "Glassworks"),
    ])
    .store(&workshopindex::file_in(&theirs))
    .unwrap();
    let mut s = App::demo();
    s.workshop = Workshop::new(Mode::Window {
        own: Some(dir.path().join("own")),
        rimstack: Some(theirs),
    });
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    assert_eq!(s.workshop.origin(), Origin::Database);
    assert!(s.workshop.database.as_ref().unwrap().from_rimstack);
    assert!(s.workshop.searched);
    assert_eq!(ids(&s).len(), 2);
    let generation = s.workshop.generation;
    wanted(&mut s);
    assert_eq!(s.workshop.generation, generation);
    s.apply(&Action::WorkshopSearch {
        text: Some("glass".into()),
    })
    .unwrap();
    assert_eq!(ids(&s), ["1000002"]);
}

/// Keeps a made-up key: Steam's made-up source, in memory. Never a real key.
fn keyed() -> App {
    let mut s = app();
    s.apply(&Action::WorkshopKeyKeep {
        key: Some(Secret("made-up".into())),
    })
    .unwrap();
    assert_eq!(s.workshop.origin(), Origin::Steam);
    s
}

#[test]
fn every_steam_sort_is_offered_for_items_and_collections() {
    let mut s = keyed();
    let all = [
        "trending1",
        "trending7",
        "trending30",
        "trending90",
        "trending180",
        "trending365",
        "popular-all",
        "subscribed",
        "recent",
        "updated",
    ];
    for collections in [false, true] {
        s.apply(&Action::WorkshopSwitch {
            switch: Switch::Collections,
            on: Some(collections),
        })
        .unwrap();
        let offered: Vec<&str> = s.workshop.sort_offers().iter().map(|o| o.id).collect();
        assert_eq!(offered, all, "collections: {collections}");
        for sort in all {
            s.apply(&Action::WorkshopSort { sort: sort.into() })
                .unwrap();
            assert_eq!(s.workshop.sort_id(), sort);
        }
    }
    // Best match applies to text searches, which can also sort by all-time popularity.
    let label = |s: &App| {
        s.workshop
            .sort_offers()
            .into_iter()
            .find(|o| o.id == "relevance")
            .map(|o| o.label)
    };
    assert_eq!(label(&s), None);
    s.apply(&Action::WorkshopSearch {
        text: Some("fixture".into()),
    })
    .unwrap();
    assert_eq!(label(&s), Some("Best match"));
}

#[test]
fn a_sort_the_database_cant_do_falls_back_as_in_rimstack() {
    let mut s = app();
    // The made-up database offers no trending; asking for it says so and changes nothing.
    let before = s.workshop.sort_id();
    assert!(
        s.apply(&Action::WorkshopSort {
            sort: "trending1".into()
        })
        .is_err()
    );
    assert_eq!(s.workshop.sort_id(), before);
    // A key's sort that the database can't do falls back once the key is forgotten.
    let mut s = keyed();
    s.apply(&Action::WorkshopSort {
        sort: "trending7".into(),
    })
    .unwrap();
    s.apply(&Action::WorkshopKeyForget).unwrap();
    assert_eq!(s.workshop.sort_id(), "recent");
}

#[test]
fn a_collection_without_a_picture_says_so_rather_than_loading() {
    let mut s = keyed();
    s.apply(&Action::WorkshopSwitch {
        switch: Switch::Collections,
        on: Some(true),
    })
    .unwrap();
    let collection = rimstack_core::sources::browse::COLLECTION;
    assert!(s.workshop.picture(collection).is_none());
    assert!(s.workshop.picture_missing(collection));
    // Back to items: they have pictures, and nothing is missing.
    s.apply(&Action::WorkshopSwitch {
        switch: Switch::Collections,
        on: Some(false),
    })
    .unwrap();
    let id = s.workshop.rows[0].id.clone();
    assert!(s.workshop.picture(&id).is_some() && !s.workshop.picture_missing(&id));
}

#[test]
fn a_version_ticked_with_a_key_searches_at_once_and_wakes_the_window() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut s = keyed();
    let woken = Arc::new(AtomicUsize::new(0));
    let seen = woken.clone();
    s.waker = Some(Arc::new(move || {
        seen.fetch_add(1, Ordering::Relaxed);
    }));
    s.apply(&Action::WorkshopTag {
        tag: "1.5".into(),
        include: true,
    })
    .unwrap();
    assert!(s.workshop.searching, "the search starts at the click");
    assert_eq!(s.workshop.asked.picked.include_tags, ["1.5"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.workshop.searching {
        assert!(Instant::now() < deadline, "the search lands");
        if woken.load(Ordering::Relaxed) > 0 {
            s.poll();
        } else {
            std::thread::yield_now();
        }
    }
    assert!(woken.load(Ordering::Relaxed) > 0, "the window was woken");
    assert!(!s.workshop.rows.is_empty());
    for row in &s.workshop.rows {
        assert!(row.versions.iter().any(|v| v == "1.5"), "{row:?}");
        assert_eq!(
            row.version_for(&s.workshop.asked.picked.include_tags),
            Some("1.5")
        );
    }
    assert_eq!(s.workshop.sidebar.chips[0].id, "tag:1.5");
}

#[test]
fn the_key_is_kept_and_forgotten_from_settings_without_leaving_it() {
    let mut s = App::demo();
    s.apply(&Action::SettingsOpen).unwrap();
    assert_eq!(key_status(&s), KeyStatus::None);
    s.workshop.key_input = TextEdit::new("made-up");
    s.apply(&Action::WorkshopKeyKeep { key: None }).unwrap();
    assert_eq!(s.screen, Screen::Settings, "Settings stays showing");
    assert_eq!(key_status(&s), KeyStatus::Configured);
    assert!(key_status(&s).has_key());
    assert!(s.workshop.key_input.text.is_empty(), "the box is emptied");
    // Replacing: another key kept over it.
    s.apply(&Action::WorkshopKeyKeep {
        key: Some(Secret("another".into())),
    })
    .unwrap();
    assert_eq!(key_status(&s), KeyStatus::Configured);
    s.apply(&Action::WorkshopKeyForget).unwrap();
    assert_eq!(s.screen, Screen::Settings);
    assert_eq!(key_status(&s), KeyStatus::None);
}

#[test]
fn a_key_found_in_the_credential_store_says_where_it_came_from() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::with_rimstacks("NOTAREALKEY"));
    let mut s = App::demo();
    s.workshop = Workshop::new(Mode::Window {
        own: Some(dir.path().join("own")),
        rimstack: None,
    })
    .with_vault(vault.clone());
    s.workshop.rimstacks_key = true;
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    assert_eq!(key_status(&s), KeyStatus::Imported);
    let described = serde_json::to_string(&describe(&s)).unwrap();
    assert!(described.contains("\"key_status\":\"imported\""));
    assert!(!described.contains("NOTAREALKEY"));
    // Next run: RimHub's own entry is read, and says so.
    let mut s = App::demo();
    s.settings.prefs.steam_key_kept = true;
    s.workshop = Workshop::new(Mode::Window {
        own: Some(dir.path().join("own")),
        rimstack: None,
    })
    .with_vault(vault);
    assert_eq!(key_status(&s), KeyStatus::Waiting, "kept, not read yet");
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    assert_eq!(key_status(&s), KeyStatus::Stored);
}

#[test]
fn hub_discovery_keeps_workshop_search_and_discards_stale_replies() {
    let mut s = app();
    let before = ids(&s);
    s.apply(&Action::Screen {
        screen: Screen::Hub,
    })
    .unwrap();
    assert!(!s.workshop.discoveries.is_empty());
    let current = s.workshop.discoveries.clone();
    land(&mut s, Msg::Discover(0, Ok(vec![])));
    assert_eq!(s.workshop.discoveries, current);
    assert_eq!(ids(&s), before);
}
