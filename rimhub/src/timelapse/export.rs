//! Making the video (design/timelapse.md 6.2). A worker pool decodes and composes the pictures
//! (the same `compose` the preview uses), a reorder queue puts them back in order, and a `Sink`
//! takes them one by one: an FFmpeg pipe for MP4 and WebM, the built-in encoder for GIF, a
//! recording one in tests. It runs on a thread; the window sees progress and an ETA through
//! `Progress`, and is woken as it moves.
//!
//! Where it writes: `<data>/RimHub/timelapse/videos/` or the one folder the player chose, and
//! nothing else. A video is made as `<name>.rimhub-partial.<ext>` and renamed into place only
//! when whole, to a name nothing else has (" (2)"). A stopped or failed run leaves no file.
//! Each finished video is noted in `made.json` and the journal; the journal's take-back deletes
//! the file only if its hash is still the one RimHub recorded.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use image::RgbImage;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::compose::{self, About};
use super::editor::{self, Editor};
use super::ffmpeg::{self, Found};
use super::frames::Colony;
use super::playback::{self, Spec};
use super::project::{self, Format};
use crate::app::{Action, App};
use crate::history::Entry;
use crate::language::tr;
use crate::tr;

/// The journal's kind for a made video.
pub const JOURNAL: &str = "timelapse-export";
/// Videos kept in `made.json`; the oldest records fall off.
pub const MOST_MADE: usize = 200;
/// How many of them are read back at start.
pub const SHOWN_MADE: usize = 50;
/// A GIF is at most this tall and has at most this many pictures.
pub const GIF_MOST_HEIGHT: u32 = 720;
pub const GIF_MOST_FRAMES: usize = 600;
/// Composed pictures waiting for their turn; workers don't run further ahead than this.
const QUEUE: usize = 4;
/// What decoding may hold at once, and what a picture of the source costs while it is decoded
/// (RGBA, then an RGB copy, with room for 16-bit pictures).
const MEMORY_BUDGET: u64 = 1 << 30;
const BYTES_PER_PIXEL: u64 = 12;
const MOST_WORKERS: usize = 4;
/// The tail the partial file's name carries, so a leftover is known as RimHub's.
const PARTIAL: &str = ".rimhub-partial.";

/// `<data>/RimHub/timelapse/videos`.
pub fn videos_dir(own: &Path) -> PathBuf {
    own.join("timelapse").join("videos")
}

fn made_file(own: &Path) -> PathBuf {
    own.join("timelapse").join("made.json")
}

/// The extension a format makes.
pub fn extension(f: Format) -> &'static str {
    match f {
        Format::Mp4 => "mp4",
        Format::Webm => "webm",
        Format::Gif => "gif",
    }
}

/// What the video is, decided before anything runs.
#[derive(Clone, Debug)]
pub struct Plan {
    pub spec: Spec,
    pub format: Format,
    pub fps: u32,
    /// How many times the last picture is shown beyond its own turn.
    pub hold: u32,
    pub project: String,
    pub colony: String,
    pub years: (Option<u32>, Option<u32>),
    /// The biggest source picture, in pixels: what a worker must be able to hold.
    pub source_pixels: u64,
}

/// The exact encoded size, also shown before starting an export.
pub fn dimensions(ed: &Editor) -> (u32, u32) {
    let out = ed.out();
    if ed.project.format != Format::Gif || out.1 <= GIF_MOST_HEIGHT {
        return out;
    }
    let scale = GIF_MOST_HEIGHT as f32 / out.1 as f32;
    let width = (out.0 as f32 * scale).round() as u32;
    (width.max(2) / 2 * 2, GIF_MOST_HEIGHT)
}

/// The video of the open project. GIFs are held to 720 pixels tall and 600 pictures.
pub fn plan(ed: &Editor, colony: &Colony) -> Plan {
    let p = &ed.project;
    let out = dimensions(ed);
    let mut play = ed.sel.play.clone();
    if p.format == Format::Gif {
        play = project::evenly(&play, GIF_MOST_FRAMES);
    }
    let fps = p.fps.max(1);
    let mut since_year = 0usize;
    let mut year = None;
    let frames: Vec<playback::Frame> = play
        .iter()
        .map(|&i| {
            let f = &colony.frames[i];
            let y = f.date.map(|d| d.year);
            if y != year {
                year = y;
                since_year = 0;
            } else {
                since_year += 1;
            }
            playback::Frame {
                path: colony.folder.join(&f.file),
                date: f.date,
                pop: compose::pop(since_year, fps),
            }
        })
        .collect();
    let years = (
        play.iter()
            .find_map(|&i| colony.frames[i].date)
            .map(|d| d.year),
        play.iter()
            .rev()
            .find_map(|&i| colony.frames[i].date)
            .map(|d| d.year),
    );
    let source_pixels = play
        .iter()
        .map(|&i| u64::from(colony.frames[i].w) * u64::from(colony.frames[i].h))
        .max()
        .unwrap_or(0);
    Plan {
        spec: Spec {
            frames,
            fit: p.fit,
            view: p.view.clamped(),
            overlay: p.overlay.clone(),
            first: colony.first(p.keep_abandoned),
            name: colony.title(),
            out,
        },
        format: p.format,
        fps,
        hold: p.hold_last_s * fps,
        project: p.name.clone(),
        colony: colony.title(),
        years,
        source_pixels,
    }
}

