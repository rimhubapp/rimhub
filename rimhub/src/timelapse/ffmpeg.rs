//! FFmpeg, the encoder for MP4 and WebM (design/timelapse.md 6.1). It is found, never bundled
//! (GPL): RimHub's own copy under `<data>/RimHub/tools/ffmpeg/<version>/`, then a path the player
//! chose, then `ffmpeg` on the PATH. On Windows one click downloads a pinned static build,
//! checks its sha256, and unpacks `ffmpeg.exe` alone into that folder. Nothing is put on the PATH.
//! Elsewhere the screen shows the install command and "Find again".
//!
//! Detection and the download run on threads, behind two seams (`Runner` for programs, `Web`
//! for the one download) so tests never start a program or touch the network.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::app::{Action, App};
use crate::language::tr;
use crate::tr;

/// The pinned build: BtbN's FFmpeg-Builds (now the FFmpeg-Builds GitHub org), the static GPL win64
/// zip of the 8.1 branch from a dated month-end release. The checksum is the one published in
/// that release's `checksums.sha256`.
///
/// Bump policy: upstream prunes daily autobuilds after about 14 days but keeps the month-end
/// ones for two years, so only a month-end tag (`autobuild-YYYY-MM-<last day>-HH-MM`) is ever
/// pinned. Move to a newer month-end build when the branch moves on, or well before two years
/// pass. Change URL, SHA256 and VERSION together.
pub const VERSION: &str = "8.1.3";
pub const URL: &str = "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n8.1.3-1018-g945159fc5b-win64-gpl-8.1.zip";
pub const SHA256: &str = "69f58130894c67902d03a475cc3faec8ed621118f803b32a954d430035762264";
/// The zip's size, with a little room: a download that runs past it is stopped.
pub const MOST_ZIP_BYTES: u64 = 220 << 20;
/// `ffmpeg.exe` unpacked from it.
const MOST_EXE_BYTES: u64 = 700 << 20;
/// Each detection command is given this long.
pub const TIMEOUT: Duration = Duration::from_secs(2);

pub const INSTALL_LINUX: &str = "sudo apt install ffmpeg";
pub const INSTALL_MAC: &str = "brew install ffmpeg";

/// The command to show where there is no one-click download.
pub fn install_command() -> &'static str {
    if cfg!(target_os = "macos") {
        INSTALL_MAC
    } else {
        INSTALL_LINUX
    }
}

/// One-click download exists here.
pub fn can_download() -> bool {
    cfg!(all(target_os = "windows", target_arch = "x86_64"))
}

/// Where an FFmpeg came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// RimHub's own copy.
    Own,
    /// The path the player chose.
    Chosen,
    /// `ffmpeg` on the PATH.
    Path,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub exe: PathBuf,
    pub version: String,
    pub h264: bool,
    pub vp9: bool,
    pub from: Origin,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Not looked for yet.
    #[default]
    Unknown,
    Found(Found),
    Missing,
}

/// Runs a program and gives its output; the one place a program is started for detection.
pub trait Runner: Send + Sync {
    /// Blocks up to `timeout`: stdout of `exe args`, or why there is none.
    fn run(&self, exe: &Path, args: &[&str], timeout: Duration) -> Result<String, String>;
}

/// The system's programs, with no console window and a time limit.
pub struct Real;

/// A command that shows no console window (Windows) and reads nothing.
pub fn quiet(exe: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

impl Runner for Real {
    fn run(&self, exe: &Path, args: &[&str], timeout: Duration) -> Result<String, String> {
        use std::process::Stdio;
        let mut child = quiet(exe)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut out = child.stdout.take().ok_or("no output")?;
        let (send, receive) = channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            // A build that prints more than this is not an FFmpeg listing worth reading.
            let _ = (&mut out).take(4 << 20).read_to_end(&mut bytes);
            let _ = send.send(bytes);
        });
        match receive.recv_timeout(timeout) {
            Ok(bytes) => {
                let _ = child.wait();
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(tr("It didn't answer in time").into())
            }
        }
    }
}

/// For made-up runs and tests: knows no program.
pub struct Nothing;

impl Runner for Nothing {
    fn run(&self, _: &Path, _: &[&str], _: Duration) -> Result<String, String> {
        Err(tr("No program runs in this window").into())
    }
}

