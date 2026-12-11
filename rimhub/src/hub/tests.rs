//! The hub's store and local source, with made-up mods and throwaway folders only.

use std::collections::BTreeMap;

use rimstack_core::rimworld::about::About;

use super::about::{Change, Fingerprint, diff, scan};
use super::store::{self, LIMITS, Limits};
use super::*;
use crate::app::{Action, App};

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;

fn about(id: &str, name: &str) -> About {
    About {
        package_id: id.into(),
        name: Some(name.into()),
        mod_version: Some("1.0".into()),
        supported_versions: vec!["1.5".into()],
        description: Some("First paragraph.\n\nSecond paragraph.".into()),
        ..About::default()
    }
}

fn said(changes: &[Change]) -> Vec<String> {
    changes.iter().map(Change::said).collect()
}

fn fp(about: &About) -> Fingerprint {
    Fingerprint::of("1234", about)
}

#[test]
fn a_changed_about_says_each_difference_as_a_sentence() {
    let old = about("example.tools", "Example Tools");
    let mut new = old.clone();
    new.mod_version = Some("1.1".into());
    new.supported_versions = vec!["1.6".into()];
    new.dependencies.base = vec!["Example.Core".into()];
    new.load_after.base = vec!["example.garden".into()];
    new.incompatible_with.base = vec!["example.clash".into()];
    new.name = Some("Example Toolkit".into());
    new.description = Some("First paragraph.\n\nA new paragraph.".into());
    let all = said(&diff(&fp(&old), &fp(&new), &|id| id.to_string()));
    for sentence in [
        "Renamed from Example Tools",
        "Version 1.0 → 1.1",
        "Now supports 1.6",
        "No longer lists 1.5",
        "Now requires example.core",
        "Now loads after example.garden",
        "Now incompatible with example.clash",
        "Description changed",
    ] {
        assert!(all.iter().any(|s| s == sentence), "{sentence:?} in {all:?}");
    }
    assert!(diff(&fp(&old), &fp(&old), &|id| id.to_string()).is_empty());
}

#[test]
fn a_changed_description_carries_only_the_changed_paragraphs() {
    let old = about("example.tools", "Example Tools");
    let mut new = old.clone();
    new.description = Some("First paragraph.\n\nA new paragraph.".into());
    let before = BTreeMap::from([("example.tools".to_string(), fp(&old))]);
    let (_, items) = scan(&before, &[("1234".into(), &new)], &[], NOW);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title(), "Description changed");
    assert_eq!(items[0].body(), "A new paragraph.");
    assert_eq!(
        items[0].acts,
        vec![Act::ShowDetails],
        "nothing to sort differently"
    );
    assert_eq!(items[0].mod_key.as_deref(), Some("example.tools"));

    let mut long = old.clone();
    long.description = Some("x".repeat(5000));
    let (_, items) = scan(&before, &[("1234".into(), &long)], &[], NOW);
    assert!(items[0].body().len() <= about::DESCRIPTION_BYTES + 4);
}

#[test]
fn a_new_dependency_offers_show_in_list_and_a_new_package_id_is_told_from_a_new_mod() {
    let old = about("example.tools", "Example Tools");
    let before = BTreeMap::from([("example.tools".to_string(), fp(&old))]);
    let mut needs = old.clone();
    needs.dependencies.base = vec!["example.core".into()];
    let (_, items) = scan(&before, &[("1234".into(), &needs)], &[], NOW);
    assert_eq!(items[0].acts, vec![Act::ShowInList, Act::ShowDetails]);

    let moved = about("example.tools2", "Example Tools");
    let (fresh, items) = scan(&before, &[("1234".into(), &moved)], &[], NOW);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title(), "New package id (was example.tools)");
    assert!(fresh.contains_key("example.tools2"));

    // Another folder is a mod added, which says nothing.
    let (_, items) = scan(&before, &[("5678".into(), &moved)], &[], NOW);
    assert!(items.is_empty());
}

#[test]
fn the_first_scan_makes_no_items_and_a_repeat_makes_none() {
    let a = about("example.tools", "Example Tools");
    let mods = [("1234".to_string(), &a)];
    let (fresh, items) = scan(&BTreeMap::new(), &mods, &[], NOW);
    assert!(items.is_empty());
    assert_eq!(fresh.len(), 1);
    let (_, items) = scan(&fresh, &mods, &[], NOW);
    assert!(items.is_empty());
}

#[test]
fn a_scan_in_the_hub_keeps_one_item_per_change_once() {
    let mut hub = Hub::default();
    let old = about("example.tools", "Example Tools");
    hub.scan(&[("1234".into(), &old)], &[], NOW);
    assert!(hub.items.is_empty());
    let mut new = old.clone();
    new.mod_version = Some("2.0".into());
    hub.scan(&[("1234".into(), &new)], &[], NOW);
    hub.scan(&[("1234".into(), &new)], &[], NOW + 5);
    assert_eq!(hub.items.len(), 1);
    assert_eq!(hub.items[0].title(), "Version 1.0 → 2.0");
}

fn item(id: &str, key: &str, age_days: u64, body: usize) -> Item {
    Item {
        id: id.into(),
        source: Source::About,
        mod_key: Some(key.into()),
        time: NOW - age_days * DAY,
        added: NOW - age_days * DAY,
        changes: vec![],
        git: None,
        title: id.into(),
        body: "b".repeat(body),
        link: None,
        state: State::Info,
        acts: vec![],
    }
}

fn read_all(seen_before: u64) -> Seen {
    Seen {
        read_before: seen_before,
        ..Seen::default()
    }
}