/// How many pictures may be decoded at once: up to `min(4, cores - 1)`, fewer when a source
/// picture is so big that more would pass the memory budget (an 8000 by 8000 one costs 768 MB
/// while decoding, so it is made one at a time).
pub fn workers_for(source_pixels: u64, cores: usize) -> usize {
    let by_cores = cores.saturating_sub(1).clamp(1, MOST_WORKERS);
    let by_memory = (MEMORY_BUDGET / (source_pixels.max(1) * BYTES_PER_PIXEL)).max(1) as usize;
    by_cores.min(by_memory)
}

/// Bytes the video will need at most: H.264 at CRF 20 is about 0.4 MB a second at 1080p; a GIF is
/// guessed at a quarter byte a pixel. Doubled for a margin, as the design asks.
pub fn bytes_needed(plan: &Plan) -> u64 {
    let (w, h) = plan.spec.out;
    let pixels = u64::from(w) * u64::from(h);
    let frames = plan.spec.frames.len() as u64;
    let guess = match plan.format {
        Format::Gif => frames * pixels / 4,
        _ => {
            let seconds =
                frames as f64 / f64::from(plan.fps) + f64::from(plan.hold) / f64::from(plan.fps);
            (seconds * 400_000.0 * (pixels as f64 / (1920.0 * 1080.0))) as u64
        }
    };
    guess.saturating_mul(2)
}

/// The room left on the disk holding `dir`, if the system says.
pub fn free_space(dir: &Path) -> Option<u64> {
    let dir = std::fs::canonicalize(dir).ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    disks
        .iter()
        .filter(|d| {
            dir.starts_with(d.mount_point()) || dir.starts_with(strip_verbatim(d.mount_point()))
        })
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}

/// `\\?\C:\x` from `canonicalize` against `C:\`.
fn strip_verbatim(p: &Path) -> PathBuf {
    p.to_string_lossy()
        .strip_prefix(r"\\?\")
        .map_or_else(|| p.to_path_buf(), PathBuf::from)
}

/// Where a video's pictures go as they are made.
pub trait Sink: Send {
    /// The next picture, shown `repeat` times (1, or more for the held end).
    fn push(&mut self, frame: &RgbImage, repeat: u32) -> Result<(), String>;
    /// All pictures are in: finish the file.
    fn finish(self: Box<Self>) -> Result<(), String>;
    /// Stop and drop what was made; the caller removes the partial file.
    fn abort(self: Box<Self>);
    /// A way to stop the encoder from another thread, even while `push` is blocked.
    fn interrupt(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        None
    }
}

/// What the sink is made for.
#[derive(Clone, Copy, Debug)]
pub struct Make {
    pub format: Format,
    pub out: (u32, u32),
    pub fps: u32,
}

/// Makes sinks, and says which formats can be made.
pub trait Encoder: Send + Sync {
    fn check(&self, format: Format) -> Result<(), String>;
    fn open(&self, make: Make, partial: &Path) -> Result<Box<dyn Sink>, String>;
}

/// FFmpeg for MP4 and WebM when it is there; the built-in encoder for GIF.
pub struct Native {
    pub ffmpeg: Option<Found>,
}

impl Encoder for Native {
    fn check(&self, format: Format) -> Result<(), String> {
        match (format, &self.ffmpeg) {
            (Format::Gif, _) => Ok(()),
            (_, None) => Err(tr("MP4 and WebM need FFmpeg. Get it below, or choose GIF.").into()),
            (Format::Mp4, Some(f)) if !f.h264 => {
                Err(tr("This FFmpeg can't make MP4. Choose WebM or GIF.").into())
            }
            (Format::Webm, Some(f)) if !f.vp9 => {
                Err(tr("This FFmpeg can't make WebM. Choose MP4 or GIF.").into())
            }
            _ => Ok(()),
        }
    }

    fn open(&self, make: Make, partial: &Path) -> Result<Box<dyn Sink>, String> {
        self.check(make.format)?;
        match (make.format, &self.ffmpeg) {
            (Format::Gif, _) => GifSink::open(make, partial).map(|s| Box::new(s) as Box<dyn Sink>),
            (_, Some(found)) => {
                FfmpegSink::open(found, make, partial).map(|s| Box::new(s) as Box<dyn Sink>)
            }
            _ => Err(tr("MP4 and WebM need FFmpeg. Get it below, or choose GIF.").into()),
        }
    }
}

/// Raw RGB frames piped to `ffmpeg`. Its words are kept (the last few) for the error sentence.
struct FfmpegSink {
    child: Arc<Mutex<std::process::Child>>,
    stdin: Option<std::process::ChildStdin>,
    said: Arc<Mutex<String>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl FfmpegSink {
    fn open(found: &Found, make: Make, partial: &Path) -> Result<FfmpegSink, String> {
        use std::process::Stdio;
        let size = format!("{}x{}", make.out.0, make.out.1);
        let fps = make.fps.to_string();
        let codec: &[&str] = match make.format {
            Format::Webm => &[
                "-c:v",
                "libvpx-vp9",
                "-crf",
                "32",
                "-b:v",
                "0",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "webm",
            ],
            _ => &[
                "-c:v",
                "libx264",
                "-preset",
                "medium",
                "-crf",
                "20",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
            ],
        };
        let mut child = ffmpeg::quiet(&found.exe)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args([
                "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &size, "-r", &fps, "-i", "-",
            ])
            .args(codec)
            .arg(partial)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| tr!("FFmpeg didn't start: {}", e))?;
        let stdin = child.stdin.take();
        let said = Arc::new(Mutex::new(String::new()));
        let reader = child.stderr.take().map(|mut err| {
            let said = said.clone();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 1024];
                while let Ok(n) = err.read(&mut buffer) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut said) = said.lock() {
                        said.push_str(&String::from_utf8_lossy(&buffer[..n]));
                        // Only the end matters, and a chatty build mustn't fill memory.
                        if said.len() > 4096 {
                            let cut = said.len() - 2048;
                            let cut = (cut..said.len())
                                .find(|&i| said.is_char_boundary(i))
                                .unwrap_or(said.len());
                            said.drain(..cut);
                        }
                    }
                }
            })
        });
        Ok(FfmpegSink {
            child: Arc::new(Mutex::new(child)),
            stdin,
            said,
            reader,
        })
    }

    /// Kills the program and waits for it.
    fn stop(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// The last line FFmpeg said, once it has gone.
    fn last_words(&mut self) -> String {
        self.stdin = None;
        self.stop();
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
        let said = self.said.lock().map(|s| s.clone()).unwrap_or_default();
        said.lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_owned()
    }
}

