//! The picture viewer: a mod's pictures large, over the window, one at a time. It opens from
//! the Workshop browser's details (the preview, a screenshot) and from Details' preview of an
//! installed mod. RimStack enlarges one screenshot over its Browse screen and steps through a
//! Workshop mod's pictures in Mod Swipe; this does both in one place.
//!
//! What it shows:
//!
//! - **A Workshop item**: its preview, every screenshot Steam lists (with the key), and the
//!   pictures in its description, in that order (RimStack's Mod Swipe order).
//! - **An installed mod**: its `About/Preview.png` and the other pictures in its `About` folder
//!   (a mod icon, say), listed off the window's thread. A Workshop mod's Workshop pictures can be
//!   added from the viewer: Steam is asked only then.
//!
//! The network is used only for the picture the player steps to, never ahead. Each runs on a
//! thread that wakes the window, landed by `App::poll`, and is kept in the Workshop browser's
//! previews folder (`<data>/RimHub/previews`), trimmed to core's cap as the browser trims it.
//! Pictures already fetched for the details column show at once. Big pictures are decoded by an
//! `Images` of their own, bounded to a few, so they never push the rows' thumbnails out.
//! Made-up mods and items get pictures painted in memory: no network, no disk.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rimstack_core::base::markup::{Piece, pieces};
use rimstack_core::sources::previews;
use rune::Pixels;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::images::{Images, Want};
use crate::layout::Screen;
use crate::workshop::{Mode, Picture};

/// How big pictures are decoded: a 1080p window's worth, never enlarged.
pub const LARGE: Want = Want::Fit(1920, 1080);
/// Big pictures kept decoded at most: the one shown and a few stepped past.
const KEPT_COUNT: usize = 6;
/// About six 1080p pictures.
const KEPT_BYTES: usize = 48 << 20;
/// Pictures one viewer lists at most, as RimStack's Mod Swipe takes 12 of an item's.
pub const MOST: usize = 24;
/// Description pictures read from an item at most.
const IN_TEXT: usize = 12;
/// What a wheel has to turn before it steps: one notch, or a short trackpad swipe.
pub const WHEEL_STEP: f32 = 60.0;
/// The extensions a mod's own picture can have.
const KINDS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "bmp", "webp"];

/// Where the viewer was opened from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The Workshop browser's opened item.
    Workshop,
    /// An installed mod (Details).
    Mod,
}

/// Where a picture is read from.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// On Steam's image hosts: a preview or a screenshot (`previews::fetch`).
    Steam(String),
    /// In a description, from any https host (`previews::fetch_in_text`).
    Text(String),
    /// A mod's own file.
    File(PathBuf),
    /// Painted in memory from this seed: made-up mods and items.
    MadeUp(String),
}

/// How far a picture has come.
#[derive(Clone)]
pub enum Got {
    /// Not asked for yet: nothing is fetched before the player steps to it.
    Waiting,
    Loading,
    Ready(Picture),
    Failed(String),
}

impl Got {
    pub fn said(&self) -> &'static str {
        match self {
            Got::Waiting => "waiting",
            Got::Loading => "loading",
            Got::Ready(_) => "ready",
            Got::Failed(_) => "failed",
        }
    }
}

#[derive(Clone)]
pub struct Item {
    /// "Preview", "Screenshot 2", "From the description 1", a file's name.
    pub label: String,
    pub place: Place,
    pub got: Got,
}

impl Item {
    fn new(label: impl Into<String>, place: Place) -> Item {
        Item {
            label: label.into(),
            place,
            got: Got::Waiting,
        }
    }
}

/// An installed Workshop mod's Workshop pictures: offered, being asked for, added.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Extra {
    None,
    Offered,
    Asking,
    Added(usize),
    Failed(String),
}

pub struct Open {
    pub source: Source,
    /// The mod's or the item's name.
    pub title: String,
    pub items: Vec<Item>,
    pub at: usize,
    /// The mod shown (an installed mod).
    pub uid: Option<u32>,
    /// The Workshop id whose pictures can be added (an installed Workshop mod).
    pub workshop: Option<String>,
    pub extra: Extra,
    /// The mod's `About` folder is being listed.
    pub listing: bool,
    generation: u64,
}

