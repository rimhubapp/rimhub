//! The preview cache. Progress Renderer's pictures can be 8000 pixels square (18 MB each, 0.3 to
//! 0.5 s to decode), far too slow to play from. So each picture a project uses is shrunk once to
//! 960 pixels and kept as a small JPG under `<own>/timelapse/cache/<colony>/`, on worker threads,
//! with progress and a cancel. Playback and the filmstrip read only from there. The cache is
//! bounded in bytes and files, and the oldest colony goes first. Pictures are only read.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use super::compose;

/// The longer side of a cached picture.
pub const LONGEST: u32 = 960;
/// The cache holds at most this many bytes and files, in all colonies.
pub const MOST_BYTES: u64 = 1 << 30;
pub const MOST_FILES: usize = 60_000;
/// Decoded pictures in flight at once may use about this much memory.
const DECODE_BUDGET: u64 = 400 << 20;
const MOST_WORKERS: u64 = 3;

pub fn root(own: &Path) -> PathBuf {
    own.join("timelapse").join("cache")
}

/// Where the shrunk copy of `file` lives. The whole file name, its size and its modified time
/// are in the name, so a picture that was replaced (or a `.png` beside a `.jpg` of the same
/// name) gets a copy of its own.
pub fn path_of(root: &Path, colony: &str, file: &str, bytes: u64, modified: u64) -> PathBuf {
    root.join(colony)
        .join(format!("{file}-{bytes}-{modified}.jpg"))
}

/// One picture to shrink.
#[derive(Clone, Debug)]
pub struct Item {
    /// The picture's file name, to report it when it is gone.
    pub file: String,
    pub src: PathBuf,
    pub dst: PathBuf,
    /// Its pixels, to choose how many to decode at once.
    pub pixels: u64,
}

/// How a build is going; shared with its workers.
#[derive(Default)]
pub struct Progress {
    pub total: AtomicUsize,
    pub done: AtomicUsize,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    /// Files that were no longer there or could not be read.
    pub missing: Mutex<Vec<String>>,
    active: AtomicUsize,
}

impl Progress {
    pub fn done(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> usize {
        self.total.load(Ordering::Relaxed)
    }

    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }

    /// Cancelled, whether or not its workers have stopped yet.
    pub fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Every picture was tried: finished, and not cut short.
    pub fn complete(&self) -> bool {
        self.finished() && !self.stopped()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn missing(&self) -> Vec<String> {
        self.missing.lock().map(|m| m.clone()).unwrap_or_default()
    }
}

/// How many pictures may be decoded at once for pictures of about `pixels` pixels.
pub fn workers_for(pixels: u64) -> usize {
    (DECODE_BUDGET / (pixels.max(1) * 3)).clamp(1, MOST_WORKERS) as usize
}

/// Shrinks one picture into place (beside it first, so a half-written file is never read).
/// `Ok(false)` when it was already there.
fn shrink_one(item: &Item) -> Result<bool, std::io::Error> {
    if std::fs::metadata(&item.dst).is_ok_and(|m| m.len() > 0) {
        return Ok(false);
    }
    let picture = image::ImageReader::open(&item.src)?
        .with_guessed_format()?
        .decode()
        .map_err(std::io::Error::other)?;
    let small = compose::shrink(&picture, LONGEST);
    drop(picture);
    if let Some(dir) = item.dst.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // A temporary name of its own: two builds over the same picture never share one.
    let temp = item
        .dst
        .with_extension(format!("{}.tmp", super::project::unique()));
    {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&temp)?);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82)
            .encode_image(&small)
            .map_err(std::io::Error::other)?;
    }
    match std::fs::rename(&temp, &item.dst) {
        Ok(()) => Ok(true),
        // Another build put the same picture there first: that copy is as good.
        Err(_) if std::fs::metadata(&item.dst).is_ok_and(|m| m.len() > 0) => {
            let _ = std::fs::remove_file(&temp);
            Ok(false)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            Err(e)
        }
    }
}