impl Sink for FfmpegSink {
    fn push(&mut self, frame: &RgbImage, repeat: u32) -> Result<(), String> {
        for _ in 0..repeat {
            let wrote = match self.stdin.as_mut() {
                Some(pipe) => pipe.write_all(frame.as_raw()),
                None => Err(std::io::Error::other("closed")),
            };
            if wrote.is_err() {
                let words = self.last_words();
                return Err(match words.is_empty() {
                    true => tr("FFmpeg stopped before the video was done").into(),
                    false => tr!("FFmpeg stopped: {}", words),
                });
            }
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), String> {
        self.stdin = None;
        let status = self
            .child
            .lock()
            .map_err(|_| "ffmpeg is gone".to_owned())?
            .wait()
            .map_err(|e| e.to_string())?;
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
        if status.success() {
            return Ok(());
        }
        let words = self.last_words();
        Err(match words.is_empty() {
            true => tr("FFmpeg couldn't finish the video").into(),
            false => tr!("FFmpeg couldn't finish the video: {}", words),
        })
    }

    fn abort(mut self: Box<Self>) {
        let _ = self.last_words();
    }

    fn interrupt(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        let child = self.child.clone();
        Some(Arc::new(move || {
            if let Ok(mut child) = child.lock() {
                let _ = child.kill();
            }
        }))
    }
}

impl Drop for FfmpegSink {
    /// A run that ends any other way (a panic, say) never leaves FFmpeg running.
    fn drop(&mut self) {
        self.stdin = None;
        self.stop();
    }
}

/// The built-in GIF encoder (the `image` crate's), looping for ever.
struct GifSink {
    encoder: image::codecs::gif::GifEncoder<std::io::BufWriter<Capture>>,
    failed: Arc<Mutex<Option<String>>>,
    partial: PathBuf,
    fps: u32,
}

/// A file that remembers the first thing that went wrong with it: the encoder's drop writes the
/// trailer and flushes, and says nothing of a failure.
struct Capture {
    file: std::fs::File,
    failed: Arc<Mutex<Option<String>>>,
}

impl Capture {
    fn note(&self, e: &std::io::Error) {
        if let Ok(mut failed) = self.failed.lock() {
            failed.get_or_insert_with(|| e.to_string());
        }
    }
}

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.file.write(bytes).inspect_err(|e| self.note(e))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush().inspect_err(|e| self.note(e))
    }
}

impl GifSink {
    fn open(make: Make, partial: &Path) -> Result<GifSink, String> {
        let file = std::fs::File::create(partial).map_err(|e| e.to_string())?;
        let failed = Arc::new(Mutex::new(None));
        let capture = Capture {
            file,
            failed: failed.clone(),
        };
        let mut encoder =
            image::codecs::gif::GifEncoder::new_with_speed(std::io::BufWriter::new(capture), 10);
        encoder
            .set_repeat(image::codecs::gif::Repeat::Infinite)
            .map_err(|e| e.to_string())?;
        Ok(GifSink {
            encoder,
            failed,
            partial: partial.to_path_buf(),
            fps: make.fps.max(1),
        })
    }
}