enum Msg {
    Loaded {
        generation: u64,
        place: Place,
        got: Result<PathBuf, String>,
    },
    Listed {
        generation: u64,
        files: Vec<PathBuf>,
    },
    Workshop {
        generation: u64,
        found: Result<Vec<Item>, String>,
    },
}

pub struct Gallery {
    pub open: Option<Open>,
    /// Big pictures, decoded on their own workers and bounded on their own.
    pub images: Images,
    /// The wheel turned since the last step: view state, as a drag's offset is.
    pub wheel: f32,
    generation: u64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for Gallery {
    fn default() -> Self {
        let (tx, rx) = channel();
        Gallery {
            open: None,
            images: Images::bounded(KEPT_COUNT, KEPT_BYTES),
            wheel: 0.0,
            generation: 0,
            tx,
            rx,
        }
    }
}

impl Gallery {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The picture showing, when the viewer is open.
    pub fn current(&self) -> Option<&Item> {
        let o = self.open.as_ref()?;
        o.items.get(o.at)
    }
}

/// A made-up picture: a sky in the hue the seed picks, a sun, and hills, so steps between two
/// can be told apart in a snapshot.
pub fn painted(seed: &str) -> Pixels {
    let hash = seed.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    let hue = (hash % 360) as f32;
    let (w, h) = (320u32, 180u32);
    let sun = (
        40.0 + (hash >> 12) as f32 % 240.0,
        30.0 + (hash >> 24) as f32 % 50.0,
    );
    let hill = |x: f32, at: f32, lift: f32| at - lift * ((x / 37.0 + at).sin() * 0.5 + 0.5);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let t = fy / h as f32;
            let colour = if fy > hill(fx, 150.0, 18.0) {
                hsl(hue + 150.0, 0.3, 0.2)
            } else if fy > hill(fx * 0.6, 125.0, 30.0) {
                hsl(hue + 120.0, 0.28, 0.3)
            } else if ((fx - sun.0).powi(2) + (fy - sun.1).powi(2)).sqrt() < 18.0 {
                hsl(hue + 40.0, 0.7, 0.78)
            } else {
                hsl(hue + t * 30.0, 0.45, 0.62 - t * 0.25)
            };
            rgba.extend(colour);
            rgba.push(255);
        }
    }
    Pixels::from_rgba(w, h, rgba)
}

fn hsl(hue: f32, sat: f32, light: f32) -> [u8; 3] {
    let hue = hue.rem_euclid(360.0);
    let c = (1.0 - (2.0 * light - 1.0).abs()) * sat;
    let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (hue / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = light - c / 2.0;
    [r + m, g + m, b + m].map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8)
}

/// On a thread that wakes the window, or in place headless, landed at once.
fn run_job(s: &mut App, job: impl FnOnce(Sender<Msg>) + Send + 'static) {
    let tx = s.gallery.tx.clone();
    match s.waker.clone() {
        Some(waker) => {
            let locale = crate::language::current_locale();
            std::thread::spawn(move || {
                crate::language::install(Some(locale));
                job(tx);
                waker();
            });
        }
        None => {
            job(tx);
            poll(s);
        }
    }
}

/// Called from `App::poll`.
pub fn poll(s: &mut App) -> bool {
    let mut any = false;
    while let Ok(msg) = s.gallery.rx.try_recv() {
        land(s, msg);
        any = true;
    }
    any
}

