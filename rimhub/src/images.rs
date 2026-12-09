//! Mod previews, decoded at the size they are shown and kept in memory up to a count and a
//! number of bytes. A view asks with [`Images::get`] and gets a [`Pixels`] handle at once; with
//! a window, worker threads fill it later and Rune draws it on its next frame without the view
//! running again, so a row shows its placeholder until then. Headless runs (snapshots, tests)
//! decode in place, as saves do there, so what they render doesn't depend on timing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use rune::Pixels;

/// How a picture is cut to the size it is shown at, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Want {
    /// Covers exactly `w` by `h`, cropped from the middle: row thumbnails.
    Fill(u32, u32),
    /// Fits within `w` by `h` at its own shape, never enlarged: the hero image.
    Fit(u32, u32),
}

/// A row's thumbnail: 52×30 points at 2x, matching RimStack's landscape preview tiles.
pub const THUMB: Want = Want::Fill(104, 60);
/// The hero in Details: as wide as a wide panel at 2x.
pub const HERO: Want = Want::Fit(960, 540);

/// Pictures kept at most: more than a 2,000-mod list's thumbnails, so scrolling back finds them.
const MOST_COUNT: usize = 2_500;
/// Bytes of decoded pictures kept at most: 2,000 thumbnails take about 51 MB.
const MOST_BYTES: usize = 64 << 20;
/// Pictures waiting to be decoded; past it the oldest asked, likely scrolled by, are dropped.
const WAITING: usize = 192;
const WORKERS: usize = 3;

type Key = (PathBuf, Want);

struct Kept {
    pixels: Pixels,
    at: u64,
    /// Zero until decoded.
    bytes: usize,
}

#[derive(Default)]
struct Inner {
    kept: HashMap<Key, Kept>,
    by_use: BTreeMap<u64, Key>,
    uses: u64,
    bytes: usize,
    /// Asked last, decoded first: the rows in view were built last.
    waiting: Vec<Key>,
    /// Pictures that could not be read: not tried again this run.
    unreadable: HashSet<Key>,
    workers: usize,
    /// Wakes the window when a decode lands, for a view that draws something of its own from
    /// the decoded pixels (the textures' slider and zoom), which the pixels' own update can't reach.
    view_waker: Option<rune::Waker>,
    /// A decode landed since `take_view_change` last asked.
    view_changed: bool,
    /// Count and bytes kept at most, when not `MOST_COUNT` and `MOST_BYTES`: the picture
    /// viewer keeps a few big pictures rather than thousands of thumbnails.
    bounds: Option<(usize, usize)>,
}

#[derive(Default)]
struct Shared {
    inner: Mutex<Inner>,
    asked: Condvar,
}

#[derive(Default)]
pub struct Images {
    shared: Arc<Shared>,
    background: bool,
    /// Set for snapshots and other headless runs, where Rune runs `setup` too but captures
    /// the first settled frame without waiting for workers.
    in_place: bool,
}

impl Images {
    /// A cache of its own, kept to `count` pictures and `bytes` decoded bytes.
    pub fn bounded(count: usize, bytes: usize) -> Images {
        let images = Images::default();
        lock(&images.shared).bounds = Some((count.max(1), bytes));
        images
    }

    /// Decode on worker threads from now on: there is a window to wake.
    pub fn run_in_background(&mut self) {
        self.background = !self.in_place;
    }

    /// Rebuild the view when it uses decoded pixels to derive another image.
    pub fn wake_view_on_decode(&mut self, waker: rune::Waker) {
        lock(&self.shared).view_waker = Some(waker);
    }

    /// Whether a decode landed since last asked, so the view must be built again.
    pub fn take_view_change(&mut self) -> bool {
        std::mem::take(&mut lock(&self.shared).view_changed)
    }

    /// Always decode in place, even after `run_in_background`: nobody watches this run, and
    /// what it renders must not depend on timing.
    pub fn stay_in_place(&mut self) {
        self.in_place = true;
        self.background = false;
    }