/// `ffmpeg version 8.1.4-...` to `8.1.4-...`.
fn version_of(listing: &str) -> Option<String> {
    let line = listing.lines().next()?;
    let rest = line.trim().strip_prefix("ffmpeg version ")?;
    Some(rest.split_whitespace().next()?.to_owned())
}

fn has_encoder(listing: &str, name: &str) -> bool {
    listing
        .lines()
        .any(|l| l.split_whitespace().nth(1) == Some(name))
}

/// Asks one candidate for its version and encoders.
fn ask(runner: &dyn Runner, exe: &Path, from: Origin) -> Option<Found> {
    let said = runner
        .run(exe, &["-hide_banner", "-version"], TIMEOUT)
        .ok()?;
    let version = version_of(&said)?;
    let encoders = runner
        .run(exe, &["-hide_banner", "-encoders"], TIMEOUT)
        .unwrap_or_default();
    Some(Found {
        exe: exe.to_path_buf(),
        version,
        h264: has_encoder(&encoders, "libx264"),
        vp9: has_encoder(&encoders, "libvpx-vp9"),
        from,
    })
}

/// `<own>/tools/ffmpeg`: the only place anything of FFmpeg's is written.
pub fn tools(own: &Path) -> PathBuf {
    own.join("tools").join("ffmpeg")
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

/// RimHub's own copy, if one is unpacked: the pinned version's folder, else any other.
fn own_copy(own: &Path) -> Option<PathBuf> {
    let root = tools(own);
    let pinned = root.join(VERSION).join(exe_name());
    if pinned.is_file() {
        return Some(pinned);
    }
    std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .map(|e| e.path().join(exe_name()))
        .find(|p| p.is_file())
}

/// RimHub's copy, then the player's path, then the PATH. Blocks (a few seconds at most).
pub fn detect(runner: &dyn Runner, own: &Path, chosen: Option<&str>) -> Status {
    let mut tries: Vec<(PathBuf, Origin)> = Vec::new();
    tries.extend(own_copy(own).map(|p| (p, Origin::Own)));
    tries.extend(
        chosen
            .filter(|c| !c.trim().is_empty())
            .map(|c| (PathBuf::from(c), Origin::Chosen)),
    );
    tries.push((PathBuf::from("ffmpeg"), Origin::Path));
    tries
        .into_iter()
        .find_map(|(exe, from)| ask(runner, &exe, from))
        .map_or(Status::Missing, Status::Found)
}

/// Where a download's bytes come from; the one place the network is asked.
pub trait Web: Send + Sync {
    /// Blocks: writes the body of `url` to `out`, telling `said` how many bytes of how many
    /// (when known) are in, stopping early when `cancel` is set or the body passes `limit`.
    fn download(
        &self,
        url: &str,
        out: &mut dyn Write,
        limit: u64,
        said: &(dyn Fn(u64, Option<u64>) + Sync),
        cancel: &AtomicBool,
    ) -> Result<(), String>;
}

pub struct Site;

impl Web for Site {
    fn download(
        &self,
        url: &str,
        out: &mut dyn Write,
        limit: u64,
        said: &(dyn Fn(u64, Option<u64>) + Sync),
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_global(Some(Duration::from_secs(30 * 60)))
            .user_agent(format!(
                "{}/{}",
                crate::brand::NAME,
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .new_agent();
        let mut answer = agent.get(url).call().map_err(|e| e.to_string())?;
        let total = answer
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        let mut body = answer.body_mut().as_reader();
        let mut buffer = vec![0u8; 64 << 10];
        let mut have = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(tr("Stopped").into());
            }
            let n = body.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(());
            }
            have += n as u64;
            if have > limit {
                return Err(tr("The download is larger than expected").into());
            }
            out.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
            said(have, total);
        }
    }
}