fn land(s: &mut App, msg: Msg) {
    let Some(o) = s.gallery.open.as_mut() else {
        return;
    };
    match msg {
        Msg::Loaded {
            generation,
            place,
            got,
        } if generation == o.generation => {
            for item in o.items.iter_mut().filter(|i| i.place == place) {
                item.got = match &got {
                    Ok(path) => Got::Ready(Picture::File(path.clone())),
                    Err(why) => Got::Failed(why.clone()),
                };
            }
        }
        Msg::Listed { generation, files } if generation == o.generation => {
            o.listing = false;
            for file in files {
                if o.items.len() >= MOST {
                    break;
                }
                let label = file
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let mut item = Item::new(label, Place::File(file.clone()));
                // A file on the disk is decoded by the viewer's own workers: nothing to fetch.
                item.got = Got::Ready(Picture::File(file));
                o.items.push(item);
            }
        }
        Msg::Workshop { generation, found } if generation == o.generation => match found {
            Ok(items) => {
                let before = o.items.len();
                for item in items {
                    let known = o.items.iter().any(|i| i.place == item.place);
                    if !known && o.items.len() < MOST {
                        o.items.push(item);
                    }
                }
                let added = o.items.len() - before;
                o.extra = Extra::Added(added);
                if added > 0 {
                    o.at = before;
                }
                s.notice = match added {
                    0 => crate::language::tr("The Workshop has no other pictures of it").into(),
                    n => crate::tr_n!(n, "Added {} Workshop picture", "Added {} Workshop pictures"),
                };
                want_current(s);
            }
            Err(why) => {
                o.extra = Extra::Failed(why.clone());
                s.notice = why;
            }
        },
        _ => {}
    }
}

/// The Workshop item's pictures, in RimStack's Mod Swipe order, and those the details column
/// already fetched marked ready.
fn workshop_items(s: &App) -> Result<(String, Vec<Item>), String> {
    let w = &s.workshop;
    let shown = w.shown.as_ref().ok_or(crate::language::tr(
        "Open a Workshop item first: its pictures show in the viewer",
    ))?;
    let made_up = w.is_made_up();
    let mut items = Vec::new();
    match (made_up, shown.preview_url.is_empty()) {
        // The details column paints a made-up item's preview from its id.
        (true, true) => items.push(Item::new("Preview", Place::MadeUp(shown.id.clone()))),
        (_, false) => items.push(Item::new(
            "Preview",
            Place::Steam(shown.preview_url.clone()),
        )),
        (false, true) => {}
    }
    for (n, url) in shown.screenshot_urls.iter().enumerate() {
        items.push(Item::new(
            crate::tr!("Screenshot {}", n + 1),
            Place::Steam(url.clone()),
        ));
    }
    items.extend(text_items(&shown.description));
    dedupe(&mut items);
    items.truncate(MOST);
    for item in &mut items {
        let known = match &item.place {
            Place::MadeUp(id) if *id == shown.id => w.hero.clone(),
            Place::Steam(url) | Place::Text(url) if made_up => w
                .shot_urls
                .iter()
                .position(|u| u == url)
                .and_then(|at| w.shots.get(at).cloned()),
            Place::Steam(url) if *url == shown.preview_url => w.hero.clone(),
            Place::Steam(url) => w
                .shot_urls
                .iter()
                .position(|u| u == url)
                .and_then(|at| w.shots.get(at).cloned()),
            _ => None,
        };
        if let Some(picture) = known {
            item.got = Got::Ready(picture);
        }
    }
    Ok((shown.title.clone(), items))
}

/// The pictures in a description (BBCode), labelled in order.
fn text_items(description: &str) -> Vec<Item> {
    pieces(description, IN_TEXT)
        .into_iter()
        .filter_map(|p| match p {
            Piece::Image(url) => Some(url),
            Piece::Text(_) => None,
        })
        .enumerate()
        .map(|(n, url)| {
            let place = match previews::is_steam_image(&url) {
                true => Place::Steam(url),
                false => Place::Text(url),
            };
            Item::new(crate::tr!("From the description {}", n + 1), place)
        })
        .collect()
}

fn dedupe(items: &mut Vec<Item>) {
    let mut seen: Vec<Place> = Vec::new();
    items.retain(|i| {
        let new = !seen.contains(&i.place);
        seen.push(i.place.clone());
        new
    });
}