#[test]
fn bounds_prune_by_count_bytes_and_age_but_keep_unread() {
    let ids = |items: &[Item]| items.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
    // Everything read.
    let seen = read_all(NOW);

    let mut items: Vec<Item> = (0..10)
        .map(|n| item(&format!("a{n}"), &format!("m{n}"), n, 0))
        .collect();
    let small = Limits { items: 4, ..LIMITS };
    store::bound(&mut items, &seen, NOW, &small);
    assert_eq!(ids(&items), ["a0", "a1", "a2", "a3"], "newest kept");

    let mut items: Vec<Item> = (0..10)
        .map(|n| item(&format!("a{n}"), &format!("m{n}"), n, 100))
        .collect();
    let light = Limits {
        bytes: 450,
        ..LIMITS
    };
    store::bound(&mut items, &seen, NOW, &light);
    assert!(items.len() < 10 && !items.is_empty());
    assert_eq!(items[0].id, "a0");

    let mut items = vec![item("fresh", "m", 1, 0), item("old", "m", 181, 0)];
    store::bound(&mut items, &seen, NOW, &LIMITS);
    assert_eq!(ids(&items), ["fresh"], "older than 180 days goes");

    // The same, with the old one and the surplus unread.
    let unread = Seen {
        unread: ["old".to_string(), "a9".to_string()].into(),
        ..read_all(NOW)
    };
    let mut items = vec![item("fresh", "m", 1, 0), item("old", "m", 181, 0)];
    store::bound(&mut items, &unread, NOW, &LIMITS);
    assert_eq!(ids(&items), ["fresh", "old"], "unread is kept past its age");
    let mut items: Vec<Item> = (0..10)
        .map(|n| item(&format!("a{n}"), &format!("m{n}"), n, 0))
        .collect();
    store::bound(&mut items, &unread, NOW, &small);
    assert!(
        ids(&items).contains(&"a9".to_string()),
        "unread is kept past the count"
    );
    assert_eq!(items.len(), 4);
}

#[test]
fn bounds_cap_a_mods_notes_commits_and_releases() {
    let seen = read_all(NOW);
    let mut items: Vec<Item> = (0..12)
        .map(|n| Item {
            source: Source::Steam,
            ..item(&format!("s{n}"), "m", n, 0)
        })
        .collect();
    store::bound(&mut items, &seen, NOW, &LIMITS);
    assert_eq!(items.len(), LIMITS.notes);
}

#[test]
fn read_state_and_items_round_trip_through_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut hub = Hub::default();
    hub.attach(Some(dir.path().to_path_buf()));
    hub.read(None);
    hub.seen.read_before = NOW - 3 * DAY;
    hub.add_at(vec![item("a", "m", 1, 0), item("b", "n", 5, 0)], NOW, false);
    hub.seen.read.insert("a".into());
    hub.seen.unread.insert("b".into());
    hub.seen.muted.insert("n".into());
    hub.save(true, true, false);
    hub.settle();

    let loaded = store::load(dir.path(), NOW);
    assert_eq!(loaded.items.len(), 2);
    assert_eq!(loaded.seen.read_before, NOW - 3 * DAY);
    assert!(loaded.seen.read.contains("a") && loaded.seen.unread.contains("b"));
    assert!(loaded.seen.muted.contains("n"));
    // Ids of items no longer kept are pruned from the sets.
    let mut seen = loaded.seen.clone();
    seen.read.insert("gone".into());
    store::prune_seen(&mut seen, &loaded.items, &LIMITS);
    assert!(!seen.read.contains("gone"));
}

#[test]
fn a_corrupt_feed_is_set_aside_and_the_rest_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("feed.json"), "{ not json").unwrap();
    std::fs::write(
        dir.path().join("seen.json"),
        serde_json::to_string(&Seen {
            muted: ["m".to_string()].into(),
            ..Seen::default()
        })
        .unwrap(),
    )
    .unwrap();
    let loaded = store::load(dir.path(), NOW);
    assert!(loaded.items.is_empty());
    assert!(loaded.seen.muted.contains("m"));
    assert!(!dir.path().join("feed.json").exists());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("feed.json.bad")).unwrap(),
        "{ not json"
    );
}

#[test]
fn the_first_open_marks_only_the_last_week_unread() {
    let dir = tempfile::tempdir().unwrap();
    let mut hub = Hub::default();
    hub.attach(Some(dir.path().to_path_buf()));
    hub.read(None);
    let now = crate::launches::now();
    assert!(hub.seen.read_before >= now - 7 * DAY - 5);
    let (recent, old) = (
        Item {
            added: now - DAY,
            ..item("recent", "m", 0, 0)
        },
        Item {
            added: now - 20 * DAY,
            ..item("older", "m", 0, 0)
        },
    );
    assert!(hub.is_unread(&recent) && !hub.is_unread(&old));
}

fn app_with_items() -> (App, String) {
    let mut made = rimstack_core::mods::demo::generate(4);
    for (i, m) in made.iter_mut().enumerate() {
        m.id = format!("Test.Mod{i}");
    }
    let mut a = App::with(crate::model::Mods::new(made, Vec::new()), "test");
    let uid = a.mods.list(crate::model::Side::Active)[0];
    let key = rimstack_core::rimworld::id::fold(&a.mods.get(uid).unwrap().id);
    assert!(!key.is_empty());
    let mine = |id: &str, age: u64| Item {
        mod_key: Some(key.clone()),
        ..item(id, "x", age, 0)
    };
    a.hub.seen.read_before = NOW - 10 * DAY;
    a.hub.items = vec![
        mine("mine1", 1),
        mine("mine2", 2),
        item("other", "test.mod1", 3, 0),
    ];
    (a, key)
}