impl Sink for GifSink {
    fn push(&mut self, frame: &RgbImage, repeat: u32) -> Result<(), String> {
        let rgba = image::DynamicImage::ImageRgb8(frame.clone()).to_rgba8();
        // One picture with a longer delay, not the same picture many times over.
        let delay = image::Delay::from_numer_denom_ms(1000 * repeat.max(1), self.fps);
        self.encoder
            .encode_frame(image::Frame::from_parts(rgba, 0, 0, delay))
            .map_err(|e| e.to_string())?;
        match self.failed.lock().ok().and_then(|f| f.clone()) {
            Some(e) => Err(tr!("The GIF couldn't be written: {}", e)),
            None => Ok(()),
        }
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        // Dropping the encoder writes the trailer; the writer is flushed with it.
        let (failed, partial) = (self.failed.clone(), self.partial.clone());
        drop(self.encoder);
        if let Some(e) = failed.lock().ok().and_then(|f| f.clone()) {
            return Err(tr!("The GIF couldn't be written: {}", e));
        }
        // A whole GIF ends with the trailer byte.
        let mut last = [0u8; 1];
        let whole = std::fs::File::open(&partial)
            .and_then(|mut f| {
                use std::io::{Seek, SeekFrom};
                f.seek(SeekFrom::End(-1))?;
                f.read_exact(&mut last)
            })
            .is_ok()
            && last[0] == 0x3b;
        if !whole {
            return Err(tr("The GIF was cut short and was thrown away").into());
        }
        Ok(())
    }

    fn abort(self: Box<Self>) {}
}

/// How far a run is, for the window.
pub struct Progress {
    pub total: AtomicUsize,
    pub done: AtomicUsize,
    pub cancel: AtomicBool,
    /// The system couldn't say how much room the folder has, so none was checked.
    pub room_unknown: AtomicBool,
    started: Instant,
}

impl Default for Progress {
    fn default() -> Self {
        Progress {
            total: AtomicUsize::new(0),
            done: AtomicUsize::new(0),
            cancel: AtomicBool::new(false),
            room_unknown: AtomicBool::new(false),
            started: Instant::now(),
        }
    }
}

impl Progress {
    pub fn done(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> usize {
        self.total.load(Ordering::Relaxed)
    }

    pub fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// 0 to 1.
    pub fn share(&self) -> f32 {
        (self.done() as f32 / self.total().max(1) as f32).min(1.0)
    }

    /// Time left at the speed so far; `None` before the first picture.
    pub fn eta(&self) -> Option<Duration> {
        let (done, total) = (self.done(), self.total());
        if done == 0 || done >= total {
            return None;
        }
        let per = self.started.elapsed().as_secs_f64() / done as f64;
        Some(Duration::from_secs_f64(per * (total - done) as f64))
    }
}

/// A finished video, as `made.json` keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    pub path: PathBuf,
    pub sha: String,
    pub bytes: u64,
    /// Milliseconds since 1970.
    pub at: u64,
    pub project: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Made { made: Made, skipped: usize },
    Stopped,
    Failed(String),
}

/// What a run needs.
pub struct Request {
    pub plan: Plan,
    pub dir: PathBuf,
    pub own: PathBuf,
    pub chosen: Option<PathBuf>,
}

/// Videos go to RimHub's own folder or the one the player chose, and nowhere else.
pub fn place(own: &Path, chosen: Option<&Path>, dir: &Path) -> Result<(), String> {
    if dir == videos_dir(own) || chosen.is_some_and(|c| c == dir) {
        Ok(())
    } else {
        Err(tr("Videos are written only to RimHub's folder or the one you chose").into())
    }
}

/// A file name for the video: the project's name and the years it covers, with nothing a file
/// name can't hold.
pub fn file_stem(plan: &Plan) -> String {
    let clean: String = plan
        .project
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let mut name = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    name = name.trim_matches(|c: char| c == '.' || c == ' ').to_owned();
    if name.is_empty() {
        name = "Timelapse".into();
    }
    let name: String = name.chars().take(80).collect();
    match plan.years {
        (Some(a), Some(b)) if a != b => format!("{name} {a}\u{2013}{b}"),
        (Some(a), _) => format!("{name} {a}"),
        _ => name,
    }
}

/// Puts the finished `partial` at `<stem>.<ext>` (then `<stem> (2).<ext>`, ...), never over a
/// file that is there. A hard link fails when the name is taken, so the check and the claim are
/// one step; the partial is removed after. Where hard links aren't supported the file is renamed
/// to the first name that is free (a tiny window for a race, with nothing else writing there).
fn publish(partial: &Path, dir: &Path, stem: &str, ext: &str) -> Result<PathBuf, String> {
    for n in 1..=999u32 {
        let name = match n {
            1 => format!("{stem}.{ext}"),
            n => format!("{stem} ({n}).{ext}"),
        };
        let path = dir.join(name);
        match std::fs::hard_link(partial, &path) {
            Ok(()) => {
                let _ = std::fs::remove_file(partial);
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                if path.exists() {
                    continue;
                }
                std::fs::rename(partial, &path).map_err(|e| e.to_string())?;
                return Ok(path);
            }
        }
    }
    Err(tr("There are too many videos of that name already").into())
}

