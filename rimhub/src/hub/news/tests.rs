use super::*;
use crate::app::Action;
use std::sync::Mutex;

const DAY: u64 = 86_400;

/// Steam's news API as a table: the same answer every time, and every address asked remembered.
struct Canned {
    asked: Mutex<Vec<String>>,
    answer: Result<String, ()>,
}

impl Canned {
    fn new(answer: Result<String, ()>) -> Arc<Self> {
        Arc::new(Self {
            asked: Mutex::default(),
            answer,
        })
    }

    fn count(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl Ask for Canned {
    fn news(&self) -> Result<String, ()> {
        // What the real asker sends is `url()` and nothing else: no header, no key.
        self.asked.lock().unwrap().push(url());
        self.answer.clone()
    }
}

fn canned_json() -> String {
    let at = now();
    serde_json::json!({"appnews": {"appid": 294100, "count": 3, "newsitems": [
        {"gid": "5001", "title": "Patch 1.6.9999 released", "url": "https://example.invalid/news/5001",
         "is_external_url": true, "author": "Someone", "feedlabel": "Community Announcements",
         "date": at - 2 * 3600, "feedname": "steam_community_announcements",
         "contents": "[h1]Patch[/h1]\n[b]Fixes[/b] for [url=https://example.invalid/x]the thing[/url].\n[img]{STEAM_CLAN_IMAGE}/1/a.png[/img]"},
        {"gid": "5000", "title": "  An older word  ", "url": "https://example.invalid/news/5000",
         "date": at - 30 * DAY, "contents": "Old news."},
        {"gid": "not-a-number", "title": "Bad id", "url": "https://example.invalid", "date": at, "contents": ""},
        {"gid": "5002", "title": "Odd link", "url": "javascript:alert(1)", "date": at - 3 * DAY, "contents": ""}
    ]}})
    .to_string()
}

fn app(ask: Option<Arc<Canned>>) -> App {
    let mut app = App::with(crate::model::Mods::new(Vec::new(), Vec::new()), "test");
    app.hub.news.ask = ask.map(|a| a as Arc<dyn Ask>);
    app
}

fn news(app: &App) -> Vec<&Item> {
    app.hub
        .items
        .iter()
        .filter(|i| i.source == Source::RimWorld)
        .collect()
}

#[test]
fn canned_news_becomes_plain_items_with_no_mod() {
    let items = parse(&canned_json()).unwrap();
    let ids: Vec<_> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        ["news:5001", "news:5002", "news:5000"],
        "newest first; an id that isn't digits is dropped"
    );
    let first = &items[0];
    assert_eq!(first.source, Source::RimWorld);
    assert_eq!(first.mod_key, None);
    assert_eq!(first.title, "Patch 1.6.9999 released");
    assert_eq!(
        first.link.as_deref(),
        Some("https://example.invalid/news/5001")
    );
    assert_eq!(
        first.acts,
        [Act::Open("https://example.invalid/news/5001".into())]
    );
    assert!(
        !first.body.contains('[') && !first.body.contains("STEAM_CLAN_IMAGE"),
        "BBCode is read, not shown: {:?}",
        first.body
    );
    assert!(first.body.contains("Fixes") && first.body.contains("the thing"));
    assert_eq!(items[2].title, "An older word");
    assert_eq!(items[1].link, None, "only web links are kept");
    assert!(parse("<html>nope</html>").is_none());
    assert!(parse("{\"appnews\":{}}").is_none());
}

#[test]
fn the_request_is_keyless_and_names_the_game_and_the_feed() {
    let url = url();
    assert!(url.starts_with("https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/?"));
    for part in [
        "appid=294100",
        "count=5",
        "maxlength=600",
        "feeds=steam_community_announcements",
    ] {
        assert!(url.contains(part), "{url}");
    }
    assert!(
        !url.to_lowercase().contains("key"),
        "the Steam key is never sent: {url}"
    );
    // The asker takes no argument, so a key can't reach it even by mistake.
    let ask = Canned::new(Ok(canned_json()));
    let mut app = app(Some(ask.clone()));
    app.settings.prefs.rimworld_news = true;
    refresh(&mut app, None).unwrap();
    assert!(ask.asked.lock().unwrap().iter().all(|u| !u.contains("key")));
}

#[test]
fn nothing_is_asked_while_the_switch_is_off_and_it_is_off_by_default() {
    let ask = Canned::new(Ok(canned_json()));
    let mut app = app(Some(ask.clone()));
    assert!(!app.settings.prefs.rimworld_news);
    assert_eq!(refresh(&mut app, None).unwrap(), None);
    app.apply(&Action::HubRefresh { name: None }).ok();
    // The start's own schedule too.
    app.hub.news.auto = Auto::Waiting(Instant::now());
    poll(&mut app);
    assert_eq!(ask.count(), 0);
    assert!(news(&app).is_empty());

    let said = app.run(&Action::HubNews { on: true }).unwrap();
    assert_eq!(said, "RimWorld's own news is shown");
    assert!(app.settings.prefs.rimworld_news);
    app.apply(&Action::HubRefresh { name: None }).unwrap();
    assert_eq!(ask.count(), 1);
    assert_eq!(news(&app).len(), 3);

    let said = app.run(&Action::HubNews { on: false }).unwrap();
    assert_eq!(said, "RimWorld's own news is no longer asked for");
    assert!(!app.settings.prefs.rimworld_news);
}

#[test]
fn it_is_asked_once_in_24_hours_on_refresh_and_on_start() {
    let ask = Canned::new(Ok(canned_json()));
    let mut app = app(Some(ask.clone()));
    app.settings.prefs.rimworld_news = true;
    refresh(&mut app, None).unwrap();
    assert_eq!(ask.count(), 1);
    let asked = app.hub.fetch.news_asked;
    assert!(asked > 0, "the time is kept for fetch.json");

    // Again at once, and 23 hours on: no.
    assert_eq!(refresh(&mut app, None).unwrap(), None);
    app.hub.fetch.news_asked = now() - 23 * 3600;
    assert_eq!(refresh(&mut app, None).unwrap(), None);
    app.hub.news.auto = Auto::Waiting(Instant::now());
    poll(&mut app);
    assert_eq!(ask.count(), 1);

    // A day on: both ways ask.
    app.hub.fetch.news_asked = now() - 24 * 3600;
    refresh(&mut app, None).unwrap();
    assert_eq!(ask.count(), 2);
    app.hub.fetch.news_asked = now() - 25 * 3600;
    app.hub.news.auto = Auto::Waiting(Instant::now());
    poll(&mut app);
    assert_eq!(ask.count(), 3);
    assert_eq!(news(&app).len(), 3, "the same items are not added twice");
}

#[test]
fn the_start_waits_before_asking() {
    let ask = Canned::new(Ok(canned_json()));
    let mut app = app(Some(ask.clone()));
    app.settings.prefs.rimworld_news = true;
    poll(&mut app);
    assert_eq!(ask.count(), 0, "not in the first moments");
    assert!(matches!(app.hub.news.auto, Auto::Waiting(_)));
}

#[test]
fn news_older_than_a_week_arrives_read_and_a_failed_ask_is_not_counted() {
    let ask = Canned::new(Ok(canned_json()));
    let mut app = app(Some(ask));
    app.settings.prefs.rimworld_news = true;
    app.hub.seen.read_before = now() - 7 * DAY;
    refresh(&mut app, None).unwrap();
    let unread: Vec<_> = news(&app)
        .into_iter()
        .filter(|i| app.hub.is_unread(i))
        .map(|i| i.id.as_str())
        .collect();
    assert_eq!(unread, ["news:5001", "news:5002"]);

    let down = Canned::new(Err(()));
    let mut app = self::app(Some(down.clone()));
    app.settings.prefs.rimworld_news = true;
    refresh(&mut app, None).unwrap();
    assert_eq!(app.hub.fetch.news_asked, 0, "tried again next time");
    assert_eq!(app.notice, "Can't reach Steam right now");
    assert!(news(&app).is_empty());
    refresh(&mut app, None).unwrap();
    assert_eq!(down.count(), 2);
}

#[test]
fn headless_runs_never_ask_the_network() {
    let mut app = app(None);
    app.settings.prefs.rimworld_news = true;
    attach(&mut app, true);
    assert!(app.hub.news.ask.is_none());
    assert_eq!(refresh(&mut app, None).unwrap(), None);
    // A window without a game (made-up mods) doesn't either.
    attach(&mut app, false);
    assert!(app.hub.news.ask.is_none());
}

#[test]
fn a_filter_that_hides_rimworld_news_or_a_named_mod_does_not_ask() {
    let ask = Canned::new(Ok(canned_json()));
    let mut app = app(Some(ask.clone()));
    app.settings.prefs.rimworld_news = true;
    assert_eq!(refresh(&mut app, Some("Some Mod")).unwrap(), None);
    app.hub.view.sources = vec![Source::Steam];
    assert_eq!(refresh(&mut app, None).unwrap(), None);
    assert_eq!(ask.count(), 0);
}

#[test]
fn a_refresh_while_a_request_is_in_flight_asks_once_and_a_future_time_is_due() {
    let ask = Canned::new(Ok(canned_json()));
    let mut app = app(Some(ask.clone()));
    app.settings.prefs.rimworld_news = true;
    app.hub.news.request = true;
    assert_eq!(refresh(&mut app, None).unwrap(), None, "already asked for");
    poll(&mut app);
    assert_eq!(ask.count(), 1);
    // The clock went back: a kept time in the future doesn't hold the news off.
    app.hub.fetch.news_asked = now() + 5 * DAY;
    assert!(due(&app));
    // A request that waited behind another finds the day's ask made and drops out.
    app.hub.fetch.news_asked = now();
    app.hub.news.request = true;
    poll(&mut app);
    assert_eq!(ask.count(), 1);
}

#[test]
fn an_announcement_without_a_title_is_called_rimworld_news() {
    let json = serde_json::json!({"appnews": {"newsitems": [
        {"gid": "7", "title": "  ", "url": "https://example.invalid", "date": 5, "contents": "x"}
    ]}})
    .to_string();
    assert_eq!(parse(&json).unwrap()[0].title(), "RimWorld news");
}