#[test]
fn read_and_read_all_change_the_unread_count_through_actions() {
    let (mut a, _) = app_with_items();
    assert_eq!(a.hub.unread(), 3);
    a.apply(&Action::HubRead {
        id: "mine1".into(),
        read: true,
    })
    .unwrap();
    assert_eq!(a.hub.unread(), 2);
    a.apply(&Action::HubRead {
        id: "mine1".into(),
        read: false,
    })
    .unwrap();
    assert_eq!(a.hub.unread(), 3);
    assert!(
        a.apply(&Action::HubRead {
            id: "nope".into(),
            read: true
        })
        .is_err()
    );

    a.apply(&Action::HubReadAll).unwrap();
    assert_eq!(a.hub.unread(), 0);
    assert_eq!(a.hub.seen.read_before, NOW - DAY);
    // An item marked unread after that is unread again, and read-all takes it back.
    a.apply(&Action::HubRead {
        id: "other".into(),
        read: false,
    })
    .unwrap();
    assert_eq!(a.hub.unread(), 1);
    a.apply(&Action::HubReadAll).unwrap();
    assert_eq!(a.hub.unread(), 0);
}

#[test]
fn muting_hides_a_mods_items_and_unmuting_brings_back_their_state() {
    let (mut a, _) = app_with_items();
    let name = a
        .mods
        .get(a.mods.list(crate::model::Side::Active)[0])
        .unwrap()
        .name
        .clone();
    a.apply(&Action::HubRead {
        id: "mine2".into(),
        read: true,
    })
    .unwrap();
    assert_eq!((a.hub.shown().count(), a.hub.unread()), (3, 2));
    a.apply(&Action::HubMute {
        name: name.clone(),
        muted: true,
    })
    .unwrap();
    assert_eq!((a.hub.shown().count(), a.hub.unread()), (1, 1));
    // Read-all while muted leaves the muted mod's unread item unread.
    a.apply(&Action::HubReadAll).unwrap();
    assert_eq!(a.hub.unread(), 0);
    a.apply(&Action::HubMute { name, muted: false }).unwrap();
    assert_eq!((a.hub.shown().count(), a.hub.unread()), (3, 1));
    assert!(
        a.apply(&Action::HubMute {
            name: "No Such Mod".into(),
            muted: true
        })
        .is_err()
    );
}

#[test]
fn forget_clears_items_but_not_read_state_or_mutes() {
    let (mut a, key) = app_with_items();
    a.apply(&Action::HubMute {
        name: key.clone(),
        muted: true,
    })
    .unwrap();
    a.apply(&Action::HubRead {
        id: "other".into(),
        read: true,
    })
    .unwrap();
    let before = a.hub.seen.clone();
    a.apply(&Action::HubForget).unwrap();
    assert!(a.hub.items.is_empty());
    assert_eq!(a.hub.seen, before);
}

#[test]
fn made_up_items_are_newest_first_and_the_old_one_is_read_after_a_week() {
    let items = made_up(NOW);
    assert!(items.windows(2).all(|w| w[0].time >= w[1].time));
    let seen = read_all(NOW - 7 * DAY);
    assert_eq!(items.iter().filter(|i| seen.unread_item(i)).count(), 2);
}

#[test]
fn muted_items_are_never_unread_and_never_keep_the_feed_or_the_marks_alive() {
    let mut seen = read_all(NOW - 400 * DAY);
    seen.muted.insert("loud".into());
    let loud = |n: u64| item(&format!("l{n}"), "loud", 200 + n, 0);
    // Old, unread, but muted: dropped by age. An unmuted unread one of the same age stays.
    let mut items = vec![loud(1), item("quiet", "calm", 200, 0)];
    store::bound(&mut items, &seen, NOW, &LIMITS);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "quiet");

    // Marks of muted items go first when the sets are too large; real unread marks stay.
    let mut seen = read_all(NOW);
    seen.muted.insert("loud".into());
    let kept: Vec<Item> = (0..50)
        .map(loud)
        .chain([item("mine", "calm", 1, 0)])
        .collect();
    seen.unread.insert("mine".into());
    seen.unread.extend((0..50).map(|n| format!("l{n}")));
    let tight = Limits {
        seen_bytes: 300,
        ..LIMITS
    };
    store::prune_seen(&mut seen, &kept, &tight);
    assert!(seen.unread.contains("mine"));
    assert!(!seen.unread.contains("l3"));
}

#[test]
fn read_all_leaves_a_muted_mods_items_to_the_watermark_and_honours_a_filter() {
    let mut hub = Hub::default();
    hub.seen.read_before = NOW - 10 * DAY;
    hub.seen.muted.insert("loud".into());
    hub.items = vec![
        item("a", "calm", 1, 0),
        item("b", "other", 2, 0),
        item("c", "loud", 3, 0),
    ];
    // Only mod "calm" is shown: the older unread "b" (not muted) keeps its mark.
    assert_eq!(hub.read_all(&|i| i.mod_key.as_deref() == Some("calm")), 1);
    assert!(hub.seen.unread.contains("b"));
    assert!(
        !hub.seen.unread.contains("c"),
        "muted ones are never marked"
    );
    assert_eq!(hub.unread(), 1);
    assert_eq!(hub.read_all(&|_| true), 1);
    assert_eq!(hub.unread(), 0);
}

#[test]
fn unread_items_still_obey_the_per_mod_caps_and_a_hard_ceiling() {
    let seen = read_all(0);
    let mut items: Vec<Item> = (0..30)
        .map(|n| Item {
            source: Source::Steam,
            ..item(&format!("s{n}"), "m", n, 0)
        })
        .collect();
    store::bound(&mut items, &seen, NOW, &LIMITS);
    assert_eq!(
        items.len(),
        LIMITS.notes,
        "all unread, still capped per mod"
    );

    // Everything unread and from different mods: the ceiling is twice the count.
    let mut items: Vec<Item> = (0..40)
        .map(|n| item(&format!("a{n}"), &format!("m{n}"), n, 0))
        .collect();
    let small = Limits { items: 5, ..LIMITS };
    store::bound(&mut items, &seen, NOW, &small);
    assert_eq!(items.len(), 10);
    assert_eq!(items[0].id, "a0", "the oldest go");
}