/// Removes partial videos a stopped or crashed run left in `dir`.
pub fn clear_stale(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let ours = name.contains(PARTIAL)
            && ["mp4", "webm", "gif"]
                .iter()
                .any(|x| name.ends_with(&format!(".{x}")));
        if ours && e.path().is_file() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn hash_file(path: &Path) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut bytes = 0u64;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        bytes += n as u64;
    }
    let hex = hash.finalize().iter().fold(String::new(), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    });
    Ok((hex, bytes))
}

/// One picture of the plan, composed at the video's size; `None` if it can't be read.
fn make(spec: &Spec, i: usize) -> Option<RgbImage> {
    let frame = spec.frames.get(i)?;
    let source = image::ImageReader::open(&frame.path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .to_rgb8();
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

enum Stop {
    Cancelled,
    Failed(String),
}

/// Decodes and composes on workers, puts the pictures in order, and feeds the sink. Returns the
/// number of pictures that couldn't be read (left out of the video).
fn pipe(
    plan: &Plan,
    sink: &mut Box<dyn Sink>,
    progress: &Progress,
    wake: &dyn Fn(),
) -> Result<usize, Stop> {
    let n = plan.spec.frames.len();
    let workers = workers_for(
        plan.source_pixels,
        std::thread::available_parallelism().map_or(2, usize::from),
    );
    let window = QUEUE.max(workers);
    let next = AtomicUsize::new(0);
    let written = AtomicUsize::new(0);
    let halt = AtomicBool::new(false);
    let interrupt = sink.interrupt();
    let (send, receive) = channel::<(usize, Option<RgbImage>)>();
    let mut skipped = 0usize;
    let mut failure: Option<String> = None;
    std::thread::scope(|scope| {
        if let Some(interrupt) = interrupt {
            // A push can block on a full pipe; this stops the encoder from outside.
            let halt = &halt;
            scope.spawn(move || {
                while !halt.load(Ordering::Relaxed) {
                    if progress.stopped() {
                        interrupt();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
        }
        for _ in 0..workers {
            let send = send.clone();
            let (next, written, halt) = (&next, &written, &halt);
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        return;
                    }
                    // Not further ahead than the queue: memory stays bounded.
                    while i >= written.load(Ordering::Relaxed) + window {
                        if halt.load(Ordering::Relaxed) || progress.stopped() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    if halt.load(Ordering::Relaxed) || progress.stopped() {
                        return;
                    }
                    if send.send((i, make(&plan.spec, i))).is_err() {
                        return;
                    }
                }
            });
        }
        drop(send);
        let mut pending: BTreeMap<usize, Option<RgbImage>> = BTreeMap::new();
        let mut held: Option<RgbImage> = None;
        let mut want = 0usize;
        let mut last_wake = Instant::now();
        while want < n {
            if progress.stopped() {
                break;
            }
            match receive.recv_timeout(Duration::from_millis(50)) {
                Ok((i, image)) => {
                    pending.insert(i, image);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
            while let Some(image) = pending.remove(&want) {
                match image {
                    Some(image) => {
                        // A picture is pushed when the next one has come, so the last can be held.
                        if let Some(before) = held.replace(image)
                            && let Err(e) = sink.push(&before, 1)
                        {
                            failure = Some(e);
                        }
                    }
                    None => skipped += 1,
                }
                want += 1;
                written.store(want, Ordering::Relaxed);
                progress.done.store(want, Ordering::Relaxed);
                if failure.is_some() {
                    break;
                }
            }
            if last_wake.elapsed() > Duration::from_millis(100) {
                last_wake = Instant::now();
                wake();
            }
            if failure.is_some() {
                break;
            }
        }
        if failure.is_none()
            && want >= n
            && let Some(last) = held.take()
            && let Err(e) = sink.push(&last, 1 + plan.hold)
        {
            failure = Some(e);
        }
        halt.store(true, Ordering::Relaxed);
        // Workers waiting to send see the channel close.
        drop(receive);
    });
    if progress.stopped() {
        return Err(Stop::Cancelled);
    }
    if let Some(e) = failure {
        return Err(Stop::Failed(e));
    }
    if skipped >= n {
        return Err(Stop::Failed(
            tr("None of the pictures could be read").into(),
        ));
    }
    Ok(skipped)
}

fn mb(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1 << 20))
}

/// Makes the video. Blocks; call it on a thread. `space` says how much room a folder has.
pub fn render(
    req: &Request,
    encoder: &dyn Encoder,
    space: &dyn Fn(&Path) -> Option<u64>,
    progress: &Progress,
    wake: &dyn Fn(),
) -> Outcome {
    let plan = &req.plan;
    if let Err(e) = place(&req.own, req.chosen.as_deref(), &req.dir) {
        return Outcome::Failed(e);
    }
    progress
        .total
        .store(plan.spec.frames.len(), Ordering::Relaxed);
    if plan.spec.frames.is_empty() {
        return Outcome::Failed(tr("There are no pictures to make a video of").into());
    }
    if let Err(e) = std::fs::create_dir_all(&req.dir) {
        return Outcome::Failed(e.to_string());
    }
    clear_stale(&req.dir);
    let needed = bytes_needed(plan);
    match space(&req.dir) {
        Some(free) if free < needed => {
            return Outcome::Failed(tr!(
                "Not enough room for the video: about {} needed, {} free",
                mb(needed),
                mb(free)
            ));
        }
        Some(_) => {}
        // Some disks (network shares) can't be asked. The video goes ahead, and the card says
        // it wasn't checked, rather than refusing a perfectly good folder.
        None => progress.room_unknown.store(true, Ordering::Relaxed),
    }
    let ext = extension(plan.format);
    let stem = file_stem(plan);
    let partial = req.dir.join(format!("{stem}{PARTIAL}{ext}"));
    let undo = || {
        let _ = std::fs::remove_file(&partial);
    };
    let make = Make {
        format: plan.format,
        out: plan.spec.out,
        fps: plan.fps,
    };
    let mut sink = match encoder.open(make, &partial) {
        Ok(s) => s,
        Err(e) => {
            undo();
            return Outcome::Failed(e);
        }
    };
    let skipped = match pipe(plan, &mut sink, progress, wake) {
        Ok(skipped) => skipped,
        Err(stop) => {
            sink.abort();
            undo();
            return match stop {
                Stop::Cancelled => Outcome::Stopped,
                Stop::Failed(e) => Outcome::Failed(e),
            };
        }
    };
    if let Err(e) = sink.finish() {
        undo();
        return Outcome::Failed(e);
    }
    let (sha, bytes) = match hash_file(&partial) {
        Ok(h) => h,
        Err(e) => {
            undo();
            return Outcome::Failed(e.to_string());
        }
    };
    let final_path = match publish(&partial, &req.dir, &stem, ext) {
        Ok(p) => p,
        Err(e) => {
            undo();
            return Outcome::Failed(e);
        }
    };
    let made = Made {
        path: final_path,
        sha,
        bytes,
        at: project::now_ms(),
        project: plan.project.clone(),
    };
    let _ = record(&req.own, &made);
    Outcome::Made { made, skipped }
}

/// Adds the video to `made.json`, the newest last, keeping the latest [`MOST_MADE`].
fn record(own: &Path, made: &Made) -> Result<(), String> {
    let file = made_file(own);
    let mut all: Vec<Made> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    all.push(made.clone());
    if all.len() > MOST_MADE {
        all.drain(..all.len() - MOST_MADE);
    }
    let json = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let temp = file.with_extension(format!("{}.tmp", project::unique()));
    std::fs::write(&temp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, &file).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

/// Deletes `path` if it is still the file with hash `sha`. A changed file is left alone.
pub fn delete_if_unchanged(path: &Path, sha: &str) -> Result<String, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match hash_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(tr!("{} was already gone", name)),
        Err(e) => Err(e.to_string()),
        Ok((now, _)) if now != sha => Err(tr!(
            "{} has changed since RimHub made it, so it was kept",
            name
        )),
        Ok(_) => {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
            Ok(tr!("Deleted {}", name))
        }
    }
}

/// What the screen knows of a finished run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Made { made: Made, skipped: usize },
    Stopped,
    Failed(String),
}

pub struct Running {
    pub progress: Arc<Progress>,
    pub format: Format,
}

pub struct State {
    /// Tests put their own encoder here; otherwise FFmpeg and the GIF encoder are used.
    pub encoder: Option<Arc<dyn Encoder>>,
    pub space: fn(&Path) -> Option<u64>,
    pub running: Option<Running>,
    pub done: Option<Done>,
    /// What the last take-back said.
    pub said: Option<String>,
    /// Said of the last run: the folder's room couldn't be checked.
    pub warning: Option<String>,
    /// The latest videos `made.json` knows of that are still on the disk, newest last.
    pub made: Vec<Made>,
    loading: Option<Receiver<Vec<Made>>>,
    receive: Option<Receiver<(Outcome, String)>>,
    taking: Option<(u64, Receiver<Result<String, String>>)>,
    cleared: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            encoder: None,
            space: free_space,
            running: None,
            done: None,
            said: None,
            warning: None,
            made: Vec::new(),
            loading: None,
            receive: None,
            taking: None,
            cleared: false,
        }
    }
}

