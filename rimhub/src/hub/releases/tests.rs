use super::*;
use rimstack_core::rimworld::paths::Paths;
use std::path::Path;
use std::process::Command;

use super::super::steam;

const DAY: u64 = 86_400;

/// A host that answers from a table and keeps count of what it was asked.
struct Canned {
    calls: Mutex<Vec<String>>,
    /// Rate headers every answer carries.
    rate: forge::Rate,
    /// A 304 for a request that brings this validator.
    etag: &'static str,
    refuse: bool,
    offline: bool,
}

impl Canned {
    fn new() -> Self {
        Self {
            calls: Mutex::default(),
            rate: forge::Rate::default(),
            etag: "\"v1\"",
            refuse: false,
            offline: false,
        }
    }

    fn asked(&self) -> Vec<String> {
        let mut calls = self.calls.lock().unwrap().clone();
        calls.sort();
        calls
    }
}

fn release(tag: &str, name: &str, age_days: u64) -> forge::Release {
    forge::Release {
        tag: tag.into(),
        name: name.into(),
        time: now() - age_days * DAY,
        body: format!("Notes for {tag}"),
    }
}

impl Ask for Canned {
    fn releases(&self, repo: &forge::Repo, kept: &Kept) -> Answer {
        self.calls.lock().unwrap().push(repo.key());
        if self.offline {
            return Answer::Offline;
        }
        if self.refuse {
            return Answer::Refused(self.rate);
        }
        if kept.etag.as_deref() == Some(self.etag) {
            return Answer::Unchanged(self.rate);
        }
        Answer::List {
            releases: (1..=5)
                .map(|n| release(&format!("v{n}"), if n == 5 { "Winter" } else { "" }, 10 - n))
                .collect(),
            etag: Some(self.etag.into()),
            modified: Some("Sun, 01 Jan 2023 00:00:00 GMT".into()),
            rate: self.rate,
        }
    }
}

fn about(folder: &Path, id: &str, url: Option<&str>) {
    std::fs::create_dir_all(folder.join("About")).unwrap();
    let url = url.map_or(String::new(), |u| format!("<url>{u}</url>"));
    std::fs::write(
        folder.join("About/About.xml"),
        format!("<ModMetaData><name>{id}</name><packageId>{id}</packageId>{url}</ModMetaData>"),
    )
    .unwrap();
}

fn checkout(folder: &Path, id: &str, origin: &str) {
    about(folder, id, None);
    let git = folder.join(".git");
    std::fs::create_dir_all(git.join("objects")).unwrap();
    std::fs::create_dir_all(git.join("refs")).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(
        git.join("config"),
        format!("[remote \"origin\"]\n\turl = {origin}\n"),
    )
    .unwrap();
}

/// Two Git checkouts (GitHub and Codeberg), two Workshop mods that link somewhere (one to
/// GitLab, one to a Steam page), all active.
fn app(ask: Option<Arc<Canned>>) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let workshop = dir.path().join("workshop/content/294100");
    let paths = Paths {
        game: Some(dir.path().join("game")),
        workshop: Some(workshop.clone()),
        config: Some(dir.path().join("Player")),
        game_version: Some("1.6".into()),
        ..Default::default()
    };
    let mods = paths.local_mods().unwrap();
    checkout(
        &mods.join("Tools"),
        "test.tools",
        "https://github.com/example/tools.git",
    );
    checkout(
        &mods.join("Garden"),
        "test.garden",
        "git@codeberg.org:example/garden.git",
    );
    about(
        &workshop.join("3000000001"),
        "test.linked",
        Some("https://gitlab.com/example/linked"),
    );
    about(
        &workshop.join("3000000002"),
        "test.steamy",
        Some("https://steamcommunity.com/sharedfiles/filedetails/?id=3000000002"),
    );
    let file = paths.mods_config().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        file,
        "<ModsConfigData><activeMods><li>test.tools</li><li>test.garden</li><li>test.linked</li><li>test.steamy</li></activeMods></ModsConfigData>",
    )
    .unwrap();
    let game = crate::game::Game::load(dir.path().to_path_buf(), &paths).unwrap();
    let mut app = App::with(
        crate::model::Mods::new(game.library.active.clone(), game.library.inactive.clone()),
        "test",
    );
    app.game = Some(game);
    app.hub.releases.ask = ask.map(|a| a as Arc<dyn Ask>);
    app.apply(&Action::HubScope {
        scope: super::super::view::Scope::Installed,
    })
    .unwrap();
    (dir, app)
}