/// An installed mod's preview; the rest of its `About` folder is listed on a thread.
fn mod_items(s: &App, uid: u32) -> Result<(String, Vec<Item>, Option<PathBuf>), String> {
    let m = s
        .mods
        .get(uid)
        .ok_or(crate::language::tr("That mod isn't known"))?;
    let name = m.name.clone();
    if s.game.is_none() {
        // Made-up mods: a painted preview and a second picture, as many mods ship an icon.
        let items = vec![
            Item::new("Preview", Place::MadeUp(format!("{name} preview"))),
            Item::new("ModIcon.png", Place::MadeUp(format!("{name} icon"))),
        ];
        return Ok((name, items, None));
    }
    let info = s.info(uid).unwrap_or_default();
    let mut items = Vec::new();
    if let Some(preview) = &info.preview {
        let mut item = Item::new("Preview", Place::File(preview.clone()));
        item.got = Got::Ready(Picture::File(preview.clone()));
        items.push(item);
    }
    let about = info.folder.map(|f| f.join("About"));
    if items.is_empty() && about.is_none() {
        return Err(crate::tr!("{} has no pictures", name));
    }
    Ok((name, items, about))
}

/// The pictures in a mod's `About` folder other than its preview, by name. Blocks on the disk.
fn list_about(about: &Path, preview: Option<&Path>) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(about)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && Some(p.as_path()) != preview)
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| KINDS.contains(&e.to_ascii_lowercase().as_str()))
        })
        .filter(|p| {
            // `Preview.png` is listed first already, whatever its case.
            !p.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("preview"))
        })
        .collect();
    files.sort();
    files.truncate(MOST);
    files
}

/// Starts loading the picture showing, when it's waiting. Nothing else is fetched.
fn want_current(s: &mut App) {
    let made_up = match s.gallery.open.as_ref().map(|o| o.source) {
        Some(Source::Workshop) => s.workshop.is_made_up(),
        Some(Source::Mod) => s.game.is_none(),
        None => return,
    };
    let dir = s.workshop.previews_dir();
    let Some(o) = s.gallery.open.as_mut() else {
        return;
    };
    let generation = o.generation;
    let Some(item) = o.items.get_mut(o.at) else {
        return;
    };
    if !matches!(item.got, Got::Waiting) {
        return;
    }
    let place = item.place.clone();
    match &place {
        Place::File(path) => item.got = Got::Ready(Picture::File(path.clone())),
        Place::MadeUp(seed) => item.got = Got::Ready(Picture::Painted(painted(seed))),
        Place::Steam(url) | Place::Text(url) if made_up => {
            item.got = Got::Ready(Picture::Painted(painted(url)))
        }
        Place::Steam(_) | Place::Text(_) => {
            let Some(dir) = dir else {
                item.got = Got::Failed(
                    crate::language::tr(
                        "There's no folder to keep pictures in, so none are fetched",
                    )
                    .into(),
                );
                return;
            };
            item.got = Got::Loading;
            run_job(s, move |tx| {
                let got = fetch(&place, &dir);
                let _ = tx.send(Msg::Loaded {
                    generation,
                    place,
                    got,
                });
            });
        }
    }
}

/// Blocks on the network the first time, the disk after: never on the window's thread.
fn fetch(place: &Place, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let got = match place {
        Place::Steam(url) => previews::fetch(url, dir),
        Place::Text(url) => previews::fetch_in_text(url, dir),
        _ => return Err(crate::language::tr("Not a picture to fetch").into()),
    };
    previews::trim(dir, previews::CACHE_CAP);
    got.map_err(|e| crate::tr!("The picture didn't load: {}", e))
}

