//! Playing a project in the editor: a frame timer at the project's fps, and a ring of composed
//! pictures around the playhead, made on worker threads from the preview cache (never from the
//! 8000-pixel originals, never on the window's thread). When the next picture isn't ready the
//! playhead holds ("Buffering") instead of skipping.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use image::RgbImage;
use rune::Pixels;

use super::compose::{self, About};
use super::frames::GameDate;
use super::project::{Fit, Overlay, View};

/// Composed pictures kept at most, and their bytes.
pub const MOST_COUNT: usize = 240;
pub const MOST_BYTES: usize = 256 << 20;
/// Pictures made ahead of the playhead and behind it.
pub const AHEAD: usize = 24;
pub const BEHIND: usize = 4;
const WORKERS: usize = 2;
/// Limit the longer side so portrait maps have the same preview budget.
pub const PREVIEW_EDGE: u32 = 960;

/// Where the playhead is and whether it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Playback {
    /// Position in the video's pictures.
    pub at: usize,
    pub playing: bool,
    pub looping: bool,
    /// The next picture isn't ready yet, so the playhead waits.
    pub buffering: bool,
    /// When the playhead reached `at`.
    shown: Option<Instant>,
}

impl Playback {
    pub fn seek(&mut self, to: usize, len: usize) {
        self.at = to.min(len.saturating_sub(1));
        self.shown = None;
        self.buffering = false;
    }

    pub fn step(&mut self, by: i32, len: usize) {
        let to = (self.at as i64 + i64::from(by)).clamp(0, len.saturating_sub(1) as i64);
        self.seek(to as usize, len);
    }

    /// Starts at `now`, from the start when it was at the end.
    pub fn play(&mut self, now: Instant, len: usize) {
        if len == 0 {
            return;
        }
        if self.at + 1 >= len {
            self.at = 0;
        }
        self.playing = true;
        self.shown = Some(now);
        self.buffering = false;
    }

    /// When the current picture came up, while playing.
    pub fn started(&self) -> Option<Instant> {
        self.shown
    }

    pub fn pause(&mut self) {
        self.playing = false;
        self.buffering = false;
        self.shown = None;
    }

    /// How long the playhead stays on the current picture: one frame, and the project's hold
    /// on top of that at the last.
    fn dwell(&self, fps: u32, hold_s: u32, len: usize) -> Duration {
        let frame = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
        match self.at + 1 >= len {
            true => frame + Duration::from_secs(u64::from(hold_s)),
            false => frame,
        }
    }

    /// Moves the playhead on by the clock; `ready` says whether a picture can be shown. Returns
    /// whether anything changed.
    pub fn tick(
        &mut self,
        now: Instant,
        fps: u32,
        hold_s: u32,
        len: usize,
        ready: impl Fn(usize) -> bool,
    ) -> bool {
        if !self.playing || len == 0 {
            return false;
        }
        let shown = *self.shown.get_or_insert(now);
        let dwell = self.dwell(fps, hold_s, len);
        let due = shown + dwell;
        if now < due {
            return false;
        }
        let next = if self.at + 1 >= len {
            if !self.looping {
                self.playing = false;
                self.buffering = false;
                return true;
            }
            0
        } else {
            self.at + 1
        };
        if !ready(next) {
            let was = std::mem::replace(&mut self.buffering, true);
            return !was;
        }
        self.at = next;
        self.buffering = false;
        // Keep the rhythm when late by less than a frame; start over when later than that.
        self.shown = Some(match now.saturating_duration_since(due) < dwell {
            true => due,
            false => now,
        });
        true
    }

    /// How long until the playhead has something to do, while it plays.
    pub fn wake_in(&self, now: Instant, fps: u32, hold_s: u32, len: usize) -> Option<Duration> {
        if !self.playing {
            return None;
        }
        if self.buffering {
            return Some(Duration::from_millis(30));
        }
        let due = self.shown? + self.dwell(fps, hold_s, len);
        Some(due.saturating_duration_since(now))
    }
}

/// One picture of the video, as the ring needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The shrunk copy in the preview cache.
    pub path: PathBuf,
    pub date: Option<GameDate>,
    pub pop: f32,
}