/// Scenes: a video half made (`done` of `total` pictures, a minute in), with FFmpeg found.
pub fn made_up_running(s: &mut App, done: usize, total: usize) {
    let progress = Progress {
        started: Instant::now()
            .checked_sub(Duration::from_secs(60))
            .unwrap_or_else(Instant::now),
        ..Progress::default()
    };
    progress.total.store(total, Ordering::Relaxed);
    progress.done.store(done, Ordering::Relaxed);
    s.timelapse.ffmpeg.status = ffmpeg::Status::Found(Found {
        exe: PathBuf::from("ffmpeg"),
        version: "8.1.4".into(),
        h264: true,
        vp9: true,
        from: ffmpeg::Origin::Own,
    });
    s.timelapse.export.running = Some(Running {
        progress: Arc::new(progress),
        format: Format::Mp4,
    });
}

/// Stops a video being made, if one is (the window is closing or the project is).
pub fn cancel(s: &App) {
    if let Some(r) = &s.timelapse.export.running {
        r.progress.cancel();
    }
}

/// Whether a video is being made.
pub fn running(s: &App) -> bool {
    s.timelapse.export.running.is_some()
}

/// Where videos go now: the folder the player chose, else RimHub's own.
pub fn folder(s: &App) -> PathBuf {
    match &s.settings.prefs.video_folder {
        Some(c) => PathBuf::from(c),
        None => videos_dir(&editor::data(s)),
    }
}