fn open(
    s: &mut App,
    source: Source,
    index: usize,
    name: &Option<String>,
) -> Result<String, String> {
    let (title, items, uid, about, workshop) = match source {
        Source::Workshop => {
            if !matches!(name.as_deref().map(str::trim), None | Some("")) {
                return Err(crate::language::tr(
                    "The Workshop's pictures are the opened item's: leave out name",
                )
                .into());
            }
            let (title, items) = workshop_items(s)?;
            (title, items, None, None, None)
        }
        Source::Mod => {
            let uid = match name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                Some(n) => s
                    .find(n)
                    .ok_or_else(|| crate::tr!("no mod is named {}", format!("{n:?}")))?,
                None => s
                    .selected
                    .ok_or(crate::language::tr("Select a mod first"))?,
            };
            let (title, items, about) = mod_items(s, uid)?;
            let workshop = match s.game.is_none() {
                // Made-up mods stand for Workshop mods: their "Workshop pictures" are painted.
                true => Some(format!("#{uid}")),
                false => s
                    .info(uid)
                    .and_then(|i| i.workshop)
                    .filter(|w| !w.is_empty()),
            };
            (title, items, Some(uid), about, workshop)
        }
    };
    let preview = items.first().and_then(|i| match &i.place {
        Place::File(p) => Some(p.clone()),
        _ => None,
    });
    if items.is_empty() && about.is_none() {
        return Err(crate::tr!("{} has no pictures", title));
    }
    let n = items.len();
    if n > 0 && index >= n {
        return Err(crate::tr_count!(
            n,
            "{} has {} picture: number them from 0",
            "{} has {} pictures: number them from 0",
            title,
            n
        ));
    }
    let g = &mut s.gallery;
    g.generation += 1;
    g.wheel = 0.0;
    let generation = g.generation;
    g.open = Some(Open {
        source,
        title: title.clone(),
        items,
        at: index.min(n.saturating_sub(1)),
        uid,
        extra: match workshop {
            Some(_) => Extra::Offered,
            None => Extra::None,
        },
        workshop,
        listing: about.is_some(),
        generation,
    });
    if let Some(about) = about {
        run_job(s, move |tx| {
            let files = list_about(&about, preview.as_deref());
            let _ = tx.send(Msg::Listed { generation, files });
        });
    }
    want_current(s);
    Ok(said(s))
}

/// "Iron Harmony: Screenshot 2 (3 of 5)".
fn said(s: &App) -> String {
    let Some(o) = &s.gallery.open else {
        return "Closed the pictures".into();
    };
    match o.items.get(o.at) {
        Some(item) => crate::tr!(
            "{}: {} ({} of {})",
            o.title,
            item.label,
            o.at + 1,
            o.items.len()
        ),
        None => crate::tr!("Looking for {}'s pictures…", o.title),
    }
}

/// Asks Steam for an installed Workshop mod's pictures (preview, screenshots with the key, the
/// description's) and adds those the viewer doesn't show yet. Only when the player asks.
fn add_workshop(s: &mut App) -> Result<String, String> {
    let o = s
        .gallery
        .open
        .as_ref()
        .ok_or(crate::language::tr("Open a mod's pictures first"))?;
    let id = o
        .workshop
        .clone()
        .ok_or_else(|| crate::tr!("{} isn't from the Steam Workshop", o.title))?;
    match &o.extra {
        Extra::Asking => return Err(crate::language::tr("Already asking the Workshop").into()),
        Extra::Added(_) => {
            return Err(crate::language::tr("Its Workshop pictures are added already").into());
        }
        _ => {}
    }
    let generation = o.generation;
    let title = o.title.clone();
    if s.game.is_none() {
        // Made-up: three painted "screenshots", nothing asked of anyone.
        let found = Ok((1..=3)
            .map(|n| {
                Item::new(
                    crate::tr!("Workshop screenshot {}", n),
                    Place::MadeUp(format!("{id} shot {n}")),
                )
            })
            .collect());
        if let Some(o) = s.gallery.open.as_mut() {
            o.extra = Extra::Asking;
        }
        run_job(s, move |tx| {
            let _ = tx.send(Msg::Workshop { generation, found });
        });
        return Ok(said(s));
    }
    if !matches!(s.workshop.mode, Mode::Window { .. }) {
        return Err(crate::language::tr("Workshop pictures are fetched only in the window").into());
    }
    let source = s.workshop.source();
    if let Some(o) = s.gallery.open.as_mut() {
        o.extra = Extra::Asking;
    }
    run_job(s, move |tx| {
        let details = match &source {
            Some(source) => source.details(std::slice::from_ref(&id)),
            // No database or key yet: Steam's public details answer without either.
            None => rimstack_core::rimworld::workshop::fetch_details(std::slice::from_ref(&id)),
        };
        let found = details
            .map_err(|e| crate::tr!("The Workshop couldn't be asked: {}", e))
            .and_then(|found| {
                let d = found
                    .into_iter()
                    .find(|d| d.id == id)
                    .ok_or(crate::language::tr("The Workshop doesn't know this mod"))?;
                let mut items = Vec::new();
                if !d.preview_url.is_empty() {
                    items.push(Item::new("Workshop preview", Place::Steam(d.preview_url)));
                }
                for (n, url) in d.screenshots.into_iter().enumerate() {
                    items.push(Item::new(
                        crate::tr!("Workshop screenshot {}", n + 1),
                        Place::Steam(url),
                    ));
                }
                items.extend(text_items(&d.description));
                dedupe(&mut items);
                Ok(items)
            });
        let _ = tx.send(Msg::Workshop { generation, found });
    });
    if s.gallery
        .open
        .as_ref()
        .is_some_and(|open| matches!(open.extra, Extra::Asking))
    {
        Ok(crate::tr!("Asking the Workshop for {}'s pictures…", title))
    } else {
        // Startup actions can finish the request before the window has a waker.
        Ok(s.notice.clone())
    }
}