#[test]
fn an_unreadable_about_keeps_its_fingerprint_until_it_can_be_read() {
    let old = about("example.tools", "Example Tools");
    let before = BTreeMap::from([("example.tools".to_string(), fp(&old))]);
    let (fresh, items) = scan(&before, &[], &["1234".to_string()], NOW);
    assert!(items.is_empty());
    assert_eq!(fresh, before, "carried over, not lost");
    let mut new = old.clone();
    new.mod_version = Some("1.1".into());
    let (_, items) = scan(&fresh, &[("1234".into(), &new)], &[], NOW);
    assert_eq!(
        items[0].title(),
        "Version 1.0 → 1.1",
        "not a new package id"
    );
    // Gone altogether, it is dropped.
    let (fresh, _) = scan(&before, &[], &[], NOW);
    assert!(fresh.is_empty());
}

#[test]
fn the_same_change_seen_again_is_its_own_item_and_a_rescan_changes_nothing() {
    let a = about("example.tools", "Example Tools");
    let mut b = a.clone();
    b.mod_version = Some("2.0".into());
    let mut hub = Hub::default();
    hub.scan(&[("1234".into(), &a)], &[], NOW);
    for (n, about) in [&b, &a, &b].into_iter().enumerate() {
        hub.scan(&[("1234".into(), about)], &[], NOW + 10 * (n as u64 + 1));
    }
    assert_eq!(hub.items.len(), 3, "A to B, B to A, A to B again");
    // Nothing differs, so nothing is rewritten: equal fingerprints, no description kept.
    let (again, items) = scan(&hub.about, &[("1234".into(), &b)], &[], NOW + 99);
    assert!(items.is_empty());
    assert_eq!(again, hub.about);
}

#[test]
fn unread_goes_by_when_an_item_was_added_and_backfill_arrives_read() {
    let mut hub = Hub::default();
    hub.seen.read_before = NOW - DAY;
    // Dated long ago, fetched just now: new to the player. Dated next year: not unread forever.
    let late = item("late", "m", 400, 0);
    let future = Item {
        time: NOW + 365 * DAY,
        ..item("future", "m2", 0, 0)
    };
    hub.add_at(vec![late, future], NOW, false);
    assert_eq!(hub.unread(), 2);
    assert!(hub.items.iter().all(|i| i.added == NOW));
    hub.read_all(&|_| true);
    assert_eq!(hub.unread(), 0);

    let mut hub = Hub::default();
    hub.seen.read_before = NOW - DAY;
    hub.add_at(
        vec![item("old", "m", 30, 0), item("recent", "n", 2, 0)],
        NOW,
        true,
    );
    assert_eq!(hub.unread(), 1, "history older than a week arrives read");
}

#[test]
fn items_keep_changes_as_data_and_read_in_the_language_on_screen() {
    let old = about("example.tools", "Example Tools");
    let mut new = old.clone();
    new.mod_version = Some("1.1".into());
    new.dependencies.base = vec!["example.core".into()];
    let before = BTreeMap::from([("example.tools".to_string(), fp(&old))]);
    let (_, items) = scan(&before, &[("1234".into(), &new)], &[], NOW);
    let text = serde_json::to_string(&items[0]).unwrap();
    assert!(
        !text.contains("Version 1.0 →"),
        "no sentence is stored: {text}"
    );
    let back: Item = serde_json::from_str(&text).unwrap();
    assert_eq!(back, items[0]);
    assert_eq!(back.title(), "Version 1.0 → 1.1");
    assert_eq!(back.body(), "Now requires example.core");
    crate::language::install(Some("fr"));
    let french = back.body();
    crate::language::install(None);
    assert_eq!(french, "Nécessite désormais example.core");
}

#[test]
fn a_dead_read_thread_lets_the_hub_carry_on_without_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = App::demo();
    a.hub.attach(Some(dir.path().to_path_buf()));
    let (tx, rx) = std::sync::mpsc::channel::<store::Loaded>();
    drop(tx);
    a.hub.reading = Some(rx);
    assert!(a.hub.waiting);
    assert!(poll(&mut a));
    assert!(!a.hub.waiting && a.hub.dir.is_none());
    a.hub.items = vec![item("x", "m", 1, 0)];
    assert!(
        a.apply(&Action::HubRead {
            id: "x".into(),
            read: true
        })
        .is_ok()
    );
}

#[test]
fn dropping_the_writer_flushes_what_was_sent() {
    let dir = tempfile::tempdir().unwrap();
    let writer = store::Writer::spawn(dir.path().to_path_buf());
    writer.send(store::Snapshot {
        feed: Some(vec![item("kept", "m", 1, 0)]),
        ..store::Snapshot::default()
    });
    drop(writer);
    let loaded = store::load(dir.path(), NOW);
    assert_eq!(loaded.items.len(), 1);
}

fn feed_app() -> App {
    let mut a = App::demo();
    made_up_feed(&mut a, crate::launches::now());
    a
}

fn shown_ids(a: &App) -> Vec<String> {
    let feed = view::feed(a);
    feed.lines
        .iter()
        .filter_map(|l| match l {
            view::Line::Item(i) => Some(a.hub.items[*i].id.clone()),
            view::Line::Group(_) => None,
        })
        .collect()
}