/// A writer that hashes and counts what passes through it.
struct Hashing<W: Write> {
    inner: W,
    hash: Sha256,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(bytes)?;
        self.hash.update(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Removes leftovers of a download that was cut short.
fn clear_partials(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "partial") && p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// What a download is told: where from, what it must hash to, and the version's folder name.
pub struct Pinned<'a> {
    pub url: &'a str,
    pub sha256: &'a str,
    pub version: &'a str,
}

/// Downloads, checks and unpacks. Blocks. Writes only under `<own>/tools/ffmpeg/`; a failed or
/// stopped download leaves nothing there. Fails closed on a checksum that is not a sha256.
pub fn fetch(
    web: &dyn Web,
    own: &Path,
    pinned: &Pinned,
    said: &(dyn Fn(u64, Option<u64>) + Sync),
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let expected = pinned.sha256.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(
            tr("This build of RimHub has no checksum for FFmpeg, so it won't download it").into(),
        );
    }
    if !pinned
        .version
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        || pinned.version.is_empty()
    {
        return Err(tr("This build of RimHub has no FFmpeg version to put it under").into());
    }
    let root = tools(own);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    clear_partials(&root);
    let zip_path = root.join(format!("download-{}.partial", super::project::unique()));
    let result = (|| {
        let file = std::fs::File::create(&zip_path).map_err(|e| e.to_string())?;
        let mut sink = Hashing {
            inner: std::io::BufWriter::new(file),
            hash: Sha256::new(),
        };
        web.download(pinned.url, &mut sink, MOST_ZIP_BYTES, said, cancel)?;
        sink.flush().map_err(|e| e.to_string())?;
        let got = hex(&sink.hash.clone().finalize());
        drop(sink);
        if got != expected {
            return Err(tr("The download didn't match its checksum, so it was thrown away").into());
        }
        let folder = root.join(pinned.version);
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        unpack(&zip_path, &folder, &root)
    })();
    let _ = std::fs::remove_file(&zip_path);
    if result.is_err() {
        // Nothing is kept of a failed try, not even the empty version folder.
        let _ = std::fs::remove_dir(root.join(pinned.version));
    }
    result
}

/// Takes `ffmpeg.exe` (and nothing else) out of the zip into `folder`.
fn unpack(zip_path: &Path, folder: &Path, root: &Path) -> Result<PathBuf, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| tr("That isn't a zip file").to_owned())?;
    let wanted = ["bin/ffmpeg.exe", "ffmpeg.exe"];
    let mut at = None;
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index_raw(i) else {
            continue;
        };
        let Ok(name) = entry.name() else { continue };
        let name = name.replace('\\', "/");
        let name = name.trim_start_matches("./");
        let tail = name.split_once('/').map_or(name, |(_, rest)| rest);
        if !entry.is_dir() && (wanted.contains(&name) || wanted.contains(&tail)) {
            at = Some(i);
            break;
        }
    }
    let at = at.ok_or_else(|| tr("There is no ffmpeg.exe in that zip").to_owned())?;
    let entry = zip.by_index(at).map_err(|e| e.to_string())?;
    let partial = root.join(format!("ffmpeg-{}.partial", super::project::unique()));
    let written = (|| -> std::io::Result<()> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&partial)?);
        let n = std::io::copy(&mut entry.take(MOST_EXE_BYTES + 1), &mut out)?;
        if n > MOST_EXE_BYTES {
            return Err(std::io::Error::other(tr(
                "The ffmpeg.exe in that zip is larger than expected",
            )));
        }
        out.flush()
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(e.to_string());
    }
    let target = folder.join("ffmpeg.exe");
    std::fs::rename(&partial, &target).map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        e.to_string()
    })?;
    Ok(target)
}

/// Deletes RimHub's own copy, and only that: the folder `<own>/tools/ffmpeg`.
pub fn remove_own(own: &Path) -> Result<bool, String> {
    let root = tools(own);
    if !root.is_dir() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
    Ok(true)
}

/// A download under way, for the screen.
pub struct Getting {
    pub done: Arc<AtomicU64>,
    pub total: Arc<AtomicU64>,
    pub cancel: Arc<AtomicBool>,
}

impl Getting {
    /// 0 to 1, or `None` before the size is known.
    pub fn share(&self) -> Option<f32> {
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| (self.done.load(Ordering::Relaxed) as f32 / total as f32).min(1.0))
    }
}

pub struct State {
    pub status: Status,
    pub runner: Arc<dyn Runner>,
    /// `None` where nothing may be downloaded (made-up runs, headless).
    pub web: Option<Arc<dyn Web>>,
    /// The download to use; the pinned build unless a test says otherwise.
    pub pinned: Arc<dyn Fn() -> (String, String, String) + Send + Sync>,
    pub checking: bool,
    pub getting: Option<Getting>,
    /// Why the last download didn't land.
    pub error: Option<String>,
    cleared: bool,
    looking: Option<Receiver<Status>>,
    fetching: Option<Receiver<Result<PathBuf, String>>>,
}