/// Handles the viewer's actions for `App::run`.
pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::GalleryOpen {
            source,
            index,
            name,
        } => {
            if *source == Source::Workshop && s.screen != Screen::Workshop {
                return Err(crate::language::tr(
                    "The Workshop's pictures open from the Workshop browser",
                )
                .into());
            }
            open(s, *source, *index, name)
        }
        Action::GalleryStep { by } => {
            let o = s
                .gallery
                .open
                .as_mut()
                .ok_or(crate::language::tr("No pictures are open"))?;
            let n = o.items.len();
            if n == 0 {
                return Err(
                    crate::language::tr("There are no pictures to step through yet").into(),
                );
            }
            o.at = (o.at as i64 + i64::from(*by)).rem_euclid(n as i64) as usize;
            want_current(s);
            Ok(said(s))
        }
        Action::GalleryGo { index } => {
            let o = s
                .gallery
                .open
                .as_mut()
                .ok_or(crate::language::tr("No pictures are open"))?;
            let n = o.items.len();
            if *index >= n {
                return Err(crate::tr_n!(
                    n,
                    "There is {} picture: number them from 0",
                    "There are {} pictures: number them from 0"
                ));
            }
            o.at = *index;
            // Going to a picture that failed tries it again.
            if let Got::Failed(_) = o.items[*index].got {
                o.items[*index].got = Got::Waiting;
            }
            want_current(s);
            Ok(said(s))
        }
        Action::GalleryWorkshop => add_workshop(s),
        Action::GalleryClose => {
            if s.gallery.open.take().is_none() {
                return Err(crate::language::tr("No pictures are open").into());
            }
            s.gallery.wheel = 0.0;
            Ok(crate::language::tr("Closed the pictures").into())
        }
        _ => Err(crate::language::tr("Not a picture viewer action").into()),
    }
}

/// The viewer in `--describe`.
pub fn describe(s: &App) -> serde_json::Value {
    let Some(o) = &s.gallery.open else {
        return serde_json::Value::Null;
    };
    serde_json::json!({
        "source": o.source,
        "title": o.title,
        "at": o.at,
        "count": o.items.len(),
        "uid": o.uid,
        "workshop": o.workshop,
        "extra": o.extra,
        "listing": o.listing,
        "items": o.items.iter().map(|i| serde_json::json!({
            "label": i.label,
            "state": i.got.said(),
            "problem": match &i.got { Got::Failed(why) => Some(why.as_str()), _ => None },
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests;