    /// The picture at `path` cut as `want` asks: empty until decoded, `None` if it can't be read.
    pub fn get(&self, path: &Path, want: Want) -> Option<Pixels> {
        let key = (path.to_path_buf(), want);
        let mut inner = lock(&self.shared);
        if inner.unreadable.contains(&key) {
            return None;
        }
        inner.uses += 1;
        let now = inner.uses;
        if let Some(kept) = inner.kept.get_mut(&key) {
            let was = std::mem::replace(&mut kept.at, now);
            let pixels = kept.pixels.clone();
            inner.by_use.remove(&was);
            inner.by_use.insert(now, key);
            return Some(pixels);
        }
        let pixels = Pixels::new();
        inner.kept.insert(
            key.clone(),
            Kept {
                pixels: pixels.clone(),
                at: now,
                bytes: 0,
            },
        );
        inner.by_use.insert(now, key.clone());
        if !self.background {
            drop(inner);
            let decoded = decode(path, want);
            let mut inner = lock(&self.shared);
            return land(&mut inner, &key, decoded).then_some(pixels);
        }
        inner.waiting.push(key);
        if inner.waiting.len() > WAITING {
            let dropped = inner.waiting.remove(0);
            forget(&mut inner, &dropped);
        }
        if inner.workers < WORKERS {
            inner.workers += 1;
            let shared = self.shared.clone();
            std::thread::Builder::new()
                .name("rimhub-images".into())
                .spawn(move || work(&shared))
                .ok();
        }
        self.shared.asked.notify_one();
        Some(pixels)
    }

    /// Pictures kept and the bytes they take, decoded or not.
    #[cfg(test)]
    fn held(&self) -> (usize, usize) {
        let inner = lock(&self.shared);
        (inner.kept.len(), inner.bytes)
    }
}

fn lock(shared: &Shared) -> MutexGuard<'_, Inner> {
    shared.inner.lock().unwrap_or_else(|e| e.into_inner())
}

fn work(shared: &Shared) {
    loop {
        let mut inner = lock(shared);
        let key = loop {
            match inner.waiting.pop() {
                Some(key) => break key,
                None => inner = shared.asked.wait(inner).unwrap_or_else(|e| e.into_inner()),
            }
        };
        // Let go of while it waited: nothing shows it now.
        if !inner.kept.contains_key(&key) {
            continue;
        }
        drop(inner);
        let decoded = decode(&key.0, key.1);
        let mut inner = lock(shared);
        land(&mut inner, &key, decoded);
        if let Some(waker) = inner.view_waker.clone() {
            inner.view_changed = true;
            drop(inner);
            waker();
        }
    }
}

/// Hands a decoded picture to its handle and makes room for it; false when it couldn't be read.
fn land(inner: &mut Inner, key: &Key, decoded: Option<(u32, u32, Vec<u8>)>) -> bool {
    let Some((w, h, rgba)) = decoded else {
        forget(inner, key);
        inner.unreadable.insert(key.clone());
        return false;
    };
    let Some(kept) = inner.kept.get_mut(key) else {
        return true;
    };
    kept.bytes = rgba.len();
    kept.pixels.set(w, h, rgba);
    inner.bytes += kept.bytes;
    trim(inner, key);
    true
}

fn forget(inner: &mut Inner, key: &Key) {
    if let Some(kept) = inner.kept.remove(key) {
        inner.by_use.remove(&kept.at);
        inner.bytes -= kept.bytes;
    }
}

/// Lets go of the least recently asked pictures until under both bounds, keeping `newest`.
/// A row still showing one keeps its own handle until it is built again.
fn trim(inner: &mut Inner, newest: &Key) {
    let (most_count, most_bytes) = inner.bounds.unwrap_or((MOST_COUNT, MOST_BYTES));
    while inner.kept.len() > most_count || inner.bytes > most_bytes {
        let Some((_, oldest)) = inner.by_use.pop_first() else {
            break;
        };
        if &oldest == newest {
            let at = inner.kept[&oldest].at;
            inner.by_use.insert(at, oldest);
            break;
        }
        if let Some(kept) = inner.kept.remove(&oldest) {
            inner.bytes -= kept.bytes;
        }
    }
}