fn work(items: &[Item], next: &AtomicUsize, progress: &Progress) {
    loop {
        let n = next.fetch_add(1, Ordering::Relaxed);
        if n >= items.len() || progress.cancel.load(Ordering::Relaxed) {
            return;
        }
        if shrink_one(&items[n]).is_err()
            && let Ok(mut gone) = progress.missing.lock()
        {
            gone.push(items[n].file.clone());
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
}

/// Starts shrinking `items` on worker threads, and `waker` runs as they get on and at the end.
/// The cache is trimmed to its bounds, keeping `colony`, when the build ends. Returns at once.
pub fn start(
    items: Vec<Item>,
    own: &Path,
    colony: &str,
    waker: Option<rune::Waker>,
) -> Arc<Progress> {
    let progress = Arc::new(Progress::default());
    progress.total.store(items.len(), Ordering::Relaxed);
    let workers = items
        .iter()
        .map(|i| workers_for(i.pixels))
        .min()
        .unwrap_or(1);
    let items = Arc::new(items);
    let next = Arc::new(AtomicUsize::new(0));
    progress.active.store(workers, Ordering::Relaxed);
    let (root, colony) = (root(own), colony.to_owned());
    for _ in 0..workers {
        let (items, next, progress) = (items.clone(), next.clone(), progress.clone());
        let (waker, root, colony) = (waker.clone(), root.clone(), colony.clone());
        std::thread::Builder::new()
            .name("rimhub-timelapse-cache".into())
            .spawn(move || {
                work(&items, &next, &progress);
                if progress.active.fetch_sub(1, Ordering::AcqRel) == 1 {
                    prune(&root, &colony, MOST_BYTES, MOST_FILES);
                    progress.finished.store(true, Ordering::Relaxed);
                }
                if let Some(waker) = waker {
                    waker();
                }
            })
            .ok();
    }
    if workers == 0 || items.is_empty() {
        progress.finished.store(true, Ordering::Relaxed);
    }
    progress
}

/// The same work on this thread: for a run without a window, and tests.
pub fn build_in_place(items: Vec<Item>, own: &Path, colony: &str) -> Arc<Progress> {
    let progress = Arc::new(Progress::default());
    progress.total.store(items.len(), Ordering::Relaxed);
    work(&items, &AtomicUsize::new(0), &progress);
    prune(&root(own), colony, MOST_BYTES, MOST_FILES);
    progress.finished.store(true, Ordering::Relaxed);
    progress
}

struct Dir {
    path: PathBuf,
    name: String,
    newest: SystemTime,
    bytes: u64,
    files: Vec<(SystemTime, u64, PathBuf)>,
}

fn survey(root: &Path) -> Vec<Dir> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let mut dir = Dir {
                path: e.path(),
                name: e.file_name().to_string_lossy().into_owned(),
                newest: SystemTime::UNIX_EPOCH,
                bytes: 0,
                files: Vec::new(),
            };
            for f in std::fs::read_dir(&dir.path).into_iter().flatten().flatten() {
                if let Ok(m) = f.metadata()
                    && m.is_file()
                {
                    let at = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    dir.newest = dir.newest.max(at);
                    dir.bytes += m.len();
                    dir.files.push((at, m.len(), f.path()));
                }
            }
            dir
        })
        .collect()
}