/// Everything that decides what a composed picture looks like. A new `Spec` empties the ring.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub frames: Vec<Frame>,
    pub fit: Fit,
    pub view: View,
    pub overlay: Overlay,
    pub first: Option<GameDate>,
    pub name: String,
    pub out: (u32, u32),
}

/// The size to compose previews at for a video of `out` pixels: at most 960 on either side, even.
pub fn preview_size(out: (u32, u32)) -> (u32, u32) {
    let scale = (PREVIEW_EDGE as f32 / out.0.max(out.1).max(1) as f32).min(1.0);
    let even = |v: f32| ((v.round() as u32).max(2) / 2) * 2;
    (even(out.0 as f32 * scale), even(out.1 as f32 * scale))
}

/// The positions to have ready around `at`, nearest first: the ones ahead in the direction of
/// play, then a few behind.
pub fn window(at: usize, forward: bool, len: usize) -> Vec<usize> {
    let mut list = vec![at];
    for k in 1..=AHEAD.max(BEHIND) {
        let (ahead, behind) = match forward {
            true => (at.checked_add(k).filter(|&i| i < len), at.checked_sub(k)),
            false => (at.checked_sub(k), at.checked_add(k).filter(|&i| i < len)),
        };
        list.extend(ahead.filter(|_| k <= AHEAD));
        list.extend(behind.filter(|_| k <= BEHIND));
    }
    list.retain(|&i| i < len);
    list
}

struct Made {
    pixels: Pixels,
    bytes: usize,
}

#[derive(Default)]
struct Inner {
    spec: Option<Arc<Spec>>,
    generation: u64,
    done: HashMap<usize, Made>,
    /// Waiting to be made; the last is made first.
    wanted: Vec<usize>,
    /// Positions a worker is making.
    making: Vec<usize>,
    bytes: usize,
    center: usize,
    workers: usize,
    bounds: Option<(usize, usize)>,
    /// The ring is gone: workers leave.
    shutdown: bool,
}

#[derive(Default)]
struct Shared {
    inner: Mutex<Inner>,
    asked: Condvar,
}

/// The composed pictures around the playhead.
#[derive(Default)]
pub struct Ring {
    shared: Arc<Shared>,
    waker: Option<rune::Waker>,
}

impl Drop for Ring {
    /// Workers wait on the ring's queue for ever otherwise, each holding pictures.
    fn drop(&mut self) {
        let mut inner = lock(&self.shared);
        inner.shutdown = true;
        inner.done.clear();
        inner.wanted.clear();
        inner.bytes = 0;
        drop(inner);
        self.shared.asked.notify_all();
    }
}

fn lock(shared: &Shared) -> MutexGuard<'_, Inner> {
    shared.inner.lock().unwrap_or_else(|e| e.into_inner())
}