#[test]
fn hub_scope_sources_unread_and_since_filter_the_feed() {
    use view::{Scope, Since};
    let mut a = feed_app();
    let active = shown_ids(&a);
    assert!(active.contains(&"steam:1:1".to_string()));
    assert!(
        !active.contains(&"about:made:2".to_string()),
        "an inactive mod's"
    );
    assert!(
        active.contains(&"news:made:1".to_string()),
        "RimWorld's own news"
    );

    a.apply(&Action::HubScope {
        scope: Scope::Installed,
    })
    .unwrap();
    assert!(shown_ids(&a).contains(&"about:made:2".to_string()));

    a.apply(&Action::HubSources {
        only: vec![Source::About, Source::Commit],
    })
    .unwrap();
    assert_eq!(
        shown_ids(&a),
        ["about:made:1", "about:made:2", "git:made:1"]
    );

    a.apply(&Action::HubUnreadOnly { on: true }).unwrap();
    assert_eq!(shown_ids(&a), ["about:made:2", "git:made:1"]);
    a.apply(&Action::HubSources { only: Vec::new() }).unwrap();
    a.apply(&Action::HubUnreadOnly { on: false }).unwrap();

    a.apply(&Action::HubSince {
        since: Since::Days(7),
    })
    .unwrap();
    assert!(
        !shown_ids(&a).contains(&"steam:2:2".to_string()),
        "40 days old"
    );
    a.apply(&Action::HubSince { since: Since::All }).unwrap();
    assert!(shown_ids(&a).contains(&"steam:2:2".to_string()));

    // One mod, by its package id; one that isn't known shows nothing.
    let key = a.hub.items[0].mod_key.clone().unwrap();
    a.apply(&Action::HubScope {
        scope: Scope::Mod { name: key },
    })
    .unwrap();
    assert_eq!(shown_ids(&a), ["steam:1:1"]);
    a.apply(&Action::HubScope {
        scope: Scope::Mod {
            name: "no.such.mod".into(),
        },
    })
    .unwrap();
    assert!(shown_ids(&a).is_empty());
}

#[test]
fn hub_more_opens_and_reads_and_refuses_what_is_gone() {
    let mut a = feed_app();
    let id = "steam:1:1".to_string();
    assert!(a.hub.is_unread(&a.hub.items[0]));
    a.apply(&Action::HubMore {
        id: id.clone(),
        open: true,
    })
    .unwrap();
    assert!(a.hub.view.open.contains(&id));
    assert!(!a.hub.is_unread(&a.hub.items[0]));
    a.apply(&Action::HubMore {
        id: id.clone(),
        open: false,
    })
    .unwrap();
    assert!(a.hub.view.open.is_empty());
    assert!(
        a.apply(&Action::HubMore {
            id: "gone".into(),
            open: true
        })
        .is_err()
    );
}

#[test]
fn hub_open_pushes_the_page_marks_it_read_and_refuses_an_item_without_one() {
    let mut a = feed_app();
    a.apply(&Action::HubOpen {
        id: "steam:1:1".into(),
    })
    .unwrap();
    assert!(!a.hub.is_unread(&a.hub.items[0]));
    assert_eq!(a.opening.len(), 1);
    assert!(
        a.apply(&Action::HubOpen {
            id: "about:made:1".into()
        })
        .is_err()
    );
    assert_eq!(a.opening.len(), 1);
}

#[test]
fn hub_read_all_reads_what_the_filters_show_and_the_rail_counts_active_only() {
    let mut a = feed_app();
    assert_eq!(a.hub.unread(), 3);
    assert_eq!(view::feed(&a).rail, 2);
    a.apply(&Action::HubSources {
        only: vec![Source::Commit],
    })
    .unwrap();
    a.apply(&Action::HubReadAll).unwrap();
    assert_eq!(a.hub.unread(), 2, "only the commit note was shown");
    a.apply(&Action::HubSources { only: Vec::new() }).unwrap();
    a.apply(&Action::HubReadAll).unwrap();
    // The inactive mod's note was hidden by the scope, so it stays unread and out of the rail.
    assert_eq!(a.hub.unread(), 1);
    assert_eq!(view::feed(&a).rail, 0);
    a.apply(&Action::HubMute {
        name: a.hub.items[2].mod_key.clone().unwrap(),
        muted: true,
    })
    .unwrap();
    assert_eq!(a.hub.unread(), 0);
}

#[test]
fn group_headings_name_the_month_in_the_language_on_screen() {
    use view::{Group, MONTHS, group_title};
    crate::language::install(None);
    assert_eq!(group_title(Group::Month(2026, 10)), "October 2026");
    crate::language::install(Some("de"));
    assert_eq!(group_title(Group::Month(2026, 10)), "Oktober 2026");
    crate::language::install(Some("ko"));
    assert_eq!(group_title(Group::Month(2026, 10)), "2026년 10월");
    for language in ["de", "es", "fr", "it", "pl", "pt", "ru", "ko"] {
        crate::language::install(Some(language));
        for (at, english) in MONTHS.iter().enumerate() {
            let said = group_title(Group::Month(2026, at as u32 + 1));
            // German spells four months as English does.
            let same = language == "de"
                && matches!(*english, "April" | "August" | "September" | "November");
            assert!(
                same || !said
                    .split(|c: char| !c.is_alphabetic())
                    .any(|w| w == *english),
                "{language}: {said:?} still has {english}"
            );
        }
    }
    crate::language::install(None);
}