/// The Hub's Refresh as far as releases go (the Git commits source has its own state, which
/// these tests leave alone).
fn refresh_now(app: &mut App) {
    refresh(app, None).unwrap();
}

fn releases(app: &App) -> Vec<&Item> {
    app.hub
        .items
        .iter()
        .filter(|i| i.source == Source::Release)
        .collect()
}

#[test]
fn it_asks_nothing_until_the_switch_is_on_and_then_reads_three_releases_as_plain_text() {
    let ask = Arc::new(Canned::new());
    let (_dir, mut app) = app(Some(ask.clone()));
    refresh_now(&mut app);
    assert!(ask.asked().is_empty(), "off by default");
    assert!(releases(&app).is_empty());

    let said = app.run(&Action::HubGitReleases { on: true }).unwrap();
    assert_eq!(said, "Releases of Git mods are asked about");
    assert!(app.settings.prefs.git_releases);
    refresh_now(&mut app);
    assert_eq!(
        ask.asked(),
        ["codeberg.org/example/garden", "github.com/example/tools"],
        "checkouts only: About links wait for their own switch"
    );
    let tools: Vec<_> = releases(&app)
        .into_iter()
        .filter(|i| i.mod_key.as_deref() == Some("test.tools"))
        .collect();
    assert_eq!(tools.len(), KEEP, "the newest three of five");
    let newest = tools.iter().max_by_key(|i| i.time).unwrap();
    assert_eq!(newest.id, "release:github.com/example/tools:v5");
    assert_eq!(newest.title, "v5: Winter");
    assert_eq!(newest.body, "Notes for v5");
    assert_eq!(
        newest.link.as_deref(),
        Some("https://github.com/example/tools/releases/tag/v5")
    );
    assert!(
        tools
            .iter()
            .all(|i| i.id != "release:github.com/example/tools:v1")
    );
    assert!(app.hub.is_unread(newest), "a release this week is unread");
}

#[test]
fn a_repository_is_not_asked_again_for_six_hours_unless_its_checkout_moved() {
    let ask = Arc::new(Canned::new());
    let (_dir, mut app) = app(Some(ask.clone()));
    app.apply(&Action::HubGitReleases { on: true }).unwrap();
    refresh_now(&mut app);
    assert_eq!(ask.asked().len(), 2);
    refresh_now(&mut app);
    assert_eq!(ask.asked().len(), 2, "asked a moment ago");

    // The checkout's tips moved since it was last asked.
    for kept in app.hub.fetch.releases.repos.values_mut() {
        kept.tip = "elsewhere".into();
    }
    refresh_now(&mut app);
    assert_eq!(ask.asked().len(), 4);

    for kept in app.hub.fetch.releases.repos.values_mut() {
        kept.asked -= REASK + 1;
    }
    refresh_now(&mut app);
    assert_eq!(ask.asked().len(), 6, "six hours on");
}

#[test]
fn a_304_keeps_what_is_held_and_the_validators_are_kept_in_fetch_json() {
    let ask = Arc::new(Canned::new());
    let (_dir, mut app) = app(Some(ask.clone()));
    app.apply(&Action::HubGitReleases { on: true }).unwrap();
    refresh_now(&mut app);
    let before: Vec<_> = releases(&app).iter().map(|i| (*i).clone()).collect();
    assert_eq!(before.len(), 2 * KEEP);
    let json = serde_json::to_string(&app.hub.fetch).unwrap();
    assert!(json.contains("\"etag\":\"\\\"v1\\\"\"") && json.contains("Sun, 01 Jan 2023"));
    assert!(!json.contains("Notes for"), "no release text in fetch.json");
    let restored: steam::Fetch = serde_json::from_str(&json).unwrap();
    assert_eq!(restored.releases.repos.len(), 2);

    for kept in app.hub.fetch.releases.repos.values_mut() {
        kept.asked -= REASK + 1;
    }
    refresh_now(&mut app);
    assert_eq!(ask.asked().len(), 4, "asked again, with the kept validator");
    let after: Vec<_> = releases(&app).iter().map(|i| (*i).clone()).collect();
    assert_eq!(after, before);
}

fn link(host: &str, n: usize) -> Candidate {
    Candidate {
        path: None,
        link: Some(format!("https://{host}/owner/repo{n}")),
        package: format!("test.mod{n}"),
    }
}

