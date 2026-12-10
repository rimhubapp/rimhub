use super::*;
use std::sync::Mutex;

const FIRST: &str = "9182736401";
const SECOND: &str = "9182736402";
const SECRET: &str = "CANNED-KEY";

struct Canned {
    stamp: u64,
    calls: Mutex<Vec<String>>,
    refuse: bool,
    reject_key: bool,
    gone: bool,
    offline: bool,
}

impl Canned {
    fn new(stamp: u64) -> Self {
        Self {
            stamp,
            calls: Mutex::default(),
            refuse: false,
            reject_key: false,
            gone: false,
            offline: false,
        }
    }

    fn record(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    fn details(&self, ids: &[String]) -> Result<Vec<workshop::Details>, ()> {
        let records: Vec<_> = ids
            .iter()
            .map(|id| {
                serde_json::json!({
                    "publishedfileid": id, "result": 1, "title": "Newsy", "time_updated": self.stamp,
                    "file_description": "Workshop description", "revision_change_number": 41,
                    "children": [{"publishedfileid": "9182736403"}]
                })
            })
            .collect();
        let answer = serde_json::json!({"response": {"publishedfiledetails": records}});
        let rows = rimstack_core::rimworld::steamapi::parse_get_details(&answer.to_string())
            .map_err(|_| ())?;
        assert_eq!(rows.len(), ids.len());
        for row in &rows {
            assert_eq!(row.children, ["9182736403"]);
            assert_eq!(row.description, "Workshop description");
        }
        Ok(rows)
    }
}

impl Ask for Canned {
    fn key(&self, kept: bool) -> Option<ApiKey> {
        kept.then(|| ApiKey::new(SECRET).unwrap())
    }
    fn keyed(&self, ids: &[String], key: &ApiKey) -> Result<Vec<workshop::Details>, ()> {
        assert_eq!(key.reveal(), SECRET);
        self.record(format!("keyed:{}", ids.join(",")));
        if self.reject_key {
            Err(())
        } else {
            self.details(ids)
        }
    }
    fn keyless(&self, ids: &[String]) -> Result<Vec<workshop::Details>, ()> {
        self.record(format!("keyless:{}", ids.join(",")));
        if self.offline {
            Err(())
        } else {
            self.details(ids)
        }
    }
    fn page(&self, id: &str, kept: &PageCache) -> Page {
        self.record(format!("page:{id}"));
        if self.refuse {
            return Page::Refused(None);
        }
        if self.gone {
            return Page::Gone;
        }
        if kept.etag.as_deref() == Some("\"note\"") {
            return Page::Unchanged;
        }
        let html = format!(
            r#"<p id="{}">[b]Fixed[/b] <i>the thing</i>.<br>New setting.</p><p id="{}">Old history.</p>"#,
            self.stamp,
            self.stamp - 8 * 86_400
        );
        Page::Notes(
            changes::steam_notes(&html),
            Some("\"note\"".into()),
            Some("Sun, 01 Jan 2023 00:00:00 GMT".into()),
        )
    }
    fn pause(&self, _: &mpsc::Receiver<()>, delay: Duration) -> bool {
        self.record(format!("pause:{}", delay.as_secs()));
        true
    }
}

fn app(ask: Arc<Canned>) -> (tempfile::TempDir, App) {
    use rimstack_core::rimworld::paths::Paths;
    let dir = tempfile::tempdir().unwrap();
    let workshop = dir.path().join("workshop/content/294100");
    let config = dir.path().join("Player");
    for (id, name, key) in [
        (FIRST, "Newsy", "test.newsy"),
        (SECOND, "Quiet Widget", "test.quiet"),
    ] {
        let about = workshop.join(id).join("About");
        std::fs::create_dir_all(&about).unwrap();
        std::fs::write(
            about.join("About.xml"),
            format!("<ModMetaData><name>{name}</name><packageId>{key}</packageId></ModMetaData>"),
        )
        .unwrap();
    }
    let paths = Paths {
        game: Some(dir.path().join("game")),
        workshop: Some(workshop),
        config: Some(config),
        game_version: Some("1.6".into()),
        ..Default::default()
    };
    let file = paths.mods_config().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        file,
        "<ModsConfigData><activeMods><li>test.newsy</li></activeMods></ModsConfigData>",
    )
    .unwrap();
    let game = crate::game::Game::load(dir.path().to_path_buf(), &paths).unwrap();
    let mut app = App::with(
        crate::model::Mods::new(game.library.active.clone(), game.library.inactive.clone()),
        "test",
    );
    app.game = Some(game);
    app.hub.steam.ask = Some(ask);
    (dir, app)
}