#[test]
fn hub_open_takes_only_web_links_and_sends_workshop_pages_where_the_player_said() {
    let mut a = feed_app();
    let id = "steam:1:1".to_string();
    let set_link = |a: &mut App, link: &str| {
        let item = a.hub.items.iter_mut().find(|i| i.id == id).unwrap();
        item.link = Some(link.into());
        item.acts = vec![Act::Open(link.into())];
    };
    for bad in [
        "file:///C:/Windows/system32/calc.exe",
        "steam://run/294100",
        "javascript:alert(1)",
        "C:\\Windows\\notepad.exe",
        "ftp://example.invalid/x",
    ] {
        set_link(&mut a, bad);
        assert!(
            a.apply(&Action::HubOpen { id: id.clone() }).is_err(),
            "{bad}"
        );
    }
    assert!(a.opening.is_empty());

    set_link(&mut a, "http://example.invalid/page");
    a.apply(&Action::HubOpen { id: id.clone() }).unwrap();
    let page = "https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077";
    set_link(&mut a, page);
    a.apply(&Action::HubOpen { id: id.clone() }).unwrap();
    a.settings.prefs.workshop_in_steam = true;
    a.apply(&Action::HubOpen { id: id.clone() }).unwrap();
    // A changelog page is not an item page: it stays on the web.
    let log = "https://steamcommunity.com/sharedfiles/filedetails/changelog/2009463077#1";
    set_link(&mut a, log);
    a.apply(&Action::HubOpen { id }).unwrap();
    let opened: Vec<String> = a
        .opening
        .iter()
        .map(|o| match o {
            crate::info::Opening::Page(p) => p.clone(),
            crate::info::Opening::Folder(_) => String::new(),
        })
        .collect();
    assert_eq!(
        opened,
        [
            "http://example.invalid/page",
            page,
            "steam://url/CommunityFilePage/2009463077",
            log
        ]
    );
}

#[test]
fn hub_sources_are_a_set_in_any_order() {
    let mut a = feed_app();
    a.apply(&Action::HubSources {
        only: vec![Source::About, Source::Steam, Source::About],
    })
    .unwrap();
    assert_eq!(a.hub.view.sources, vec![Source::About, Source::Steam]);
}

#[test]
fn a_new_launch_rebuilds_a_since_last_launch_feed() {
    let mut a = feed_app();
    let now = crate::launches::now();
    a.apply(&Action::HubSince {
        since: view::Since::LastLaunch,
    })
    .unwrap();
    // No launch known: everything shows.
    let all = shown_ids(&a).len();
    assert!(all >= 4);
    // The game started two hours ago: only the newer items are since then.
    a.logs.history.last = Some(crate::launches::GameLog {
        written: now - 2 * 3600,
        errors: None,
    });
    let since = shown_ids(&a);
    assert_eq!(since, ["steam:1:1"]);
    // A newer launch, with nothing else touched, narrows it again.
    a.logs.history.last = Some(crate::launches::GameLog {
        written: now + 60,
        errors: None,
    });
    assert!(
        shown_ids(&a).len() < since.len() + 1 && !shown_ids(&a).contains(&"steam:1:1".to_string())
    );
}

#[test]
fn an_applied_update_appears_in_the_feed_already_read_and_linked_to_the_mod() {
    use crate::downloads::Kind;
    use crate::mod_updates::remote::{Available, Via};
    let (mut a, key) = app_with_items();
    a.hub.items.clear();
    let uid = a.mods.list(crate::model::Side::Active)[0];
    let name = a.mods.get(uid).unwrap().name.clone();
    let row = Available {
        via: Via::Steam,
        id: "9182736401".into(),
        mod_id: None,
        name: name.clone(),
        active: true,
        behind: 0,
        have: 1_700_000_000,
        now: 1_731_000_000,
    };
    crate::mod_updates::applied::log(&mut a, Kind::Item, &name, true, Some(&row), None);
    let item = a
        .hub
        .items
        .iter()
        .find(|i| i.source == Source::You)
        .unwrap();
    assert_eq!(item.id, format!("you:{key}:{}", item.time));
    assert_eq!(item.mod_key.as_deref(), Some(key.as_str()));
    assert_eq!(item.title(), format!("You updated {name}"));
    assert!(item.body.contains(" → "), "{}", item.body);
    assert!(item.acts.contains(&Act::ShowInList));
    assert!(!a.hub.is_unread(item), "the player did it: born read");
    assert_eq!(a.hub.unread(), 0);

    // A mod nobody can find has nothing to link to, so it leaves no item.
    let before = a.hub.items.len();
    crate::mod_updates::applied::log(&mut a, Kind::Item, "Nothing like it", true, None, None);
    assert_eq!(a.hub.items.len(), before);
}