fn job(candidates: Vec<Candidate>, cache: Cache) -> Job {
    Job {
        candidates,
        held: Vec::new(),
        cache,
        asking: true,
        whole: true,
    }
}

#[test]
fn zero_requests_remaining_stops_asking_that_host_until_it_resets() {
    let at = now();
    let ask = Canned {
        rate: forge::Rate {
            remaining: Some(0),
            reset: Some(at + 600),
            retry_after: None,
        },
        ..Canned::new()
    };
    let found = run(
        job(vec![link("github.com", 1)], Cache::default()),
        Some(&ask),
        at,
    );
    assert_eq!(ask.asked().len(), 1);
    // Another repository on that host, later in the window: not asked, and said so.
    let more = run(
        job(
            vec![link("github.com", 1), link("github.com", 2)],
            found.cache.clone(),
        ),
        Some(&ask),
        at + 60,
    );
    assert_eq!(ask.asked().len(), 1, "GitHub said it has none left");
    assert_eq!(more.problem, Some(Problem::Limited));
    // Another host is unaffected.
    run(
        job(vec![link("codeberg.org", 3)], found.cache.clone()),
        Some(&ask),
        at + 60,
    );
    assert_eq!(ask.asked().len(), 2);
    // Once the window has reset, GitHub is asked again.
    run(
        job(vec![link("github.com", 2)], found.cache),
        Some(&ask),
        at + 601,
    );
    assert_eq!(ask.asked().len(), 3);
}

#[test]
fn a_host_with_fewer_left_than_the_budget_is_asked_that_many_times() {
    let at = now();
    let mut cache = Cache::default();
    cache.hosts.insert(
        "github.com".into(),
        Window {
            remaining: Some(2),
            reset: at + 600,
        },
    );
    let ask = Canned::new();
    let many: Vec<_> = (0..6).map(|n| link("github.com", n)).collect();
    run(job(many, cache), Some(&ask), at);
    assert_eq!(ask.asked().len(), 2);
}

#[test]
fn forty_requests_an_hour_across_all_hosts() {
    let at = now();
    let hosts = ["github.com", "gitlab.com", "codeberg.org"];
    let many: Vec<_> = (0..60).map(|n| link(hosts[n % 3], n)).collect();
    let ask = Canned::new();
    let found = run(job(many.clone(), Cache::default()), Some(&ask), at);
    assert_eq!(ask.asked().len(), RELEASE_BUDGET);
    assert_eq!(found.cache.asked.len(), RELEASE_BUDGET);
    assert_eq!(found.problem, Some(Problem::Limited));
    // The same hour: nothing more. An hour on: the budget is back.
    run(job(many.clone(), found.cache.clone()), Some(&ask), at + 60);
    assert_eq!(ask.asked().len(), RELEASE_BUDGET);
    let mut later = found.cache;
    later.bound();
    let ask = Canned::new();
    run(job(many, later), Some(&ask), at + HOUR + 1);
    assert!(!ask.asked().is_empty());
}

#[test]
fn a_host_that_cant_be_reached_or_refuses_is_noted_and_not_kept_as_asked() {
    let at = now();
    let offline = Canned {
        offline: true,
        ..Canned::new()
    };
    let found = run(
        job(vec![link("github.com", 1)], Cache::default()),
        Some(&offline),
        at,
    );
    assert_eq!(found.problem, Some(Problem::Offline));
    assert!(
        found.cache.repos.is_empty(),
        "so it is asked again next time"
    );
    let refusing = Canned {
        refuse: true,
        ..Canned::new()
    };
    let found = run(
        job(vec![link("gitlab.com", 1)], Cache::default()),
        Some(&refusing),
        at,
    );
    assert_eq!(found.problem, Some(Problem::Limited));
    assert_eq!(found.cache.hosts["gitlab.com"].remaining, Some(0));
    assert!(found.cache.repos.is_empty());
}