#[test]
fn refresh_asks_only_the_moved_mod_and_reads_old_history() {
    let stamp = now().saturating_sub(60);
    let ask = Arc::new(Canned::new(stamp));
    let (_dir, mut app) = app(ask.clone());
    app.hub.seen.steam.insert(SECOND.into(), stamp);
    app.apply(&Action::HubScope {
        scope: Scope::Installed,
    })
    .unwrap();
    app.apply(&Action::HubRefresh { name: None }).unwrap();
    assert_eq!(
        *ask.calls.lock().unwrap(),
        [format!("keyless:{FIRST},{SECOND}"), format!("page:{FIRST}")]
    );
    assert_eq!(app.hub.items.len(), 2);
    assert_eq!(app.hub.items[0].body, "Fixed the thing.\nNew setting.");
    assert!(app.hub.is_unread(&app.hub.items[0]));
    assert!(!app.hub.is_unread(&app.hub.items[1]));
    assert_eq!(app.hub.seen.steam[FIRST], stamp);
    app.hub.steam.installed.insert(FIRST.into(), stamp - 1);
    assert_eq!(state(&app, &app.hub.items[0]), State::Pending);
    app.hub.steam.installed.insert(FIRST.into(), stamp);
    assert_eq!(state(&app, &app.hub.items[0]), State::Installed);
}

#[test]
fn latest_and_refresh_share_notes_and_persist_validators_without_the_key() {
    let stamp = now().saturating_sub(60);
    for reject_key in [false, true] {
        let ask = Arc::new(Canned {
            reject_key,
            ..Canned::new(stamp)
        });
        let (dir, mut app) = app(ask.clone());
        app.hub.attach(Some(dir.path().join("hub")));
        app.hub.read(None);
        app.hub.steam.ask = Some(ask.clone());
        app.settings.prefs.steam_key_kept = true;
        app.apply(&Action::LatestFetch {
            name: "Newsy".into(),
        })
        .unwrap();
        let uid = app.find("Newsy").unwrap();
        assert_eq!(crate::latest::notes(&app, uid).count(), 2);
        assert_eq!(fallback(&app), reject_key);
        app.hub.settle();
        for name in [store::FEED, store::SEEN, store::FETCH] {
            assert!(
                !std::fs::read_to_string(dir.path().join("hub").join(name))
                    .unwrap()
                    .contains(SECRET)
            );
        }
        let read = store::load(&dir.path().join("hub"), now());
        assert_eq!(read.seen.steam[FIRST], stamp);
        assert_eq!(read.fetch.pages[FIRST].etag.as_deref(), Some("\"note\""));
        app.apply(&Action::HubRefresh {
            name: Some("Newsy".into()),
        })
        .unwrap();
        let mut expected = vec![format!("keyed:{FIRST}")];
        if reject_key {
            expected.push(format!("keyless:{FIRST}"));
        }
        expected.push(format!("page:{FIRST}"));
        expected.push(format!("keyed:{FIRST}"));
        if reject_key {
            expected.push(format!("keyless:{FIRST}"));
        }
        assert_eq!(*ask.calls.lock().unwrap(), expected);
    }
}

#[test]
fn automatic_work_obeys_the_setting_and_mutes() {
    let stamp = now();
    let ask = Arc::new(Canned::new(stamp));
    let (_dir, mut app) = app(ask.clone());
    let upstream = || Upstream {
        times: [(FIRST.into(), stamp), (SECOND.into(), stamp)].into(),
        fallback: false,
        offline: false,
    };
    app.apply(&Action::ModUpdatesAuto { on: false }).unwrap();
    after_check(&mut app, upstream());
    poll(&mut app);
    assert!(ask.calls.lock().unwrap().is_empty());
    app.apply(&Action::HubMute {
        name: "Newsy".into(),
        muted: true,
    })
    .unwrap();
    app.apply(&Action::ModUpdatesAuto { on: true }).unwrap();
    after_check(&mut app, upstream());
    poll(&mut app);
    assert_eq!(*ask.calls.lock().unwrap(), [format!("page:{SECOND}")]);
}