impl Default for State {
    fn default() -> Self {
        State {
            status: Status::Unknown,
            runner: Arc::new(Nothing),
            web: None,
            pinned: Arc::new(|| (URL.to_owned(), SHA256.to_owned(), VERSION.to_owned())),
            checking: false,
            getting: None,
            error: None,
            cleared: false,
            looking: None,
            fetching: None,
        }
    }
}

impl Drop for State {
    /// A download in flight stops with the window; its thread removes what it wrote.
    fn drop(&mut self) {
        if let Some(g) = &self.getting {
            g.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl State {
    pub fn found(&self) -> Option<&Found> {
        match &self.status {
            Status::Found(f) => Some(f),
            _ => None,
        }
    }

    pub fn busy(&self) -> bool {
        self.checking || self.getting.is_some()
    }
}

/// Real programs and the real download for an installed game in a window.
pub fn attach(app: &mut App, headless: bool) {
    let real = app.game.is_some() && !headless;
    let state = &mut app.timelapse.ffmpeg;
    state.runner = if real {
        Arc::new(Real)
    } else {
        Arc::new(Nothing)
    };
    state.web = real.then(|| Arc::new(Site) as Arc<dyn Web>);
}

fn data(s: &App) -> PathBuf {
    super::editor::data(s)
}

/// Looks for FFmpeg on a thread (in place without a window to wake).
pub fn detect_soon(s: &mut App) {
    if s.timelapse.ffmpeg.looking.is_some() {
        return;
    }
    let (runner, own) = (s.timelapse.ffmpeg.runner.clone(), data(s));
    let chosen = s.settings.prefs.ffmpeg_path.clone();
    match s.waker.clone().filter(|_| !rune::is_headless()) {
        None => {
            s.timelapse.ffmpeg.status = detect(&*runner, &own, chosen.as_deref());
            s.timelapse.ffmpeg.checking = false;
        }
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(detect(&*runner, &own, chosen.as_deref()));
                waker();
            });
            s.timelapse.ffmpeg.looking = Some(receive);
            s.timelapse.ffmpeg.checking = true;
        }
    }
}

/// Looks once, when the screen has come into view.
pub fn wanted(s: &mut App) {
    if !s.timelapse.ffmpeg.cleared && s.timelapse.ffmpeg.getting.is_none() {
        // A download cut short by a crash left its pieces behind.
        s.timelapse.ffmpeg.cleared = true;
        let root = tools(&data(s));
        match s.waker.clone().filter(|_| !rune::is_headless()) {
            None => clear_partials(&root),
            Some(_) => {
                std::thread::spawn(move || clear_partials(&root));
            }
        }
    }
    if s.timelapse.ffmpeg.status == Status::Unknown && !s.timelapse.ffmpeg.busy() {
        detect_soon(s);
    }
}

/// Lands a finished look or download. Returns whether the screen changed.
pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    if let Some(receive) = &s.timelapse.ffmpeg.looking {
        match receive.try_recv() {
            Ok(status) => {
                s.timelapse.ffmpeg.looking = None;
                s.timelapse.ffmpeg.checking = false;
                s.timelapse.ffmpeg.status = status;
                changed = true;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                s.timelapse.ffmpeg.looking = None;
                s.timelapse.ffmpeg.checking = false;
            }
        }
    }
    if let Some(receive) = &s.timelapse.ffmpeg.fetching {
        match receive.try_recv() {
            Ok(result) => {
                s.timelapse.ffmpeg.fetching = None;
                landed(s, result);
                changed = true;
            }
            Err(TryRecvError::Empty) => {
                // Bytes arrive between wakes; the bar follows the next poll.
                changed |= s.timelapse.ffmpeg.getting.is_some();
            }
            Err(TryRecvError::Disconnected) => {
                s.timelapse.ffmpeg.fetching = None;
                s.timelapse.ffmpeg.getting = None;
            }
        }
    }
    changed
}

