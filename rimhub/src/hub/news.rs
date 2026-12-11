//! RimWorld's own news (opt-in): Ludeon's Steam announcements, shown in the hub with a
//! "RimWorld" badge and no mod icon.
//!
//! Off until the player turns on "RimWorld news". Then one keyless request to Steam's news API
//! (`GetNewsForApp`, RimWorld's app id, five items) at most once every 24 hours, on start after
//! `FIRST_WAIT` and when the Hub is refreshed. The Steam Web API key is never sent: nothing here
//! can reach it. When the request was last made is kept in `fetch.json`, so a restart doesn't ask
//! again within the day.
//!
//! The announcements are BBCode written by Ludeon; they are read as plain text through
//! `markup::blocks`, as Workshop notes are. Headless runs and made-up mods never ask the network.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use rimstack_core::base::markup;

use super::{Act, Item, Source, State, now};
use crate::app::App;
use crate::language::tr;

/// RimWorld's Steam app id.
const APP_ID: u32 = 294_100;
/// News is asked for no more often than this.
const EVERY: u64 = 24 * 3600;
const MOST_BODY: usize = 1024;
const MOST_ANSWER: u64 = 256 * 1024;
const FIRST_WAIT: Duration = crate::mod_updates::remote::FIRST_WAIT;

/// The one request this source makes. No key, no account.
pub(super) fn url() -> String {
    format!(
        "https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/?appid={APP_ID}&count=5&maxlength=600&feeds=steam_community_announcements"
    )
}

/// The one call this source makes. A canned one stands in for tests.
pub(super) trait Ask: Send + Sync {
    /// The answer's JSON.
    fn news(&self) -> Result<String, ()>;
}

struct Web;

impl Ask for Web {
    fn news(&self) -> Result<String, ()> {
        let mut answer = super::details::agent().get(url()).call().map_err(|_| ())?;
        answer
            .body_mut()
            .with_config()
            .limit(MOST_ANSWER)
            .read_to_string()
            .map_err(|_| ())
    }
}

/// A real window with a real game gets the network; headless runs and made-up mods don't.
pub fn attach(app: &mut App, headless: bool) {
    if !headless && app.game.is_some() {
        app.hub.news.ask = Some(Arc::new(Web));
    }
}

#[derive(Default)]
pub(super) struct Feed {
    ask: Option<Arc<dyn Ask>>,
    request: bool,
    manual: bool,
    running: Option<Receiver<Found>>,
    pub(super) refreshing: bool,
    auto: Auto,
}

#[derive(Default)]
enum Auto {
    #[default]
    Idle,
    Waiting(Instant),
    Done,
}

impl Feed {
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.request
    }
}

struct Found {
    /// `None` when Steam couldn't be read.
    items: Option<Vec<Item>>,
    at: u64,
}

/// The announcements in an answer, newest first. An answer that isn't the news API's is `None`.
pub(super) fn parse(json: &str) -> Option<Vec<Item>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let list = value.get("appnews")?.get("newsitems")?.as_array()?;
    let mut items: Vec<Item> = list.iter().filter_map(read).collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.time));
    Some(items)
}

fn read(entry: &serde_json::Value) -> Option<Item> {
    let gid = entry.get("gid")?.as_str()?;
    // The id ends up in element keys and files: digits only.
    if gid.is_empty() || gid.len() > 24 || !gid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let text = |name: &str| entry.get(name).and_then(|v| v.as_str()).unwrap_or_default();
    let mut title: String = text("title").trim().chars().take(160).collect();
    if title.is_empty() {
        title = tr("RimWorld news").into();
    }
    let mut body = markup::blocks(text("contents"))
        .iter()
        .map(markup::Block::text)
        .collect::<Vec<_>>()
        .join("\n");
    body.truncate(body.floor_char_boundary(MOST_BODY));
    let link = Some(text("url").to_owned())
        .filter(|l| l.starts_with("https://") || l.starts_with("http://"));
    Some(Item {
        id: format!("news:{gid}"),
        source: Source::RimWorld,
        mod_key: None,
        time: entry.get("date")?.as_u64()?,
        added: 0,
        title,
        body,
        acts: link.iter().cloned().map(Act::Open).collect(),
        link,
        state: State::Info,
        changes: Vec::new(),
        git: None,
    })
}