/// The screen came into view: leftovers of a run that was cut short are cleared, once.
pub fn wanted(s: &mut App) {
    if s.timelapse.export.cleared {
        return;
    }
    s.timelapse.export.cleared = true;
    let own = editor::data(s);
    let mut dirs = vec![videos_dir(&own)];
    dirs.extend(s.settings.prefs.video_folder.clone().map(PathBuf::from));
    let work = move || {
        dirs.iter().for_each(|d| clear_stale(d));
        load_made(&own)
    };
    match s.waker.clone().filter(|_| !rune::is_headless()) {
        None => {
            let made = work();
            known(s, made);
        }
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(work());
                waker();
            });
            s.timelapse.export.loading = Some(receive);
        }
    }
}

/// Videos `made.json` records, the latest [`SHOWN_MADE`], those still on the disk. Blocks.
pub fn load_made(own: &Path) -> Vec<Made> {
    let all: Vec<Made> = std::fs::read_to_string(made_file(own))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let from = all.len().saturating_sub(SHOWN_MADE);
    all[from..]
        .iter()
        .filter(|m| m.path.is_file())
        .cloned()
        .collect()
}

/// What `made.json` said at start: the newest video is the one the done row offers, unless a
/// run has already given its own.
fn known(s: &mut App, made: Vec<Made>) {
    if s.timelapse.export.done.is_none()
        && let Some(last) = made.last()
    {
        s.timelapse.export.done = Some(Done::Made {
            made: last.clone(),
            skipped: 0,
        });
    }
    s.timelapse.export.made = made;
}

/// Lands a finished run or take-back. Returns whether the screen changed.
pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    if let Some(receive) = &s.timelapse.export.loading {
        match receive.try_recv() {
            Ok(made) => {
                s.timelapse.export.loading = None;
                known(s, made);
                changed = true;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => s.timelapse.export.loading = None,
        }
    }
    if let Some(receive) = &s.timelapse.export.receive {
        match receive.try_recv() {
            Ok((outcome, colony)) => {
                s.timelapse.export.receive = None;
                landed(s, outcome, &colony);
                changed = true;
            }
            Err(TryRecvError::Empty) => changed |= s.timelapse.export.running.is_some(),
            Err(TryRecvError::Disconnected) => {
                s.timelapse.export.receive = None;
                s.timelapse.export.running = None;
                s.timelapse.export.done =
                    Some(Done::Failed(tr("The video stopped unexpectedly").into()));
                changed = true;
            }
        }
    }
    if let Some((id, receive)) = &s.timelapse.export.taking {
        let id = *id;
        match receive.try_recv() {
            Ok(result) => {
                s.timelapse.export.taking = None;
                if let Ok(said) = &result {
                    s.history.took_back(id);
                    s.timelapse.export.said = Some(said.clone());
                } else if let Err(why) = &result {
                    s.timelapse.export.said = Some(why.clone());
                }
                changed = true;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => s.timelapse.export.taking = None,
        }
    }
    changed
}

fn landed(s: &mut App, outcome: Outcome, colony: &str) {
    if let Some(r) = s.timelapse.export.running.take() {
        s.timelapse.export.warning = r.progress.room_unknown.load(Ordering::Relaxed).then(|| {
            tr("RimHub couldn't tell how much room the folder has, so it didn't check").to_owned()
        });
    }
    s.timelapse.export.done = Some(match outcome {
        Outcome::Made { made, skipped } => {
            let undo = json!({
                "path": made.path,
                "sha": made.sha,
                "bytes": made.bytes,
            });
            s.history.note(
                JOURNAL,
                "image",
                tr!("Exported a timelapse of {}", colony),
                undo,
            );
            let list = &mut s.timelapse.export.made;
            list.push(made.clone());
            if list.len() > SHOWN_MADE {
                list.remove(0);
            }
            Done::Made { made, skipped }
        }
        Outcome::Stopped => Done::Stopped,
        Outcome::Failed(e) => Done::Failed(e),
    });
}

/// The journal's take-back: deletes the video if its hash is still the recorded one.
pub fn take_back(app: &mut App, entry: &Entry) -> Result<String, String> {
    let unreadable = || tr("This change can't be read, so it can't be taken back").to_owned();
    let path = entry
        .undo
        .get("path")
        .and_then(|p| p.as_str())
        .map(PathBuf::from)
        .ok_or_else(unreadable)?;
    let sha = entry
        .undo
        .get("sha")
        .and_then(|p| p.as_str())
        .map(str::to_owned)
        .ok_or_else(unreadable)?;
    if app.timelapse.export.taking.is_some() {
        return Err(tr("Already checking a video").into());
    }
    let id = entry.id;
    match app.waker.clone().filter(|_| !rune::is_headless()) {
        None => {
            let said = delete_if_unchanged(&path, &sha)?;
            app.history.took_back(id);
            app.timelapse.export.said = Some(said.clone());
            Ok(said)
        }
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(delete_if_unchanged(&path, &sha));
                waker();
            });
            app.timelapse.export.taking = Some((id, receive));
            Ok(tr("Checking the video before deleting it…").into())
        }
    }
}