fn landed(s: &mut App, result: Result<PathBuf, String>) {
    let stopped = s
        .timelapse
        .ffmpeg
        .getting
        .take()
        .is_some_and(|g| g.cancel.load(Ordering::Relaxed));
    match result {
        Ok(_) => {
            s.timelapse.ffmpeg.error = None;
            detect_soon(s);
        }
        Err(_) if stopped => s.timelapse.ffmpeg.error = None,
        Err(e) => s.timelapse.ffmpeg.error = Some(e),
    }
}

/// Handles the `TimelapseFfmpeg*` actions.
pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::TimelapseFfmpegFind => {
            s.timelapse.ffmpeg.status = Status::Unknown;
            detect_soon(s);
            Ok(tr("Looking for FFmpeg…").into())
        }
        Action::TimelapseFfmpegPath { path } => {
            let path = path.as_deref().map(str::trim).filter(|p| !p.is_empty());
            if let Some(p) = path {
                let p = Path::new(p);
                if !p.is_absolute() {
                    return Err(tr("Choose the program by its full path").into());
                }
                let named = p.file_name().is_some_and(|n| {
                    let n = n.to_string_lossy().to_ascii_lowercase();
                    n == "ffmpeg" || n == "ffmpeg.exe"
                });
                if !named || !p.is_file() {
                    return Err(tr("That isn't an ffmpeg program").into());
                }
            }
            s.settings.prefs.ffmpeg_path = path.map(str::to_owned);
            s.settings.changed();
            s.timelapse.ffmpeg.status = Status::Unknown;
            detect_soon(s);
            Ok(tr("Looking for FFmpeg…").into())
        }
        Action::TimelapseFfmpegGet => get(s),
        Action::TimelapseFfmpegCancel => match &s.timelapse.ffmpeg.getting {
            Some(g) => {
                g.cancel.store(true, Ordering::Relaxed);
                Ok(tr("Stopping the download…").into())
            }
            None => Err(tr("Nothing is downloading").into()),
        },
        Action::TimelapseFfmpegRemove => {
            if s.timelapse.ffmpeg.getting.is_some() {
                return Err(tr("Wait for the download to finish or stop it first").into());
            }
            if super::export::running(s) {
                return Err(tr("A video is being made with it. Stop that first.").into());
            }
            let removed = remove_own(&data(s))?;
            s.timelapse.ffmpeg.status = Status::Unknown;
            detect_soon(s);
            Ok(match removed {
                true => tr("Removed RimHub's copy of FFmpeg").into(),
                false => tr("RimHub has no copy of FFmpeg to remove").into(),
            })
        }
        _ => Err(tr("Not an FFmpeg action").into()),
    }
}