/// One picture of the spec, composed; `None` if the cached copy isn't there (yet) or unreadable.
fn make(spec: &Spec, i: usize) -> Option<RgbImage> {
    let frame = spec.frames.get(i)?;
    let reader = image::ImageReader::open(&frame.path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let source = match reader.decode() {
        Ok(picture) => picture.to_rgb8(),
        Err(_) => {
            // A cached copy that can't be read is rebuilt, not kept as a hole.
            let _ = std::fs::remove_file(&frame.path);
            return None;
        }
    };
    let about = About {
        date: frame.date,
        first: spec.first,
        name: spec.name.clone(),
        pop: frame.pop,
    };
    Some(compose::compose(
        &source,
        spec.fit,
        spec.view,
        &spec.overlay,
        &about,
        spec.out,
    ))
}

fn pixels_of(image: RgbImage) -> (Pixels, usize) {
    let rgba = image::DynamicImage::ImageRgb8(image).to_rgba8();
    let (w, h) = rgba.dimensions();
    let bytes = rgba.len();
    let pixels = Pixels::new();
    pixels.set(w, h, rgba.into_raw());
    (pixels, bytes)
}

impl Ring {
    /// A ring made on worker threads, waking the window as pictures land. Without a waker the
    /// pictures are made in place, as headless runs and tests want.
    pub fn new(waker: Option<rune::Waker>) -> Ring {
        Ring {
            shared: Arc::default(),
            waker,
        }
    }

    pub fn bounded(count: usize, bytes: usize) -> Ring {
        let ring = Ring::default();
        lock(&ring.shared).bounds = Some((count.max(1), bytes));
        ring
    }

    fn bounds(inner: &Inner) -> (usize, usize) {
        inner.bounds.unwrap_or((MOST_COUNT, MOST_BYTES))
    }

    /// Sets what to compose; changes empty the ring. Returns whether it changed.
    pub fn set_spec(&self, spec: Option<Spec>) -> bool {
        let mut inner = lock(&self.shared);
        if inner.spec.as_deref() == spec.as_ref() {
            return false;
        }
        inner.spec = spec.map(Arc::new);
        inner.generation += 1;
        inner.done.clear();
        inner.wanted.clear();
        inner.bytes = 0;
        true
    }

    /// Wants the pictures around `at` (see [`window`]); lets go of the farthest when over the
    /// bounds. In place, makes them now.
    pub fn want(&self, at: usize, forward: bool) {
        let mut inner = lock(&self.shared);
        let Some(spec) = inner.spec.clone() else {
            return;
        };
        inner.center = at;
        let list = window(at, forward, spec.frames.len());
        inner.wanted = list
            .iter()
            .rev()
            .copied()
            .filter(|i| !inner.done.contains_key(i) && !inner.making.contains(i))
            .collect();
        Self::trim(&mut inner, &list);
        if self.waker.is_none() {
            let generation = inner.generation;
            // In place: the playhead's own picture, and the next few, so a run without a
            // window shows what it plays without waiting for anything.
            let mine: Vec<usize> = inner.wanted.iter().rev().copied().take(8).collect();
            inner.wanted.clear();
            drop(inner);
            for i in mine {
                if let Some(image) = make(&spec, i) {
                    let (pixels, bytes) = pixels_of(image);
                    Self::land(&mut lock(&self.shared), generation, i, pixels, bytes, &list);
                }
            }
            return;
        }
        let spawn = inner.workers < WORKERS && !inner.wanted.is_empty();
        if spawn {
            inner.workers += 1;
            let shared = self.shared.clone();
            let waker = self.waker.clone();
            std::thread::Builder::new()
                .name("rimhub-timelapse-ring".into())
                .spawn(move || work(&shared, waker))
                .ok();
        }
        self.shared.asked.notify_all();
    }

    fn land(
        inner: &mut Inner,
        generation: u64,
        i: usize,
        pixels: Pixels,
        bytes: usize,
        keep: &[usize],
    ) {
        if inner.generation != generation {
            return;
        }
        inner.bytes += bytes;
        if let Some(old) = inner.done.insert(i, Made { pixels, bytes }) {
            inner.bytes -= old.bytes;
        }
        Self::trim(inner, keep);
    }

    /// Drops the pictures farthest from the playhead, outside `keep` first, until under the
    /// bounds.
    fn trim(inner: &mut Inner, keep: &[usize]) {
        let (count, bytes) = Self::bounds(inner);
        let center = inner.center;
        while inner.done.len() > count || inner.bytes > bytes {
            let far = inner
                .done
                .keys()
                .copied()
                .max_by_key(|i| (!keep.contains(i), i.abs_diff(center)));
            let Some(far) = far else { break };
            if let Some(gone) = inner.done.remove(&far) {
                inner.bytes -= gone.bytes;
            }
        }
    }

    pub fn get(&self, i: usize) -> Option<Pixels> {
        lock(&self.shared).done.get(&i).map(|m| m.pixels.clone())
    }

    pub fn ready(&self, i: usize) -> bool {
        lock(&self.shared).done.contains_key(&i)
    }

    /// Pictures held and their bytes.
    pub fn held(&self) -> (usize, usize) {
        let inner = lock(&self.shared);
        (inner.done.len(), inner.bytes)
    }
}

fn work(shared: &Shared, waker: Option<rune::Waker>) {
    loop {
        let mut inner = lock(shared);
        let (i, spec, generation) = loop {
            if inner.shutdown {
                inner.workers = inner.workers.saturating_sub(1);
                return;
            }
            match (inner.wanted.pop(), inner.spec.clone()) {
                (Some(i), Some(spec)) => {
                    inner.making.push(i);
                    break (i, spec, inner.generation);
                }
                _ => inner = shared.asked.wait(inner).unwrap_or_else(|e| e.into_inner()),
            }
        };
        drop(inner);
        let made = make(&spec, i).map(pixels_of);
        let mut inner = lock(shared);
        inner.making.retain(|&m| m != i);
        if inner.shutdown {
            inner.workers = inner.workers.saturating_sub(1);
            return;
        }
        if let Some((pixels, bytes)) = made {
            let center = inner.center;
            let keep = window(center, true, spec.frames.len());
            Ring::land(&mut inner, generation, i, pixels, bytes, &keep);
        }
        drop(inner);
        if let Some(waker) = &waker {
            waker();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn the_playhead_moves_one_frame_per_interval() {
        let t = Instant::now();
        let mut p = Playback::default();
        p.play(t, 10);
        // 20 fps: 50 ms a frame.
        assert!(!p.tick(at(t, 49), 20, 0, 10, |_| true));
        assert!(p.tick(at(t, 50), 20, 0, 10, |_| true));
        assert_eq!(p.at, 1);
        assert!(!p.tick(at(t, 99), 20, 0, 10, |_| true));
        assert!(p.tick(at(t, 100), 20, 0, 10, |_| true));
        assert_eq!(p.at, 2);
        assert_eq!(
            p.wake_in(at(t, 100), 20, 0, 10),
            Some(Duration::from_millis(50))
        );
    }

    #[test]
    fn a_late_tick_moves_one_frame_not_several() {
        let t = Instant::now();
        let mut p = Playback::default();
        p.play(t, 10);
        assert!(p.tick(at(t, 500), 20, 0, 10, |_| true));
        assert_eq!(p.at, 1, "no skipping ahead to catch up");
    }

    #[test]
    fn a_picture_that_is_not_ready_holds_the_playhead() {
        let t = Instant::now();
        let mut p = Playback::default();
        p.play(t, 10);
        assert!(
            p.tick(at(t, 60), 20, 0, 10, |i| i != 1),
            "buffering is a change"
        );
        assert_eq!((p.at, p.buffering), (0, true));
        assert!(!p.tick(at(t, 90), 20, 0, 10, |i| i != 1));
        assert_eq!(p.at, 0);
        assert!(p.tick(at(t, 120), 20, 0, 10, |_| true));
        assert_eq!((p.at, p.buffering), (1, false));
    }

    #[test]
    fn the_last_picture_is_held_then_it_stops_or_loops() {
        let t = Instant::now();
        let mut p = Playback::default();
        p.seek(9, 10);
        p.playing = true;
        p.shown = Some(t);
        // 1 s hold on top of the 50 ms frame.
        assert!(!p.tick(at(t, 1000), 20, 1, 10, |_| true));
        assert!(p.tick(at(t, 1050), 20, 1, 10, |_| true));
        assert!(!p.playing);
        assert_eq!(p.at, 9);
        // Playing again from the end starts over; looping wraps.
        p.looping = true;
        p.play(t, 10);
        assert_eq!(p.at, 0);
        p.seek(9, 10);
        p.playing = true;
        p.shown = Some(t);
        assert!(p.tick(at(t, 1050), 20, 1, 10, |_| true));
        assert_eq!((p.at, p.playing), (0, true));
    }

    #[test]
    fn stepping_and_seeking_stay_inside_the_video() {
        let mut p = Playback::default();
        p.step(-1, 5);
        assert_eq!(p.at, 0);
        p.step(3, 5);
        p.step(9, 5);
        assert_eq!(p.at, 4);
        p.seek(99, 5);
        assert_eq!(p.at, 4);
        p.seek(3, 0);
        assert_eq!(p.at, 0);
    }

    #[test]
    fn the_window_looks_ahead_in_the_direction_of_play() {
        let fwd = window(100, true, 1000);
        assert_eq!(fwd[0], 100);
        assert_eq!(fwd.len(), 1 + AHEAD + BEHIND);
        assert!(fwd.contains(&(100 + AHEAD)) && !fwd.contains(&(100 + AHEAD + 1)));
        assert!(fwd.contains(&(100 - BEHIND)) && !fwd.contains(&(100 - BEHIND - 1)));
        let back = window(100, false, 1000);
        assert!(back.contains(&(100 - AHEAD)) && back.contains(&(100 + BEHIND)));
        assert!(!back.contains(&(100 + BEHIND + 1)));
        // The ends cut it short.
        assert_eq!(window(0, true, 3), [0, 1, 2]);
        assert_eq!(window(2, true, 3), [2, 1, 0]);
    }

    #[test]
    fn dropping_a_ring_lets_its_workers_go_and_a_broken_cached_copy_is_deleted() {
        let dir = std::env::temp_dir().join(format!("rimhub-ring-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let waker: rune::Waker = Arc::new(|| {});
        let ring = Ring::new(Some(waker));
        let shared = ring.shared.clone();
        let mut s = spec(&dir, 4);
        let broken = dir.join("broken.png");
        std::fs::write(&broken, b"not a picture").unwrap();
        s.frames[3].path = broken.clone();
        ring.set_spec(Some(s));
        ring.want(0, true);
        for _ in 0..200 {
            if ring.ready(0) && !broken.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ring.ready(0));
        assert!(
            !broken.exists(),
            "the unreadable copy was deleted to be rebuilt"
        );
        assert!(lock(&shared).workers > 0);
        drop(ring);
        for _ in 0..200 {
            if lock(&shared).workers == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let inner = lock(&shared);
        assert_eq!((inner.workers, inner.done.len(), inner.bytes), (0, 0, 0));
        drop(inner);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn previews_are_at_most_960_wide_and_even() {
        assert_eq!(preview_size((1920, 1080)), (960, 540));
        assert_eq!(preview_size((1080, 1920)), (540, 960));
        assert_eq!(preview_size((3840, 2160)), (960, 540));
        assert_eq!(preview_size((640, 480)), (640, 480));
        assert_eq!(preview_size((1001, 999)), (960, 958));
    }

    fn spec(dir: &std::path::Path, n: usize) -> Spec {
        let frames = (0..n)
            .map(|i| {
                let path = dir.join(format!("{i}.png"));
                image::RgbImage::from_pixel(40, 40, image::Rgb([(i * 10) as u8, 100, 100]))
                    .save(&path)
                    .unwrap();
                Frame {
                    path,
                    date: None,
                    pop: 1.0,
                }
            })
            .collect();
        Spec {
            frames,
            fit: Fit::Cover,
            view: View::default(),
            overlay: Overlay {
                date: false,
                ..Overlay::default()
            },
            first: None,
            name: String::new(),
            out: (32, 18),
        }
    }

    #[test]
    fn the_ring_makes_pictures_around_the_playhead_within_its_bounds() {
        let dir = std::env::temp_dir().join(format!("rimhub-ring-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ring = Ring::bounded(5, usize::MAX);
        assert!(ring.set_spec(Some(spec(&dir, 20))));
        assert!(
            !ring.set_spec(Some(spec(&dir, 20))),
            "the same spec keeps its pictures"
        );
        ring.want(10, true);
        assert!(ring.ready(10));
        assert!(ring.held().0 <= 5);
        let (w, h) = ring.get(10).unwrap().size();
        assert_eq!((w, h), (32, 18));
        // Moving on keeps the ones near the playhead and lets the far ones go.
        ring.want(12, true);
        assert!(ring.ready(12) && ring.held().0 <= 5);
        // A new look empties it.
        let mut other = spec(&dir, 20);
        other.fit = Fit::Contain;
        assert!(ring.set_spec(Some(other)));
        assert_eq!(ring.held(), (0, 0));
        let bytes = Ring::bounded(100, 32 * 18 * 4 * 2);
        bytes.set_spec(Some(spec(&dir, 6)));
        bytes.want(0, true);
        assert!(bytes.held().1 <= 32 * 18 * 4 * 2 && bytes.held().0 == 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