#[test]
fn refuses_with_bounded_retries_and_keeps_a_source_notice() {
    let ask = Arc::new(Canned {
        refuse: true,
        ..Canned::new(now())
    });
    let (_dir, mut app) = app(ask.clone());
    let refresh = Action::HubRefresh {
        name: Some("Newsy".into()),
    };
    app.apply(&refresh).unwrap();
    let calls = ask.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("page:"))
            .count(),
        5
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("pause:"))
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["pause:30", "pause:60", "pause:120", "pause:240"]
    );
    assert!(app.hub.fetch.refused_until > now());
    assert!(matches!(app.hub.view.notice, Some(Notice::Failed(_))));
    assert!(app.apply(&refresh).unwrap_err().contains("slow down"));
}

#[test]
fn a_gone_page_is_skipped_until_steam_reports_a_new_time() {
    let stamp = now();
    let ask = Arc::new(Canned {
        gone: true,
        ..Canned::new(stamp)
    });
    let (_dir, mut app) = app(ask.clone());
    let refresh = Action::HubRefresh {
        name: Some("Newsy".into()),
    };
    app.apply(&refresh).unwrap();
    assert!(matches!(app.hub.view.notice, Some(Notice::Failed(_))));
    app.apply(&refresh).unwrap();
    assert_eq!(
        ask.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.starts_with("page"))
            .count(),
        1
    );
    app.hub.steam.installed.insert(FIRST.into(), stamp + 1);
    app.apply(&refresh).unwrap();
    assert_eq!(
        ask.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.starts_with("page"))
            .count(),
        2
    );
}

#[test]
fn installed_headless_run_cannot_fetch() {
    let (_dir, mut app) = app(Arc::new(Canned::new(now())));
    app.hub.steam.ask = None;
    assert!(
        app.apply(&Action::HubRefresh { name: None })
            .unwrap_err()
            .contains("headless")
    );
}

#[test]
fn hub_update_dispatches_to_mod_updates_and_reads_only_on_success() {
    use crate::mod_updates::remote::{Available, Via};
    use rimstack_core::mods::library::ModId;
    let mut app = App::demo();
    let uid = app.mods.list(Side::Active)[0];
    app.mods.learn(|at, m| {
        if at == uid {
            m.id = "test.newsy".into();
        }
        at == uid
    });
    let stamp = now();
    let note = item(
        FIRST,
        "test.newsy".into(),
        changes::Note {
            time: stamp,
            text: "New".into(),
        },
    );
    let update = Action::HubUpdate {
        id: note.id.clone(),
    };
    app.hub.add_at(vec![note], stamp, true);
    app.hub.steam.installed.insert(FIRST.into(), stamp);
    assert!(app.apply(&update).is_err());
    assert!(app.hub.is_unread(&app.hub.items[0]));
    app.hub.steam.installed.insert(FIRST.into(), stamp - 1);
    app.mod_updates.remote.report.available.push(Available {
        via: Via::Steam,
        id: FIRST.into(),
        mod_id: Some(ModId::new(uid, 0)),
        name: "Newsy".into(),
        active: true,
        behind: 0,
        have: stamp - 1,
        now: stamp,
    });
    app.apply(&update).unwrap();
    assert!(!app.hub.is_unread(&app.hub.items[0]));
    assert!(
        app.downloads
            .entries
            .iter()
            .any(|entry| entry.source == FIRST)
    );
}

#[test]
fn offline_refresh_keeps_the_feed_and_its_last_check() {
    let stamp = now().saturating_sub(3600);
    let (_dir, mut app) = app(Arc::new(Canned {
        offline: true,
        ..Canned::new(stamp)
    }));
    app.hub.fetch.checked = Some(stamp);
    app.hub.add(vec![item(
        FIRST,
        "test.newsy".into(),
        changes::Note {
            time: stamp,
            text: "Kept".into(),
        },
    )]);
    let refresh = Action::HubRefresh {
        name: Some("Newsy".into()),
    };
    app.apply(&refresh).unwrap();
    assert_eq!(app.hub.items[0].body, "Kept");
    assert_eq!(app.hub.view.checked, Some(stamp));
    assert!(matches!(app.hub.view.notice, Some(Notice::Offline)));
    assert_eq!(
        app.apply(&refresh).unwrap_err(),
        "Can't reach Steam right now"
    );
}