fn get(s: &mut App) -> Result<String, String> {
    if s.timelapse.ffmpeg.getting.is_some() {
        return Err(tr("Already downloading").into());
    }
    if !can_download() && s.timelapse.ffmpeg.web.is_none() {
        return Err(tr!("Install it yourself: {}", install_command()));
    }
    let web = s
        .timelapse
        .ffmpeg
        .web
        .clone()
        .ok_or_else(|| tr("Nothing is downloaded in this window").to_owned())?;
    let own = data(s);
    let (url, sha, version) = (s.timelapse.ffmpeg.pinned)();
    let getting = Getting {
        done: Arc::new(AtomicU64::new(0)),
        total: Arc::new(AtomicU64::new(0)),
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let (done, total, cancel) = (
        getting.done.clone(),
        getting.total.clone(),
        getting.cancel.clone(),
    );
    let waker = s.waker.clone().filter(|_| !rune::is_headless());
    let wake = waker.clone();
    let last_wake = Mutex::new(std::time::Instant::now());
    let work = move || {
        let said = move |have: u64, of: Option<u64>| {
            done.store(have, Ordering::Relaxed);
            total.store(of.unwrap_or(0), Ordering::Relaxed);
            // The bar moves about ten times a second, not once per chunk.
            if let (Some(w), Ok(mut last)) = (&wake, last_wake.lock())
                && last.elapsed() > Duration::from_millis(100)
            {
                *last = std::time::Instant::now();
                w();
            }
        };
        let pinned = Pinned {
            url: &url,
            sha256: &sha,
            version: &version,
        };
        fetch(&*web, &own, &pinned, &said, &cancel)
    };
    s.timelapse.ffmpeg.error = None;
    match waker {
        None => {
            let result = work();
            landed(s, result);
        }
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(work());
                waker();
            });
            s.timelapse.ffmpeg.fetching = Some(receive);
            s.timelapse.ffmpeg.getting = Some(getting);
        }
    }
    Ok(tr("Downloading FFmpeg…").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers by the arguments it is given.
    struct Canned {
        version: Result<&'static str, &'static str>,
        encoders: &'static str,
        /// Programs asked, to check the order of the search.
        asked: Mutex<Vec<PathBuf>>,
        /// Only these paths exist as programs.
        only: Option<PathBuf>,
    }

    const VERSION_TEXT: &str = "ffmpeg version 7.0.1-made-up Copyright (c) 2000-2024 the FFmpeg developers\nbuilt with gcc\n";
    const ENCODERS: &str = "Encoders:\n V....D libx264              libx264 H.264\n V....D libvpx-vp9           libvpx VP9\n V....D mpeg4               MPEG-4\n";

    impl Canned {
        fn ok() -> Canned {
            Canned {
                version: Ok(VERSION_TEXT),
                encoders: ENCODERS,
                asked: Mutex::new(Vec::new()),
                only: None,
            }
        }
    }

    impl Runner for Canned {
        fn run(&self, exe: &Path, args: &[&str], _: Duration) -> Result<String, String> {
            self.asked.lock().unwrap().push(exe.to_path_buf());
            if self.only.as_deref().is_some_and(|o| o != exe) {
                return Err("not found".into());
            }
            match args {
                ["-hide_banner", "-version"] => {
                    self.version.map(str::to_owned).map_err(str::to_owned)
                }
                ["-hide_banner", "-encoders"] => Ok(self.encoders.to_owned()),
                _ => Err("unexpected".into()),
            }
        }
    }

    fn folder(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("rimhub-ffmpeg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn canned_version_and_encoders_are_found_with_h264_and_vp9() {
        let own = folder("found");
        let status = detect(&Canned::ok(), &own, None);
        let Status::Found(f) = status else {
            panic!("not found")
        };
        assert_eq!(f.version, "7.0.1-made-up");
        assert!(f.h264 && f.vp9);
        assert_eq!(f.from, Origin::Path);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn a_build_without_vp9_says_so() {
        let own = folder("novp9");
        let runner = Canned {
            encoders: " V....D libx264  libx264 H.264\n",
            ..Canned::ok()
        };
        let Status::Found(f) = detect(&runner, &own, None) else {
            panic!("not found")
        };
        assert!(f.h264 && !f.vp9);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn a_program_that_times_out_or_says_nothing_sensible_is_missing() {
        let own = folder("missing");
        let runner = Canned {
            version: Err("It didn't answer in time"),
            ..Canned::ok()
        };
        assert_eq!(detect(&runner, &own, None), Status::Missing);
        let runner = Canned {
            version: Ok("something else entirely"),
            ..Canned::ok()
        };
        assert_eq!(detect(&runner, &own, None), Status::Missing);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn the_search_goes_own_copy_then_chosen_path_then_the_path() {
        let own = folder("order");
        let exe = tools(&own).join(VERSION).join(exe_name());
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"x").unwrap();
        // Only the PATH one answers: the own copy and the chosen one are asked first.
        let runner = Canned {
            only: Some(PathBuf::from("ffmpeg")),
            ..Canned::ok()
        };
        let Status::Found(f) = detect(&runner, &own, Some("C:/Made/Up/ffmpeg.exe")) else {
            panic!("not found")
        };
        assert_eq!(f.from, Origin::Path);
        let asked = runner.asked.lock().unwrap().clone();
        assert_eq!(asked[0], exe);
        assert_eq!(asked[1], PathBuf::from("C:/Made/Up/ffmpeg.exe"));
        assert_eq!(asked.last().unwrap(), &PathBuf::from("ffmpeg"));
        // With everything answering, the own copy wins.
        let Status::Found(f) = detect(&Canned::ok(), &own, Some("C:/Made/Up/ffmpeg.exe")) else {
            panic!("not found")
        };
        assert_eq!((f.from, f.exe), (Origin::Own, exe));
        let _ = std::fs::remove_dir_all(own);
    }

    /// A zip with `ffmpeg.exe` in a `bin` folder, and other files that must not be unpacked.
    fn made_up_zip() -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            ("ffmpeg-made-up/LICENSE.txt", &b"licence"[..]),
            ("ffmpeg-made-up/bin/ffprobe.exe", b"probe"),
            ("ffmpeg-made-up/bin/ffmpeg.exe", b"MZ made-up encoder"),
            ("ffmpeg-made-up/../../escape.txt", b"no"),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    struct Served(Vec<u8>);

    impl Web for Served {
        fn download(
            &self,
            _: &str,
            out: &mut dyn Write,
            _: u64,
            said: &(dyn Fn(u64, Option<u64>) + Sync),
            cancel: &AtomicBool,
        ) -> Result<(), String> {
            for chunk in self.0.chunks(64) {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Stopped".into());
                }
                out.write_all(chunk).map_err(|e| e.to_string())?;
                said(chunk.len() as u64, Some(self.0.len() as u64));
            }
            Ok(())
        }
    }

    fn files_under(root: &Path) -> Vec<PathBuf> {
        let mut all = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                match e.path().is_dir() {
                    true => stack.push(e.path()),
                    false => all.push(e.path()),
                }
            }
        }
        all
    }

    #[test]
    fn a_matching_download_unpacks_only_ffmpeg_under_the_tools_folder() {
        let own = folder("ok").join("RimHub");
        let zip = made_up_zip();
        let sha = crate::mod_settings::write::sha256(&zip);
        let pinned = Pinned {
            url: "https://example.invalid/ffmpeg.zip",
            sha256: &sha,
            version: "9.9.9",
        };
        let exe = fetch(
            &Served(zip),
            &own,
            &pinned,
            &|_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(exe, tools(&own).join("9.9.9").join("ffmpeg.exe"));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ made-up encoder");
        assert_eq!(files_under(&own), vec![exe]);
        assert!(files_under(own.parent().unwrap()).len() == 1);
        let _ = std::fs::remove_dir_all(own.parent().unwrap());
    }

    #[test]
    fn a_bad_checksum_keeps_nothing() {
        let own = folder("bad");
        let pinned = Pinned {
            url: "https://example.invalid/ffmpeg.zip",
            sha256: &"0".repeat(64),
            version: "9.9.9",
        };
        let said = fetch(
            &Served(made_up_zip()),
            &own,
            &pinned,
            &|_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(said.contains("checksum"), "{said}");
        assert!(files_under(&own).is_empty());
        assert!(!tools(&own).join("9.9.9").exists());
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn a_missing_checksum_fails_closed_before_any_request() {
        struct Never;
        impl Web for Never {
            fn download(
                &self,
                _: &str,
                _: &mut dyn Write,
                _: u64,
                _: &(dyn Fn(u64, Option<u64>) + Sync),
                _: &AtomicBool,
            ) -> Result<(), String> {
                panic!("asked the network")
            }
        }
        let own = folder("none");
        for sha in ["", "TODO", "abc"] {
            let pinned = Pinned {
                url: "https://example.invalid/x.zip",
                sha256: sha,
                version: "9.9.9",
            };
            assert!(fetch(&Never, &own, &pinned, &|_, _| {}, &AtomicBool::new(false)).is_err());
        }
        assert!(files_under(&own).is_empty());
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn the_pinned_build_is_a_https_url_with_a_real_sha256() {
        assert!(URL.starts_with("https://github.com/"));
        assert_eq!(SHA256.len(), 64);
        assert!(SHA256.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(URL.contains(VERSION));
    }

    #[test]
    fn stopping_a_download_leaves_nothing() {
        let own = folder("stop");
        let zip = made_up_zip();
        let sha = crate::mod_settings::write::sha256(&zip);
        let pinned = Pinned {
            url: "https://example.invalid/x.zip",
            sha256: &sha,
            version: "9.9.9",
        };
        let said = fetch(
            &Served(zip),
            &own,
            &pinned,
            &|_, _| {},
            &AtomicBool::new(true),
        );
        assert!(said.is_err());
        assert!(files_under(&own).is_empty());
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn remove_deletes_only_the_tools_folder() {
        let own = folder("remove");
        let exe = tools(&own).join("9.9.9").join("ffmpeg.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"x").unwrap();
        let other = own.join("timelapse").join("keep.txt");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, b"keep").unwrap();
        assert_eq!(remove_own(&own), Ok(true));
        assert!(!exe.exists() && other.exists());
        assert_eq!(remove_own(&own), Ok(false));
        let _ = std::fs::remove_dir_all(own);
    }
    fn app(name: &str) -> (App, PathBuf) {
        let mut s = App::demo();
        let own = folder(name);
        s.mod_settings.own = Some(own.clone());
        s.timelapse.ffmpeg.runner = Arc::new(Canned::ok());
        (s, own)
    }

    #[test]
    fn the_actions_find_get_and_remove_only_rimhubs_copy() {
        let (mut s, own) = app("actions");
        s.apply(&Action::TimelapseFfmpegFind).unwrap();
        assert_eq!(
            s.timelapse.ffmpeg.found().map(|f| f.from),
            Some(Origin::Path)
        );
        // No network in this window.
        assert!(s.apply(&Action::TimelapseFfmpegGet).is_err());
        let zip = made_up_zip();
        let sha = crate::mod_settings::write::sha256(&zip);
        s.timelapse.ffmpeg.web = Some(Arc::new(Served(zip)));
        s.timelapse.ffmpeg.pinned = Arc::new(move || {
            (
                "https://example.invalid/x.zip".into(),
                sha.clone(),
                "9.9.9".into(),
            )
        });
        s.apply(&Action::TimelapseFfmpegGet).unwrap();
        let f = s.timelapse.ffmpeg.found().cloned().unwrap();
        assert_eq!(f.from, Origin::Own);
        assert!(f.exe.starts_with(tools(&own)));
        let outside = own.join("timelapse").join("keep.txt");
        std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
        std::fs::write(&outside, b"keep").unwrap();
        s.apply(&Action::TimelapseFfmpegRemove).unwrap();
        assert!(!tools(&own).exists() && outside.exists());
        assert_eq!(
            s.timelapse.ffmpeg.found().map(|f| f.from),
            Some(Origin::Path)
        );
        assert!(s.apply(&Action::TimelapseFfmpegCancel).is_err());
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn a_bad_download_is_said_and_keeps_nothing() {
        let (mut s, own) = app("badget");
        s.timelapse.ffmpeg.web = Some(Arc::new(Served(made_up_zip())));
        s.timelapse.ffmpeg.pinned = Arc::new(|| {
            (
                "https://example.invalid/x.zip".into(),
                "1".repeat(64),
                "9.9.9".into(),
            )
        });
        s.apply(&Action::TimelapseFfmpegGet).unwrap();
        assert!(
            s.timelapse
                .ffmpeg
                .error
                .as_deref()
                .is_some_and(|e| e.contains("checksum"))
        );
        assert!(files_under(&tools(&own)).is_empty());
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn a_chosen_path_must_be_a_full_path_and_is_kept() {
        let (mut s, own) = app("chosen");
        assert!(
            s.apply(&Action::TimelapseFfmpegPath {
                path: Some("ffmpeg".into())
            })
            .is_err()
        );
        let not_ffmpeg = own.join("notes.txt");
        std::fs::write(&not_ffmpeg, b"x").unwrap();
        for bad in [own.join("missing-ffmpeg.exe"), not_ffmpeg, own.clone()] {
            assert!(
                s.apply(&Action::TimelapseFfmpegPath {
                    path: Some(bad.display().to_string())
                })
                .is_err()
            );
        }
        let path = own.join("FFmpeg.EXE");
        std::fs::write(&path, b"x").unwrap();
        s.apply(&Action::TimelapseFfmpegPath {
            path: Some(path.display().to_string()),
        })
        .unwrap();
        assert_eq!(
            s.settings.prefs.ffmpeg_path,
            Some(path.display().to_string())
        );
        s.apply(&Action::TimelapseFfmpegPath { path: None })
            .unwrap();
        assert_eq!(s.settings.prefs.ffmpeg_path, None);
        let _ = std::fs::remove_dir_all(own);
    }
    #[test]
    fn leftover_download_pieces_are_cleared_at_start() {
        let (mut s, own) = app("leftovers");
        let root = tools(&own);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("download-1-2.partial"), b"x").unwrap();
        std::fs::write(root.join("keep.txt"), b"x").unwrap();
        wanted(&mut s);
        assert!(!root.join("download-1-2.partial").exists());
        assert!(root.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(own);
    }
}