/// Handles the `TimelapseOut`, `TimelapseExport`, `TimelapseExportCancel` and `TimelapseMade*`
/// actions.
pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::TimelapseOut { path } => {
            match path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
                None => {
                    s.settings.prefs.video_folder = None;
                    s.settings.changed();
                    Ok(tr("Videos go to RimHub's own folder").into())
                }
                Some(p) => {
                    let dir = PathBuf::from(p);
                    if !dir.is_absolute() {
                        return Err(tr("Choose a folder by its full path").into());
                    }
                    if !dir.is_dir() {
                        return Err(tr("That folder doesn't exist").into());
                    }
                    s.settings.prefs.video_folder = Some(p.to_owned());
                    s.settings.changed();
                    Ok(tr!("Videos will go to {}", dir.display()))
                }
            }
        }
        Action::TimelapseExport => start(s),
        Action::TimelapseExportCancel => match &s.timelapse.export.running {
            Some(r) => {
                r.progress.cancel();
                Ok(tr("Stopping…").into())
            }
            None => Err(tr("No video is being made").into()),
        },
        Action::TimelapseMadeOpen => {
            let made = made_of(s)?;
            s.opening.push(crate::info::Opening::Folder(made.path));
            Ok(tr("Opening the video").into())
        }
        Action::TimelapseMadeShow => {
            let made = made_of(s)?;
            let dir = made
                .path
                .parent()
                .ok_or_else(|| tr("That video has no folder").to_owned())?
                .to_path_buf();
            s.opening.push(crate::info::Opening::Folder(dir));
            Ok(tr("Opening the folder").into())
        }
        _ => Err(tr("Not an export action").into()),
    }
}

fn made_of(s: &App) -> Result<Made, String> {
    match &s.timelapse.export.done {
        Some(Done::Made { made, .. }) => Ok(made.clone()),
        _ => Err(tr("No video has been made yet").into()),
    }
}

fn start(s: &mut App) -> Result<String, String> {
    if running(s) {
        return Err(tr("A video is already being made").into());
    }
    let ed = s
        .timelapse
        .editor
        .as_ref()
        .ok_or_else(|| tr("Open a timelapse first").to_owned())?;
    let colony = s
        .timelapse
        .found
        .as_ref()
        .and_then(|f| f.colonies.iter().find(|c| c.id == ed.project.colony))
        .ok_or_else(|| tr("No colony by that name. Look for pictures first.").to_owned())?;
    let plan = plan(ed, colony);
    if plan.spec.frames.is_empty() {
        return Err(tr("There are no pictures to make a video of").into());
    }
    let encoder: Arc<dyn Encoder> = s.timelapse.export.encoder.clone().unwrap_or_else(|| {
        Arc::new(Native {
            ffmpeg: s.timelapse.ffmpeg.found().cloned(),
        })
    });
    encoder.check(plan.format)?;
    let own = editor::data(s);
    let chosen = s.settings.prefs.video_folder.clone().map(PathBuf::from);
    let request = Request {
        dir: chosen.clone().unwrap_or_else(|| videos_dir(&own)),
        plan,
        own,
        chosen,
    };
    let progress = Arc::new(Progress::default());
    progress
        .total
        .store(request.plan.spec.frames.len(), Ordering::Relaxed);
    let (colony, format, space) = (
        request.plan.colony.clone(),
        request.plan.format,
        s.timelapse.export.space,
    );
    s.timelapse.export.done = None;
    s.timelapse.export.said = None;
    s.timelapse.export.warning = None;
    let shared = progress.clone();
    let waker = s.waker.clone().filter(|_| !rune::is_headless());
    let work = move |wake: &dyn Fn()| render(&request, &*encoder, &space, &shared, wake);
    s.timelapse.export.running = Some(Running { progress, format });
    match waker {
        None => {
            let outcome = work(&|| {});
            landed(s, outcome, &colony);
        }
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::Builder::new()
                .name("rimhub-timelapse-export".into())
                .spawn(move || {
                    let outcome = work(&|| waker());
                    let _ = send.send((outcome, colony));
                    waker();
                })
                .map_err(|e| e.to_string())?;
            s.timelapse.export.receive = Some(receive);
        }
    }
    Ok(tr("Making the video…").into())
}

#[cfg(test)]
mod tests;