/// Blocks on the disk and the decoder: never on the window's thread while it has one.
fn decode(path: &Path, want: Want) -> Option<(u32, u32, Vec<u8>)> {
    let picture = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let shown = match want {
        Want::Fill(w, h) => picture.resize_to_fill(w, h, image::imageops::FilterType::Triangle),
        Want::Fit(w, h) if picture.width() > w || picture.height() > h => {
            picture.resize(w, h, image::imageops::FilterType::Triangle)
        }
        Want::Fit(..) => picture,
    };
    let rgba = shown.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some((w, h, rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
        let path = dir.join(name);
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 40, 40, 255]))
            .save(&path)
            .unwrap();
        path
    }

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rimhub-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_picture_is_decoded_at_the_size_shown_and_asked_again_from_memory() {
        let dir = dir("images-size");
        let wide = picture(&dir, "Preview.png", 640, 360);
        let images = Images::default();
        let thumb = images.get(&wide, THUMB).unwrap();
        assert_eq!(thumb.with_rgba(|w, h, _| (w, h)), Some((104, 60)));
        let hero = images.get(&wide, Want::Fit(320, 320)).unwrap();
        assert_eq!(hero.with_rgba(|w, h, _| (w, h)), Some((320, 180)));
        assert_eq!(images.held(), (2, 104 * 60 * 4 + 320 * 180 * 4));
        images.get(&wide, THUMB).unwrap();
        assert_eq!(images.held().0, 2, "asked again, not decoded again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_picture_is_none_and_not_kept() {
        let dir = dir("images-broken");
        let broken = dir.join("Preview.png");
        std::fs::write(&broken, b"not a picture").unwrap();
        let images = Images::default();
        assert!(images.get(&broken, THUMB).is_none());
        assert!(images.get(&dir.join("missing.png"), THUMB).is_none());
        assert_eq!(images.held(), (0, 0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_cache_lets_go_of_the_least_recently_asked_past_its_bounds() {
        let mut inner = Inner::default();
        let key = |n: u32| (PathBuf::from(format!("{n}.png")), THUMB);
        let big = MOST_BYTES / 4 + 1;
        for n in 0..5 {
            inner.uses += 1;
            let at = inner.uses;
            inner.kept.insert(
                key(n),
                Kept {
                    pixels: Pixels::new(),
                    at,
                    bytes: 0,
                },
            );
            inner.by_use.insert(at, key(n));
            land(&mut inner, &key(n), Some((1, 1, vec![0; big])));
        }
        assert!(inner.bytes <= MOST_BYTES);
        assert_eq!(inner.kept.len(), 3, "two let go for room");
        assert!(!inner.kept.contains_key(&key(0)) && inner.kept.contains_key(&key(4)));
        assert_eq!(inner.by_use.len(), inner.kept.len());
    }

    #[test]
    fn a_headless_run_decodes_in_place_even_once_set_up() {
        let dir = dir("images-in-place");
        let path = picture(&dir, "Preview.png", 64, 64);
        let mut images = Images::default();
        images.stay_in_place();
        images.run_in_background();
        let pixels = images.get(&path, THUMB).unwrap();
        assert_eq!(pixels.with_rgba(|w, h, _| (w, h)), Some((104, 60)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn in_the_background_a_handle_comes_at_once_and_fills_later() {
        let dir = dir("images-background");
        let path = picture(&dir, "Preview.jpg.png", 100, 100);
        let mut images = Images::default();
        images.run_in_background();
        let pixels = images.get(&path, THUMB).unwrap();
        let started = std::time::Instant::now();
        while pixels.with_rgba(|w, _, _| w).is_none() {
            assert!(started.elapsed().as_secs() < 10, "decoded on a worker");
            std::thread::yield_now();
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