#[test]
fn the_hub_filters_are_kept_in_layout_json_and_come_back() {
    use view::{Filters, Scope, Since};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    let mut a = feed_app();
    a.layout_path = Some(path.clone());
    a.apply(&Action::HubScope {
        scope: Scope::Installed,
    })
    .unwrap();
    a.apply(&Action::HubSources {
        only: vec![Source::Steam, Source::About],
    })
    .unwrap();
    a.apply(&Action::HubUnreadOnly { on: true }).unwrap();
    a.apply(&Action::HubSince {
        since: Since::Days(30),
    })
    .unwrap();
    let kept = Filters {
        scope: Scope::Installed,
        sources: vec![Source::Steam, Source::About],
        unread_only: true,
        since: Since::Days(30),
    };
    assert_eq!(a.hub.view.filters(), kept);

    // The writer waits for changes to settle; the last state is what reaches the disk.
    let start = std::time::Instant::now();
    let saved = loop {
        let read = crate::layout::load_workspace(&path).and_then(|w| w.hub);
        if read.as_ref() == Some(&kept) || start.elapsed() > std::time::Duration::from_secs(10) {
            break read;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(saved, Some(kept.clone()));
    let mut b = App::demo();
    b.hub.view.restore(Filters {
        scope: Scope::Mod { name: "x".into() },
        ..Default::default()
    });
    assert_eq!(
        b.hub.view.scope,
        Scope::Active,
        "a hand-edited one-mod scope"
    );
    b.hub.view.restore(saved.unwrap());
    assert_eq!(b.hub.view.filters(), kept);

    // A look at one mod is a way in, not a setting: it comes back as the load order.
    a.apply(&Action::HubScope {
        scope: Scope::Mod {
            name: "test.mod".into(),
        },
    })
    .unwrap();
    assert_eq!(a.hub.view.filters().scope, Scope::Active);

    // Setups and the state `--describe` shows never carry the filters.
    assert_eq!(a.workspace().hub, None);
    assert!(
        !serde_json::to_string(&a.workspace())
            .unwrap()
            .contains("hub")
    );
    // A layout from before the filters were kept reads as none kept.
    let old = crate::layout::parse_workspace(&serde_json::to_string(&a.workspace()).unwrap());
    assert_eq!(old.unwrap().hub, None);
}

#[test]
fn a_run_without_a_layout_file_keeps_no_filters() {
    let mut a = feed_app();
    assert!(a.layout_path.is_none(), "headless runs have no layout file");
    a.apply(&Action::HubUnreadOnly { on: true }).unwrap();
    assert!(a.hub.view.unread_only);
}

#[test]
fn the_row_menu_marks_opens_and_mutes_through_actions() {
    use crate::mod_menu::{Entry, hub_entries};
    let mut a = feed_app();
    let ids = |a: &App, at: u32| -> Vec<String> {
        hub_entries(a, at)
            .into_iter()
            .filter_map(|e| match e {
                Entry::Item(i) => Some(i.id),
                _ => None,
            })
            .collect()
    };
    let steam = crate::ui::hub::hash_of("steam:1:1");
    let steam_at = |a: &App| {
        a.hub
            .items
            .iter()
            .position(|i| i.id == "steam:1:1")
            .unwrap()
    };
    assert_eq!(
        ids(&a, steam),
        ["hub-read", "hub-show", "hub-open", "hub-copy", "hub-mute"]
    );
    let about = crate::ui::hub::hash_of("about:made:1");
    assert_eq!(
        ids(&a, about),
        ["hub-read", "hub-show", "hub-copy", "hub-mute"],
        "no link, no Open link"
    );
    let news = crate::ui::hub::hash_of("news:made:1");
    assert_eq!(
        ids(&a, news),
        ["hub-read", "hub-open", "hub-copy"],
        "no mod: nothing to show or mute"
    );
    assert!(hub_entries(&a, 9999).is_empty());

    let pick = |a: &App, at: u32, id: &str| -> Action {
        hub_entries(a, at)
            .into_iter()
            .find_map(|e| match e {
                Entry::Item(i) if i.id == id => Some(i.action),
                _ => None,
            })
            .unwrap()
    };
    // Mark read, and the same entry then says Mark unread.
    assert!(a.hub.is_unread(&a.hub.items[steam_at(&a)]));
    a.apply(&pick(&a, steam, "hub-read")).unwrap();
    assert!(!a.hub.is_unread(&a.hub.items[steam_at(&a)]));
    let title = |a: &App| match &hub_entries(a, steam)[0] {
        Entry::Item(i) => i.title.clone(),
        _ => unreachable!(),
    };
    assert_eq!(title(&a), "Mark unread");
    a.apply(&pick(&a, steam, "hub-read")).unwrap();
    assert!(a.hub.is_unread(&a.hub.items[steam_at(&a)]));
    assert_eq!(title(&a), "Mark read");

    // Open link opens the page and reads the item.
    a.apply(&pick(&a, steam, "hub-open")).unwrap();
    assert!(matches!(
        a.opening.last(),
        Some(crate::info::Opening::Page(_))
    ));
    assert!(!a.hub.is_unread(&a.hub.items[steam_at(&a)]));

    // Copy text puts the title and note on the clipboard.
    a.apply(&pick(&a, steam, "hub-copy")).unwrap();
    let copied = a.clipboard.take().unwrap();
    assert!(
        copied.starts_with("Fixed a crash when drafting animals"),
        "{copied}"
    );

    // The feed is added to while the menu is open: the menu still means the same item.
    let key = a
        .hub
        .items
        .iter()
        .find(|i| i.id == "steam:1:1")
        .unwrap()
        .mod_key
        .clone()
        .unwrap();
    let newer: Vec<Item> = (0..3)
        .map(|n| Item {
            time: NOW * 2 + n,
            added: NOW * 2 + n,
            mod_key: Some("someone.else".into()),
            ..item(&format!("newer{n}"), "someone.else", 0, 0)
        })
        .collect();
    a.hub.add_at(newer, NOW * 2, false);
    let moved = a
        .hub
        .items
        .iter()
        .position(|i| i.id == "steam:1:1")
        .unwrap();
    assert_ne!(moved, 0, "the items moved down");
    match pick(&a, steam, "hub-mute") {
        Action::HubMute { name, .. } => assert_eq!(name, key),
        other => panic!("{other:?}"),
    }

    // Mute hides the mod's items and takes them out of the count.
    let before = a.hub.shown().count();
    a.apply(&pick(&a, steam, "hub-mute")).unwrap();
    assert!(a.hub.seen.muted.contains(&key));
    assert!(a.hub.shown().count() < before);
}

#[test]
fn newest_held_times_stop_a_dropped_release_or_news_item_coming_back() {
    let at = |id: &str, source, age: u64| Item {
        id: id.into(),
        source,
        mod_key: (source == Source::Release).then(|| "example.tools".into()),
        time: NOW - age * DAY,
        title: id.into(),
        ..item(id, "example.tools", 0, 0)
    };
    let mut hub = Hub::default();
    hub.add_at(
        vec![
            at("release:github.com/o/r:v2", Source::Release, 2),
            at("release:github.com/o/r:v1", Source::Release, 20),
            at("news:1", Source::RimWorld, 3),
        ],
        NOW,
        true,
    );
    assert_eq!(hub.seen.newest["release:github.com/o/r"], NOW - 2 * DAY);
    assert_eq!(hub.seen.newest["news"], NOW - 3 * DAY);
    assert!(hub.seen.steam.is_empty(), "Workshop notes keep their own");

    // Its items are dropped (aged out, say); the host lists the same history again.
    hub.items.clear();
    hub.add_at(
        vec![
            at("release:github.com/o/r:v1", Source::Release, 20),
            at("release:github.com/o/r:v2", Source::Release, 2),
            at("release:github.com/o/r:v3", Source::Release, 1),
            at("news:0", Source::RimWorld, 30),
            at("news:2", Source::RimWorld, 1),
        ],
        NOW,
        true,
    );
    let ids: Vec<_> = hub.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids.len(),
        3,
        "only what is as new as the newest held, or newer: {ids:?}"
    );
    for id in [
        "release:github.com/o/r:v2",
        "release:github.com/o/r:v3",
        "news:2",
    ] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    assert_eq!(hub.seen.newest["release:github.com/o/r"], NOW - DAY);

    // They are kept in seen.json, bounded with the rest, and a forget starts over.
    let json = serde_json::to_string(&hub.seen).unwrap();
    assert_eq!(serde_json::from_str::<Seen>(&json).unwrap(), hub.seen);
    assert!(
        serde_json::from_str::<Seen>("{\"read_before\":5}")
            .unwrap()
            .newest
            .is_empty()
    );
    let mut many = hub.seen.clone();
    for n in 0..20_000 {
        many.newest.insert(format!("release:host/o/repo{n}"), n);
    }
    store::prune_seen(&mut many, &hub.items, &LIMITS);
    assert!(many.newest.len() < 20_000);
    assert!(many.newest.values().any(|t| *t == 19_999), "newest kept");
}

#[test]
fn an_item_added_before_the_files_land_survives_the_landing() {
    let dir = tempfile::tempdir().unwrap();
    let mut hub = Hub::default();
    hub.attach(Some(dir.path().to_path_buf()));
    assert!(hub.waiting);
    let mine = Item {
        time: now(),
        ..item("you:test.tools:1", "test.tools", 0, 0)
    };
    hub.add_read(vec![Item {
        source: Source::You,
        ..mine.clone()
    }]);
    assert_eq!(hub.items.len(), 1);
    hub.landed(store::Loaded::default());
    assert_eq!(hub.items.len(), 1, "kept beside what was read");
    assert!(!hub.is_unread(&hub.items[0]), "and still read");
    hub.settle();
    assert_eq!(store::load(dir.path(), now()).items.len(), 1, "and written");
}

#[test]
fn the_sources_popover_opens_closes_and_shuts_on_leaving_the_hub() {
    let (mut a, _) = app_with_items();
    a.apply(&Action::HubSourcesMenu { open: true }).unwrap();
    assert!(a.hub.view.sources_open);
    a.apply(&Action::HubNews { on: true }).unwrap();
    assert!(a.hub.view.sources_open, "a switch leaves it open");
    a.apply(&Action::Screen {
        screen: crate::layout::Screen::Mods,
    })
    .unwrap();
    assert!(!a.hub.view.sources_open);
}

#[test]
fn a_mute_can_be_listed_and_undone_and_the_message_offers_it() {
    let (mut a, key) = app_with_items();
    assert!(view::muted(&a).is_empty());
    a.apply(&Action::HubMute {
        name: key.clone(),
        muted: true,
    })
    .unwrap();
    let offer = a.shell.history.front().and_then(|t| t.offer.clone());
    assert_eq!(
        offer,
        Some(Action::HubMute {
            name: key.clone(),
            muted: false
        })
    );
    let muted = view::muted(&a);
    assert_eq!(muted.len(), 1);
    assert_eq!(muted[0].0, key);
    a.apply(&Action::HubMutedList { open: true }).unwrap();
    assert!(a.hub.view.muted_open);
    // Taking the offer back unmutes and folds the list, which has nothing left to show.
    a.apply(&offer.unwrap()).unwrap();
    assert!(a.hub.seen.muted.is_empty());
    assert!(!a.hub.view.muted_open);
    a.apply(&Action::HubMutedList { open: true }).unwrap();
    assert!(!a.hub.view.muted_open, "nothing muted, nothing to list");
}

#[test]
fn the_feed_is_newest_first_whatever_order_the_store_holds() {
    let (mut a, _) = app_with_items();
    a.hub.seen.read_before = 0;
    a.hub.items.reverse();
    a.hub.touch();
    let feed = view::feed(&a);
    let times: Vec<u64> = feed
        .lines
        .iter()
        .filter_map(|l| match l {
            view::Line::Item(i) => Some(a.hub.items[*i].time),
            _ => None,
        })
        .collect();
    assert!(times.len() >= 2);
    assert!(times.windows(2).all(|w| w[0] >= w[1]), "{times:?}");
}

#[test]
fn your_own_update_is_kept_as_data_and_older_feeds_still_load() {
    let item = Item {
        changes: vec![Change::YouUpdated("Example".into())],
        title: String::new(),
        source: Source::You,
        ..item("you:x:1", "x", 1, 0)
    };
    assert!(item.title.is_empty());
    assert_eq!(item.title(), "You updated Example");
    let json = serde_json::to_string(&item).unwrap();
    let back: Item = serde_json::from_str(&json).unwrap();
    assert_eq!(back, item);
    // A feed written before this kept the sentence itself as the title.
    let mut old = item.clone();
    old.changes.clear();
    old.title = "You updated Example".into();
    let old: Item = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
    assert_eq!(old.title(), "You updated Example");
}