fn due(app: &App) -> bool {
    let asked = app.hub.fetch.news_asked;
    // A time in the future means the clock went back: ask rather than wait for it to catch up.
    asked > now() || now() - asked >= EVERY
}

/// The Hub's Refresh: reads the news when the switch is on and the day's wait is over.
pub(super) fn refresh(app: &mut App, name: Option<&str>) -> Result<Option<String>, String> {
    if !app.settings.prefs.rimworld_news
        || app.hub.news.ask.is_none()
        || name.is_some()
        || app.hub.news.busy()
        || (!app.hub.view.sources.is_empty() && !app.hub.view.sources.contains(&Source::RimWorld))
        || !due(app)
    {
        return Ok(None);
    }
    app.hub.news.request = true;
    app.hub.news.manual = true;
    app.hub.news.refreshing = true;
    if app.waker.is_none() {
        poll(app);
    }
    Ok(Some(tr("Reading RimWorld news…").into()))
}

/// What the Settings switch does (`Action::HubNews`).
pub(super) fn set_switch(app: &mut App, on: bool) -> String {
    if app.settings.prefs.rimworld_news != on {
        app.settings.prefs.rimworld_news = on;
        app.settings.changed();
    }
    if !on {
        app.hub.news.request = false;
        app.hub.news.refreshing = false;
        app.hub.news.auto = Auto::Idle;
    }
    match on {
        true => tr("RimWorld's own news is shown"),
        false => tr("RimWorld's own news is no longer asked for"),
    }
    .into()
}

pub(super) fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if let Some(rx) = &app.hub.news.running {
        match rx.try_recv() {
            Ok(found) => {
                app.hub.news.running = None;
                land(app, found);
                changed = true;
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                app.hub.news.running = None;
                app.hub.news.refreshing = false;
                changed = true;
            }
        }
    }
    if app.hub.waiting {
        return changed;
    }
    if !(app.settings.prefs.rimworld_news && app.hub.news.ask.is_some()) {
        let feed = &mut app.hub.news;
        feed.request = false;
        feed.refreshing = false;
        feed.auto = Auto::Idle;
        return changed;
    }
    match app.hub.news.auto {
        Auto::Idle => app.hub.news.auto = Auto::Waiting(Instant::now() + FIRST_WAIT),
        Auto::Waiting(at) if Instant::now() >= at => {
            app.hub.news.auto = Auto::Done;
            app.hub.news.request = due(app);
        }
        _ => {}
    }
    if !std::mem::take(&mut app.hub.news.request) || !due(app) {
        app.hub.news.refreshing = false;
        return changed;
    }
    let Some(ask) = app.hub.news.ask.clone() else {
        return changed;
    };
    let (tx, rx) = channel();
    app.hub.news.running = Some(rx);
    let wake = app.waker.clone();
    let locale = crate::language::current_locale();
    let worker = move || {
        crate::language::install(Some(locale));
        let items = ask.news().ok().and_then(|json| parse(&json));
        let _ = tx.send(Found { items, at: now() });
        if let Some(wake) = wake {
            wake();
        }
    };
    // The network never runs on the calling thread: inline only in tests.
    if app.waker.is_some() || !cfg!(test) {
        std::thread::spawn(worker);
    } else {
        worker();
        poll(app);
    }
    true
}

fn land(app: &mut App, found: Found) {
    let manual = std::mem::take(&mut app.hub.news.manual);
    app.hub.news.refreshing = false;
    let Some(items) = found.items else {
        // Not counted as asked, so the next start or Refresh tries again.
        if manual {
            app.notice = tr("Can't reach Steam right now").into();
        }
        return;
    };
    let hub = &mut app.hub;
    hub.fetch.news_asked = found.at;
    // Announcements older than the first-open window arrive read, as history does.
    hub.add_at(items, found.at, true);
    hub.touch();
    hub.save_fetch();
}

/// The Settings switch, for `--describe`.
pub fn describe(app: &App) -> serde_json::Value {
    serde_json::json!({
        "on": app.settings.prefs.rimworld_news,
        "asked": app.hub.fetch.news_asked,
    })
}

#[cfg(test)]
mod tests;