#[test]
fn about_links_are_asked_about_only_with_their_switch() {
    let ask = Arc::new(Canned::new());
    let (_dir, mut app) = app(Some(ask.clone()));
    app.apply(&Action::HubGitReleases { on: true }).unwrap();
    let names = |app: &App| -> Vec<String> {
        let mut found: Vec<_> = candidates(app, None)
            .into_iter()
            .map(|c| c.package)
            .collect();
        found.sort();
        found
    };
    assert_eq!(names(&app), ["test.garden", "test.tools"]);
    let said = app
        .run(&Action::HubGitReleasesWorkshop { on: true })
        .unwrap();
    assert_eq!(said, "Workshop mods that link to Git are asked about too");
    assert_eq!(
        names(&app),
        ["test.garden", "test.linked", "test.tools"],
        "a Steam link is never a repository"
    );
    refresh_now(&mut app);
    assert!(
        ask.asked()
            .contains(&"gitlab.com/example/linked".to_string())
    );
    let linked = releases(&app)
        .into_iter()
        .find(|i| i.mod_key.as_deref() == Some("test.linked"))
        .unwrap();
    assert_eq!(
        linked.state,
        State::Info,
        "no checkout, so nothing to compare"
    );
    assert!(!linked.acts.contains(&Act::Update));
    app.apply(&Action::HubGitReleasesWorkshop { on: false })
        .unwrap();
    assert_eq!(names(&app), ["test.garden", "test.tools"]);
}

#[test]
fn the_switches_are_actions_kept_in_prefs_and_turning_off_stops_the_asking() {
    let ask = Arc::new(Canned::new());
    let (_dir, mut app) = app(Some(ask.clone()));
    assert!(!app.settings.prefs.git_releases && !app.settings.prefs.git_releases_workshop);
    app.apply(&Action::HubGitReleases { on: true }).unwrap();
    app.apply(&Action::HubGitReleasesWorkshop { on: true })
        .unwrap();
    assert!(app.settings.prefs.git_releases && app.settings.prefs.git_releases_workshop);
    let said = app.run(&Action::HubGitReleases { on: false }).unwrap();
    assert_eq!(said, "Releases are no longer asked about");
    refresh_now(&mut app);
    assert!(ask.asked().is_empty());
    assert_eq!(
        super::super::describe(&app)["releases"]["on"],
        serde_json::json!(false)
    );
}

#[test]
fn headless_runs_never_ask_the_network() {
    let (_dir, mut app) = app(None);
    app.apply(&Action::HubGitReleases { on: true }).unwrap();
    attach(&mut app, true);
    assert!(app.hub.releases.ask.is_none());
    refresh_now(&mut app);
    assert!(releases(&app).is_empty());
    attach(&mut app, false);
    assert!(app.hub.releases.ask.is_some(), "a window with a game does");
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

#[test]
fn a_tag_in_head_is_installed_a_tag_beyond_it_is_pending() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Tools");
    about(&folder, "test.tools", None);
    git(&folder, &["init", "-q", "-b", "main"]);
    git(
        &folder,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/tools.git",
        ],
    );
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-q", "-m", "First"]);
    git(&folder, &["tag", "v1"]);
    git(&folder, &["commit", "-q", "--allow-empty", "-m", "Second"]);
    git(&folder, &["tag", "v2"]);
    git(&folder, &["checkout", "-q", "HEAD~1"]);
    let held = |tag: &str, age: u64| Held {
        id: format!("release:github.com/example/tools:{tag}"),
        key: "github.com/example/tools".into(),
        tag: tag.into(),
        time: now() - age * DAY,
    };
    let candidate = Candidate {
        path: Some(folder.clone()),
        link: None,
        package: "test.tools".into(),
    };
    let found = run(
        Job {
            candidates: vec![candidate],
            held: vec![held("v2", 1), held("v1", 5), held("v0", 9)],
            cache: Cache::default(),
            asking: false,
            whole: false,
        },
        None,
        now(),
    );
    let state = |tag: &str| found.states[&format!("release:github.com/example/tools:{tag}")];
    assert_eq!(state("v1"), State::Installed);
    assert_eq!(state("v2"), State::Pending);
    assert_eq!(
        state("v0"),
        State::Info,
        "never fetched, and not the newest"
    );
    assert!(found.cache.asked.is_empty(), "looking at tags asks nobody");
}

#[test]
fn the_hubs_update_button_on_a_release_needs_a_pending_checkout() {
    let (_dir, mut app) = app(None);
    let item = Item {
        id: "release:github.com/example/tools:v9".into(),
        source: Source::Release,
        mod_key: Some("test.tools".into()),
        time: now(),
        added: now(),
        title: "v9".into(),
        body: String::new(),
        link: None,
        state: State::Info,
        acts: vec![Act::Update],
        changes: Vec::new(),
        git: None,
    };
    app.hub.items.push(item.clone());
    let said = app.run(&Action::HubUpdate { id: item.id }).unwrap_err();
    assert_eq!(said, "This news item has no update waiting");
}