/// Brings the cache under `max_bytes` and `max_files`: whole colonies go, the one whose newest
/// picture is oldest first, and `keep` last of all; when only `keep` is left, its oldest pictures
/// go. Returns how many files went. Only files under `root` are deleted.
pub fn prune(root: &Path, keep: &str, max_bytes: u64, max_files: usize) -> usize {
    let mut dirs = survey(root);
    let mut bytes: u64 = dirs.iter().map(|d| d.bytes).sum();
    let mut files: usize = dirs.iter().map(|d| d.files.len()).sum();
    let mut removed = 0;
    let over = |bytes: u64, files: usize| bytes > max_bytes || files > max_files;
    dirs.sort_by_key(|d| (d.name == keep, d.newest));
    for dir in &mut dirs {
        if !over(bytes, files) {
            break;
        }
        if dir.name != keep {
            let _ = std::fs::remove_dir_all(&dir.path);
            bytes -= dir.bytes;
            files -= dir.files.len();
            removed += dir.files.len();
            continue;
        }
        dir.files.sort_by_key(|f| f.0);
        for (_, len, path) in &dir.files {
            if !over(bytes, files) {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                bytes -= len;
                files -= 1;
                removed += 1;
            }
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rimhub-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn picture(path: &Path, w: u32, h: u32) {
        image::RgbImage::from_pixel(w, h, image::Rgb([90, 140, 90]))
            .save(path)
            .unwrap();
    }

    fn item(dir: &Path, own: &Path, name: &str) -> Item {
        let src = dir.join(name);
        Item {
            file: name.into(),
            dst: path_of(&root(own), "colony", name, 1, 1),
            src,
            pixels: 2000 * 1200,
        }
    }

    #[test]
    fn a_big_picture_is_shrunk_once_and_the_original_is_left_alone() {
        let (src, own) = (temp("src"), temp("own"));
        picture(&src.join("a.png"), 2000, 1200);
        let before = std::fs::read(src.join("a.png")).unwrap();
        let it = item(&src, &own, "a.png");
        let first = build_in_place(vec![it.clone()], &own, "colony");
        assert_eq!((first.done(), first.missing().len()), (1, 0));
        let shrunk = image::open(&it.dst).unwrap();
        assert_eq!(shrunk.width().max(shrunk.height()), LONGEST);
        // Asked again, it is already there: not decoded again (the source can be gone).
        std::fs::remove_file(src.join("a.png")).unwrap();
        let again = build_in_place(vec![it], &own, "colony");
        assert_eq!(again.missing().len(), 0);
        assert!(std::fs::read(src.join("a.png")).is_err());
        assert!(!before.is_empty());
        let _ = std::fs::remove_dir_all(src);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn pictures_that_are_gone_are_counted_not_fatal() {
        let (src, own) = (temp("gone-src"), temp("gone-own"));
        picture(&src.join("a.png"), 64, 64);
        let items = vec![item(&src, &own, "a.png"), item(&src, &own, "b.png")];
        let p = build_in_place(items, &own, "colony");
        assert_eq!((p.done(), p.total()), (2, 2));
        assert_eq!(p.missing(), ["b.png"]);
        let _ = std::fs::remove_dir_all(src);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn a_cancelled_build_stops_before_the_next_picture() {
        let (src, own) = (temp("cancel-src"), temp("cancel-own"));
        let names = ["a.png", "b.png", "c.png"];
        let items: Vec<Item> = names
            .iter()
            .map(|n| {
                picture(&src.join(n), 32, 32);
                item(&src, &own, n)
            })
            .collect();
        let progress = Progress::default();
        progress.cancel();
        work(&items, &AtomicUsize::new(0), &progress);
        assert_eq!(progress.done(), 0);
        let _ = std::fs::remove_dir_all(src);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn workers_follow_the_memory_a_picture_takes() {
        assert_eq!(workers_for(8000 * 8000), 2);
        assert_eq!(workers_for(20_000 * 20_000), 1);
        assert_eq!(workers_for(1920 * 1080), 3);
    }

    fn fill(root: &Path, colony: &str, files: usize, size: usize, age_s: u64) {
        let dir = root.join(colony);
        std::fs::create_dir_all(&dir).unwrap();
        let at = SystemTime::now() - Duration::from_secs(age_s);
        for n in 0..files {
            let f = std::fs::File::create(dir.join(format!("{n}.jpg"))).unwrap();
            f.set_len(size as u64).unwrap();
            f.set_modified(at + Duration::from_secs(n as u64)).unwrap();
        }
    }

    #[test]
    fn the_oldest_colony_goes_first_and_the_current_one_stays() {
        let root = temp("prune");
        fill(&root, "old", 4, 100, 5000);
        fill(&root, "mid", 4, 100, 3000);
        fill(&root, "now", 4, 100, 10);
        // 1,200 bytes held; 900 allowed: one colony's worth goes, the oldest.
        assert_eq!(prune(&root, "now", 900, 100), 4);
        assert!(!root.join("old").exists() && root.join("mid").exists());
        // Even the current colony is the first to be kept, whatever its age.
        fill(&root, "newer", 4, 100, 1);
        assert_eq!(prune(&root, "mid", 900, 100), 4);
        assert!(root.join("mid").exists() && !root.join("now").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_cache_is_bounded_by_files_too_and_trims_the_current_colony_last() {
        let root = temp("prune-files");
        fill(&root, "other", 3, 10, 500);
        fill(&root, "now", 10, 10, 100);
        // 13 files, 8 allowed: the other colony goes (3), then the oldest 2 of the current one.
        assert_eq!(prune(&root, "now", u64::MAX, 8), 5);
        assert!(!root.join("other").exists());
        assert_eq!(std::fs::read_dir(root.join("now")).unwrap().count(), 8);
        assert!(!root.join("now").join("0.jpg").exists());
        assert!(root.join("now").join("9.jpg").exists());
        // Under both bounds, nothing is touched.
        assert_eq!(prune(&root, "now", u64::MAX, 8), 0);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Times the cache over a folder of real pictures (read only): set `RIMHUB_TIMING_DIR`, run
    /// with `--ignored --nocapture`. Shrunk copies go to a temporary folder.
    #[test]
    #[ignore = "needs a folder of real pictures"]
    fn timing_over_a_real_folder() {
        let Ok(dir) = std::env::var("RIMHUB_TIMING_DIR") else {
            return;
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
            .collect();
        files.sort();
        files.truncate(40);
        let own = temp("timing-own");
        let items: Vec<Item> = files
            .iter()
            .map(|f| {
                let (w, h) = image::image_dimensions(f).unwrap();
                let name = f.file_name().unwrap().to_string_lossy().into_owned();
                Item {
                    dst: path_of(&root(&own), "timing", &name, 1, 1),
                    file: name,
                    src: f.clone(),
                    pixels: u64::from(w) * u64::from(h),
                }
            })
            .collect();
        let workers = items.iter().map(|i| workers_for(i.pixels)).min().unwrap();
        let started = std::time::Instant::now();
        let progress = start(items.clone(), &own, "timing", None);
        while !progress.finished() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let took = started.elapsed();
        println!(
            "{} pictures, {} workers, {:.1} s in all, {:.2} s per picture, {} missing",
            items.len(),
            workers,
            took.as_secs_f32(),
            took.as_secs_f32() / items.len() as f32,
            progress.missing().len()
        );
        let bytes: u64 = items
            .iter()
            .filter_map(|i| std::fs::metadata(&i.dst).ok())
            .map(|m| m.len())
            .sum();
        println!("cache {} KiB for {} pictures", bytes / 1024, items.len());
        let _ = std::fs::remove_dir_all(own);
    }
}
