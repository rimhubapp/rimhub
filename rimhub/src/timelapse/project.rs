//! A timelapse project: which of a colony's pictures, how fast, how big and with what written
//! on them. Projects are RimHub's own JSON files under `<own>/timelapse/projects/`; they name
//! pictures by file name and never copy or touch them.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::frames::{Colony, GameDate};

/// Projects kept at most; past it the player is asked to delete one.
pub const MAX_PROJECTS: usize = 200;
/// A project file is read and written only up to this size.
pub const MAX_BYTES: usize = 64 * 1024;
/// Pictures a project can leave out by name, so its file stays small.
pub const MAX_LEFT_OUT: usize = 500;
/// Edits are written this long after the last one.
pub const AUTOSAVE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    P480,
    P720,
    P1080,
    P1440,
    P2160,
    #[default]
    Source,
}

impl Size {
    pub const ALL: [Size; 6] = [
        Size::P480,
        Size::P720,
        Size::P1080,
        Size::P1440,
        Size::P2160,
        Size::Source,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Size::P480 => "480",
            Size::P720 => "720",
            Size::P1080 => "1080",
            Size::P1440 => "1440",
            Size::P2160 => "2160",
            Size::Source => "source",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Size::P480 => "480p",
            Size::P720 => "720p",
            Size::P1080 => "1080p",
            Size::P1440 => "1440p",
            Size::P2160 => "4K",
            Size::Source => "Source",
        }
    }

    fn height(self) -> Option<u32> {
        match self {
            Size::P480 => Some(480),
            Size::P720 => Some(720),
            Size::P1080 => Some(1080),
            Size::P1440 => Some(1440),
            Size::P2160 => Some(2160),
            Size::Source => None,
        }
    }

    /// The picture's size in pixels, even in both ways (video encoders need that). The named
    /// sizes are 16:9; Source keeps the shape of the pictures.
    pub fn pixels(self, source: (u32, u32)) -> (u32, u32) {
        let even = |v: u32| (v.max(2) / 2) * 2;
        match self.height() {
            Some(h) => (even(h * 16 / 9), even(h)),
            None => (even(source.0), even(source.1)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Contain,
    #[default]
    Cover,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Mp4,
    Webm,
    Gif,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderPreset {
    #[default]
    Map,
    Share,
    QuickLook,
    Best,
    SmallGif,
    Custom,
}

impl RenderPreset {
    pub const ALL: [RenderPreset; 5] = [
        RenderPreset::Map,
        RenderPreset::Share,
        RenderPreset::QuickLook,
        RenderPreset::Best,
        RenderPreset::SmallGif,
    ];

    pub fn key(self) -> &'static str {
        match self {
            RenderPreset::Map => "map",
            RenderPreset::Share => "share",
            RenderPreset::QuickLook => "quick",
            RenderPreset::Best => "best",
            RenderPreset::SmallGif => "gif",
            RenderPreset::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RenderPreset::Map => "Map",
            RenderPreset::Share => "Share",
            RenderPreset::QuickLook => "Quick look",
            RenderPreset::Best => "Best quality",
            RenderPreset::SmallGif => "Small GIF",
            RenderPreset::Custom => "Custom",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateForm {
    /// "5503 · Jugust 7"
    #[default]
    Full,
    /// "Year 4, Jugust": years counted from the colony's first picture.
    Year,
    /// "Day 187": days counted from the colony's first picture.
    Day,
}

impl DateForm {
    pub const ALL: [DateForm; 3] = [DateForm::Full, DateForm::Year, DateForm::Day];

    pub fn key(self) -> &'static str {
        match self {
            DateForm::Full => "full",
            DateForm::Year => "year",
            DateForm::Day => "day",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DateForm::Full => "Date",
            DateForm::Year => "Year",
            DateForm::Day => "Day count",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Corner::TopLeft => "tl",
            Corner::TopRight => "tr",
            Corner::BottomLeft => "bl",
            Corner::BottomRight => "br",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    Plain,
    #[default]
    Plaque,
    RimWorld,
}

impl Style {
    pub const ALL: [Style; 3] = [Style::Plain, Style::Plaque, Style::RimWorld];

    pub fn key(self) -> &'static str {
        match self {
            Style::Plain => "plain",
            Style::Plaque => "plaque",
            Style::RimWorld => "rimworld",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Style::Plain => "Plain",
            Style::Plaque => "Plaque",
            Style::RimWorld => "RimWorld",
        }
    }
}

/// Which part of each picture is used: the whole of it at zoom 1, else a window `1/zoom` as big
/// around the centre (`x`, `y`, 0 to 1 of the picture). The window keeps the video's shape, so
/// there is nothing to lock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

impl Default for View {
    fn default() -> Self {
        View {
            zoom: 1.0,
            x: 0.5,
            y: 0.5,
        }
    }
}

impl View {
    pub const MOST_ZOOM: f32 = 4.0;

    pub fn clamped(self) -> View {
        View {
            zoom: self.zoom.clamp(1.0, Self::MOST_ZOOM),
            x: self.x.clamp(0.0, 1.0),
            y: self.y.clamp(0.0, 1.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    pub date: bool,
    pub date_form: DateForm,
    pub date_corner: Corner,
    /// "08h" after the date.
    pub hour: bool,
    pub name: bool,
    /// What to write; the colony's own name when empty.
    pub name_text: Option<String>,
    pub name_corner: Corner,
    pub style: Style,
    /// Text size, 0.5 to 2 times the usual.
    pub scale: f32,
    /// The year grows for a moment where it changes.
    pub year_pop: bool,
}

impl Default for Overlay {
    fn default() -> Self {
        Overlay {
            date: true,
            date_form: DateForm::Full,
            date_corner: Corner::BottomRight,
            hour: false,
            name: false,
            name_text: None,
            name_corner: Corner::TopLeft,
            style: Style::Plaque,
            scale: 1.0,
            year_pop: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// The colony's id (see `frames::Colony`), and its folder as last seen.
    pub colony: String,
    pub folder: PathBuf,
    /// Inclusive, by day; open when `None`.
    pub from: Option<GameDate>,
    pub to: Option<GameDate>,
    /// Every Nth picture of what is left: 1 to 100.
    pub every_nth: u32,
    /// At most this many, spread evenly (the small GIF's 600).
    pub max_frames: Option<u32>,
    /// Pictures left out, by file name.
    pub excluded: BTreeSet<String>,
    pub fps: u32,
    /// Seconds the last picture stays.
    pub hold_last_s: u32,
    pub size: Size,
    pub fit: Fit,
    pub view: View,
    pub preset: RenderPreset,
    pub overlay: Overlay,
    /// Pictures of a run the player reloaded away from are used too.
    pub keep_abandoned: bool,
    pub format: Format,
    /// Milliseconds since 1970.
    pub changed: u64,
}

impl Default for Project {
    fn default() -> Self {
        let mut p = Project {
            id: String::new(),
            name: String::new(),
            colony: String::new(),
            folder: PathBuf::new(),
            from: None,
            to: None,
            every_nth: 1,
            max_frames: None,
            excluded: BTreeSet::new(),
            fps: 24,
            hold_last_s: 2,
            size: Size::Source,
            fit: Fit::Cover,
            view: View::default(),
            preset: RenderPreset::Map,
            overlay: Overlay::default(),
            keep_abandoned: false,
            format: Format::Mp4,
            changed: 0,
        };
        p.apply_preset(RenderPreset::Map);
        p
    }
}

pub const FPS: std::ops::RangeInclusive<u32> = 6..=60;
pub const HOLD: std::ops::RangeInclusive<u32> = 0..=5;
pub const NTH: std::ops::RangeInclusive<u32> = 1..=100;
pub const NAME_CHARS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    Unsafe,
}

/// Trims and validates a project title before keeping it or using it in export names.
pub fn title(raw: &str) -> Result<String, NameError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.chars().count() > NAME_CHARS {
        return Err(NameError::TooLong);
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(NameError::Unsafe);
    }
    Ok(name.to_owned())
}

impl Project {
    /// A render preset's settings (the range and the left-out pictures stay as they are).
    pub fn apply_preset(&mut self, preset: RenderPreset) {
        let (fps, nth, max, size, fit, hold, format) = match preset {
            RenderPreset::Map => (24, 1, None, Size::Source, Fit::Contain, 2, Format::Mp4),
            RenderPreset::Share | RenderPreset::Custom => {
                (24, 1, None, Size::P1080, Fit::Cover, 2, Format::Mp4)
            }
            RenderPreset::QuickLook => (30, 2, None, Size::P720, Fit::Cover, 1, Format::Mp4),
            RenderPreset::Best => (30, 1, None, Size::P2160, Fit::Contain, 3, Format::Mp4),
            RenderPreset::SmallGif => (12, 1, Some(600), Size::P480, Fit::Cover, 1, Format::Gif),
        };
        self.fps = fps;
        self.every_nth = nth;
        self.max_frames = max;
        self.size = size;
        self.fit = fit;
        self.hold_last_s = hold;
        self.format = format;
        self.preset = preset;
    }

    /// The project with every number kept inside what the editor allows, as an edit would:
    /// a file edited by hand or from another version can't ask for 0 fps.
    pub fn sanitized(mut self) -> Project {
        self.fps = self.fps.clamp(*FPS.start(), *FPS.end());
        self.every_nth = self.every_nth.clamp(*NTH.start(), *NTH.end());
        self.hold_last_s = self.hold_last_s.clamp(*HOLD.start(), *HOLD.end());
        self.max_frames = self.max_frames.filter(|&n| n > 0).map(|n| n.min(20_000));
        self.view = View {
            zoom: if self.view.zoom.is_finite() {
                self.view.zoom
            } else {
                1.0
            },
            x: if self.view.x.is_finite() {
                self.view.x
            } else {
                0.5
            },
            y: if self.view.y.is_finite() {
                self.view.y
            } else {
                0.5
            },
        }
        .clamped();
        self.overlay.scale = if self.overlay.scale.is_finite() {
            self.overlay.scale.clamp(0.5, 2.0)
        } else {
            1.0
        };
        if self.excluded.len() > MAX_LEFT_OUT {
            self.excluded = self.excluded.into_iter().take(MAX_LEFT_OUT).collect();
        }
        if self.name.chars().count() > 80 {
            self.name = self.name.chars().take(80).collect();
        }
        self
    }

    /// Whether `date` is inside the range, by day.
    pub fn includes(&self, date: Option<GameDate>) -> bool {
        let day = |d: GameDate| (d.year, d.quadrum, d.day);
        match date {
            Some(d) => {
                self.from.is_none_or(|f| day(d) >= day(f))
                    && self.to.is_none_or(|t| day(d) <= day(t))
            }
            // A picture without a date has no place in a range, only in the whole run.
            None => self.from.is_none() && self.to.is_none(),
        }
    }

    /// The picture size of the video, for pictures of `source` pixels.
    pub fn out_size(&self, source: (u32, u32)) -> (u32, u32) {
        self.size.pixels(source)
    }

    /// How long the video runs, in seconds, for `frames` pictures.
    pub fn seconds(&self, frames: usize) -> f32 {
        match frames {
            0 => 0.0,
            n => n as f32 / self.fps.max(1) as f32 + self.hold_last_s as f32,
        }
    }
}

/// What a project shows of a colony: indexes into `Colony::frames`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Inside the range, left-out ones too: what the filmstrip shows.
    pub browse: Vec<usize>,
    /// What the video has, in order.
    pub play: Vec<usize>,
    /// Pictures inside the range that the player left out.
    pub left_out: usize,
    /// Pictures that are no longer on the disk, skipped.
    pub missing: usize,
}

/// The pictures of `colony` the project uses: reloaded-run ones by its switch, then the range,
/// then the left-out ones, then every Nth, then at most `max_frames` evenly. Alternates were
/// settled by the scan (the newest render of a stamp is the colony's picture).
pub fn select(p: &Project, colony: &Colony, gone: &HashSet<String>) -> Selection {
    let mut sel = Selection::default();
    for (i, f) in colony.frames.iter().enumerate() {
        if (f.reloaded && !p.keep_abandoned) || !p.includes(f.date) {
            continue;
        }
        if gone.contains(&f.file) {
            sel.missing += 1;
            continue;
        }
        sel.browse.push(i);
    }
    let kept: Vec<usize> = sel
        .browse
        .iter()
        .copied()
        .filter(|&i| !p.excluded.contains(&colony.frames[i].file))
        .collect();
    sel.left_out = sel.browse.len() - kept.len();
    let nth = p.every_nth.max(1) as usize;
    let every: Vec<usize> = kept.into_iter().step_by(nth).collect();
    sel.play = match p.max_frames {
        Some(most) if (most as usize) < every.len() && most > 0 => evenly(&every, most as usize),
        _ => every,
    };
    sel
}

/// `n` of `list`, spread evenly, the first and last always in.
pub fn evenly(list: &[usize], n: usize) -> Vec<usize> {
    if n >= list.len() || n == 0 {
        return list.to_vec();
    }
    if n == 1 {
        return vec![list[0]];
    }
    (0..n)
        .map(|k| list[k * (list.len() - 1) / (n - 1)])
        .collect()
}

/// The pictures per in-game year of `frames` dated pictures: 60 days to a year.
pub fn per_year(first: Option<GameDate>, last: Option<GameDate>, frames: usize) -> Option<f32> {
    let (first, last) = (first?, last?);
    let days = |d: GameDate| d.year * 60 + u32::from(d.quadrum - 1) * 15 + u32::from(d.day) - 1;
    let span = (days(last).saturating_sub(days(first))) as f32 + 1.0;
    (frames > 0).then(|| frames as f32 * 60.0 / span.max(1.0))
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A number that is different for every call in this run, and between runs.
pub fn unique() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn dir(own: &Path) -> PathBuf {
    own.join("timelapse").join("projects")
}

fn file(own: &Path, id: &str) -> PathBuf {
    dir(own).join(format!("{id}.json"))
}

/// An id that is safe as a file name.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub fn new_id(seed: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let hash = crate::mod_settings::write::sha256(format!("{seed}|{}|{n}", now_ms()).as_bytes());
    hash[..12].to_owned()
}

/// The projects on disk, newest edit first; bad, oversized and past-the-cap files are skipped.
/// Blocks on the disk.
pub fn load_all(own: &Path) -> Vec<Project> {
    let Ok(entries) = std::fs::read_dir(dir(own)) else {
        return Vec::new();
    };
    let mut all: Vec<Project> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter(|e| e.metadata().is_ok_and(|m| m.len() <= MAX_BYTES as u64))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|text| serde_json::from_str::<Project>(&text).ok())
        .filter(|p| valid_id(&p.id))
        .map(Project::sanitized)
        .collect();
    all.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.id.cmp(&b.id)));
    all.truncate(MAX_PROJECTS);
    all
}

/// Writes the project beside its place and moves it in, so a crash leaves the old file or the
/// new one. Blocks on the disk.
pub fn write(own: &Path, p: &Project) -> Result<(), String> {
    if !valid_id(&p.id) {
        return Err("This project has no name on disk yet".into());
    }
    let json = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
    if json.len() > MAX_BYTES {
        return Err(crate::language::tr(
            "This project has too many details to keep. Use the range or Every Nth frame instead of leaving out single pictures.",
        )
        .into());
    }
    let dir = dir(own);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = file(own, &p.id);
    // A name of its own, so two writes never share a half-written file.
    let temp = dir.join(format!("{}.{}.tmp", p.id, unique()));
    std::fs::write(&temp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

/// Sets the project's file aside (only that file; no picture is touched), and forgets any
/// earlier one set aside, so one delete can be taken back.
pub fn remove(own: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("Not a project".into());
    }
    let dir = dir(own);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|x| x == "removed") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    std::fs::rename(file(own, id), dir.join(format!("{id}.json.removed")))
        .map_err(|e| e.to_string())
}

/// Brings back the project `remove` set aside.
pub fn restore(own: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("Not a project".into());
    }
    std::fs::rename(dir(own).join(format!("{id}.json.removed")), file(own, id))
        .map_err(|e| e.to_string())
}

/// One thing for the writer to do to the project files.
pub enum Job {
    Write(Box<Project>),
    Remove(String),
    Restore(String),
}

/// All the project file work, one job after another on one thread, so a late write can never
/// bring back a project that was deleted after it. Without a window the jobs run in place.
pub struct Writer {
    send: Option<std::sync::mpsc::Sender<Job>>,
    own: PathBuf,
    errors: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

fn run_job(own: &Path, job: Job) -> Result<(), String> {
    match job {
        Job::Write(p) => write(own, &p),
        Job::Remove(id) => remove(own, &id),
        Job::Restore(id) => restore(own, &id),
    }
}

impl Writer {
    pub fn new(own: PathBuf, waker: Option<rune::Waker>) -> Writer {
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let send = waker.map(|waker| {
            let (send, receive) = std::sync::mpsc::channel::<Job>();
            let (own, errors) = (own.clone(), errors.clone());
            std::thread::Builder::new()
                .name("rimhub-timelapse-projects".into())
                .spawn(move || {
                    // Ends when the writer is dropped and the queue is empty.
                    for job in receive {
                        if let Err(why) = run_job(&own, job)
                            && let Ok(mut all) = errors.lock()
                        {
                            all.push(why);
                        }
                        waker();
                    }
                })
                .ok();
            send
        });
        Writer { send, own, errors }
    }

    pub fn own(&self) -> &Path {
        &self.own
    }

    pub fn submit(&self, job: Job) {
        match &self.send {
            Some(send) => {
                let _ = send.send(job);
            }
            None => {
                if let Err(why) = run_job(&self.own, job)
                    && let Ok(mut all) = self.errors.lock()
                {
                    all.push(why);
                }
            }
        }
    }

    pub fn take_errors(&self) -> Vec<String> {
        self.errors
            .lock()
            .map(|mut e| std::mem::take(&mut *e))
            .unwrap_or_default()
    }
}

/// Whether an edit made at `dirty` is due to be written at `now`.
pub fn due(dirty: Option<Instant>, now: Instant) -> bool {
    dirty.is_some_and(|at| now.saturating_duration_since(at) >= AUTOSAVE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timelapse::frames::{self, Frame};

    #[test]
    fn project_titles_are_trimmed_bounded_and_single_line() {
        assert_eq!(title("  My colony  ").unwrap(), "My colony");
        assert_eq!(title("  "), Err(NameError::Empty));
        assert_eq!(title(&"x".repeat(NAME_CHARS + 1)), Err(NameError::TooLong));
        assert_eq!(title("line\nbreak"), Err(NameError::Unsafe));
        assert_eq!(title("line\u{2028}break"), Err(NameError::Unsafe));
        assert!(
            title(&"界".repeat(NAME_CHARS)).is_ok(),
            "counts Unicode characters"
        );
    }

    fn colony(days: u8, reloaded_from: Option<usize>) -> Colony {
        let mut c = frames::made_up().colonies.remove(0);
        c.frames = (1..=days)
            .map(|d| Frame {
                file: format!("f{d:02}.jpg"),
                date: Some(GameDate {
                    year: 5500,
                    quadrum: 1 + (d - 1) / 15,
                    day: 1 + (d - 1) % 15,
                    hour: 8,
                }),
                counter: None,
                modified: u64::from(d),
                bytes: 10,
                w: 8,
                h: 8,
                alt: 0,
                reloaded: reloaded_from.is_some_and(|r| usize::from(d) > r),
            })
            .collect();
        c
    }

    fn names(c: &Colony, list: &[usize]) -> Vec<String> {
        list.iter().map(|&i| c.frames[i].file.clone()).collect()
    }

    #[test]
    fn range_is_by_day_and_inclusive() {
        let c = colony(30, None);
        let p = Project {
            from: c.frames[2].date,
            to: c.frames[19].date,
            ..Project::default()
        };
        let sel = select(&p, &c, &HashSet::new());
        assert_eq!(sel.play.len(), 18);
        assert_eq!(c.frames[sel.play[0]].file, "f03.jpg");
        assert_eq!(c.frames[*sel.play.last().unwrap()].file, "f20.jpg");
    }

    #[test]
    fn every_nth_and_left_out_frames() {
        let c = colony(10, None);
        let mut p = Project {
            every_nth: 3,
            ..Project::default()
        };
        let sel = select(&p, &c, &HashSet::new());
        assert_eq!(
            names(&c, &sel.play),
            ["f01.jpg", "f04.jpg", "f07.jpg", "f10.jpg"]
        );
        // Leaving one out comes before sampling, so the sample moves on to the next picture.
        p.excluded.insert("f04.jpg".into());
        let sel = select(&p, &c, &HashSet::new());
        assert_eq!(names(&c, &sel.play), ["f01.jpg", "f05.jpg", "f08.jpg"]);
        assert_eq!(sel.left_out, 1);
        assert_eq!(sel.browse.len(), 10, "the filmstrip still shows it");
    }

    #[test]
    fn at_most_n_frames_are_spread_evenly_with_both_ends() {
        let list: Vec<usize> = (0..100).collect();
        assert_eq!(evenly(&list, 5), [0, 24, 49, 74, 99]);
        assert_eq!(evenly(&list, 100), list);
        assert_eq!(evenly(&list, 1), [0]);
        let c = colony(60, None);
        let mut p = Project::default();
        p.apply_preset(RenderPreset::SmallGif);
        p.max_frames = Some(10);
        assert_eq!(select(&p, &c, &HashSet::new()).play.len(), 10);
    }

    #[test]
    fn a_reloaded_run_is_left_out_unless_kept() {
        let c = colony(10, Some(6));
        let mut p = Project::default();
        assert_eq!(select(&p, &c, &HashSet::new()).play.len(), 6);
        p.keep_abandoned = true;
        assert_eq!(select(&p, &c, &HashSet::new()).play.len(), 10);
    }

    #[test]
    fn alt_renders_inside_a_project_use_the_newest_one() {
        use std::fs::File;
        use std::time::SystemTime;
        let dir = std::env::temp_dir().join(format!("rimhub-proj-alt-{}", std::process::id()));
        let tile = dir.join("Greenseed").join("tile-1234");
        std::fs::create_dir_all(&tile).unwrap();
        let base = SystemTime::now() - Duration::from_secs(1000);
        let make = |name: &str, secs: u64| {
            let f = File::create(tile.join(name)).unwrap();
            f.set_modified(base + Duration::from_secs(secs)).unwrap();
        };
        make("rimworld-Greenseed-5500-1-01-08-Map-0-Greenhaven.jpg", 10);
        make(
            "rimworld-Greenseed-5500-1-01-08-Map-0-Greenhaven-alt1.jpg",
            30,
        );
        make(
            "rimworld-Greenseed-5500-1-01-08-Map-0-Greenhaven-alt2.jpg",
            20,
        );
        make("rimworld-Greenseed-5500-1-02-08-Map-0-Greenhaven.jpg", 40);
        let mut index = frames::Index::default();
        let found = frames::scan(
            std::slice::from_ref(&dir),
            false,
            &mut index,
            frames::Limits::default(),
        );
        let c = &found.colonies[0];
        let sel = select(&Project::default(), c, &HashSet::new());
        assert_eq!(sel.play.len(), 2);
        assert!(c.frames[sel.play[0]].file.ends_with("alt1.jpg"));
        assert_eq!(c.older, 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_pictures_are_counted_and_skipped() {
        let c = colony(5, None);
        let gone: HashSet<String> = ["f02.jpg".to_owned(), "f03.jpg".to_owned()].into();
        let sel = select(&Project::default(), &c, &gone);
        assert_eq!((sel.play.len(), sel.missing), (3, 2));
    }

    #[test]
    fn readouts() {
        let p = Project::default();
        assert_eq!(p.seconds(48), 4.0);
        assert_eq!(p.seconds(0), 0.0);
        let f = |y, q, d| GameDate {
            year: y,
            quadrum: q,
            day: d,
            hour: 8,
        };
        // 120 daily pictures over two years: 60 to a year.
        let n = per_year(Some(f(5500, 1, 1)), Some(f(5501, 4, 15)), 120).unwrap();
        assert!((n - 60.0).abs() < 0.01);
        assert_eq!(Size::P1080.pixels((8000, 8000)), (1920, 1080));
        assert_eq!(Size::Source.pixels((1081, 721)), (1080, 720));
    }

    #[test]
    fn the_default_preserves_the_map_and_share_is_still_widescreen() {
        let mut p = Project::default();
        assert_eq!(p.out_size((1600, 1600)), (1600, 1600));
        assert_eq!(p.out_size((2048, 1536)), (2048, 1536));
        p.apply_preset(RenderPreset::Share);
        assert_eq!(p.out_size((1600, 1600)), (1920, 1080));
        p.apply_preset(RenderPreset::Map);
        assert_eq!(p, Project::default());
    }

    #[test]
    fn presets_set_their_numbers() {
        let mut p = Project::default();
        p.apply_preset(RenderPreset::QuickLook);
        assert_eq!((p.fps, p.every_nth, p.size), (30, 2, Size::P720));
        p.apply_preset(RenderPreset::SmallGif);
        assert_eq!(
            (p.fps, p.max_frames, p.format),
            (12, Some(600), Format::Gif)
        );
        p.apply_preset(RenderPreset::Best);
        assert_eq!(
            (p.size, p.fit, p.hold_last_s),
            (Size::P2160, Fit::Contain, 3)
        );
    }

    #[test]
    fn a_project_round_trips_through_its_file_and_a_delete_can_be_taken_back() {
        let own = std::env::temp_dir().join(format!("rimhub-proj-rt-{}", std::process::id()));
        let mut p = Project {
            id: new_id("x"),
            name: "Greenhaven, whole run".into(),
            from: Some(GameDate {
                year: 5501,
                quadrum: 2,
                day: 3,
                hour: 0,
            }),
            view: View {
                zoom: 2.0,
                x: 0.25,
                y: 0.75,
            },
            ..Project::default()
        };
        p.excluded.insert("f02.jpg".into());
        p.overlay.name = true;
        write(&own, &p).unwrap();
        assert!(
            std::fs::read_dir(dir(&own))
                .unwrap()
                .flatten()
                .all(|e| e.path().extension().is_some_and(|x| x == "json")),
            "no temporary file is left"
        );
        assert_eq!(load_all(&own), vec![p.clone()]);
        remove(&own, &p.id).unwrap();
        assert!(load_all(&own).is_empty());
        restore(&own, &p.id).unwrap();
        assert_eq!(load_all(&own), vec![p]);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn files_are_bounded() {
        let own = std::env::temp_dir().join(format!("rimhub-proj-big-{}", std::process::id()));
        let mut p = Project {
            id: new_id("big"),
            ..Project::default()
        };
        for n in 0..3000 {
            p.excluded
                .insert(format!("rimworld-Greenseed-5500-1-01-08-{n}.jpg"));
        }
        assert!(write(&own, &p).is_err());
        assert!(load_all(&own).is_empty());
        std::fs::create_dir_all(dir(&own)).unwrap();
        std::fs::write(dir(&own).join("junk.json"), "{ not json").unwrap();
        assert!(load_all(&own).is_empty());
        assert!(!valid_id("../x"));
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn hand_edited_numbers_are_kept_inside_their_ranges_on_load() {
        let own = std::env::temp_dir().join(format!("rimhub-proj-clamp-{}", std::process::id()));
        std::fs::create_dir_all(dir(&own)).unwrap();
        let wild = r#"{"id":"abc","fps":0,"every_nth":0,"hold_last_s":900,"max_frames":0,
            "overlay":{"scale":50.0},"view":{"zoom":99.0,"x":-3.0,"y":7.0}}"#;
        std::fs::write(dir(&own).join("abc.json"), wild).unwrap();
        let p = &load_all(&own)[0];
        assert_eq!(
            (p.fps, p.every_nth, p.hold_last_s, p.max_frames),
            (6, 1, 5, None)
        );
        assert_eq!(
            (p.overlay.scale, p.view.zoom, p.view.x, p.view.y),
            (2.0, 4.0, 0.0, 1.0)
        );
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn the_writer_does_its_jobs_in_order_so_a_delete_stays_deleted() {
        let own = std::env::temp_dir().join(format!("rimhub-proj-writer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&own);
        let p = Project {
            id: new_id("w"),
            ..Project::default()
        };
        let waker: rune::Waker = std::sync::Arc::new(|| {});
        for threaded in [false, true] {
            let writer = Writer::new(own.clone(), threaded.then(|| waker.clone()));
            writer.submit(Job::Write(Box::new(p.clone())));
            writer.submit(Job::Remove(p.id.clone()));
            writer.submit(Job::Write(Box::new(Project {
                id: new_id("other"),
                ..Project::default()
            })));
            writer.submit(Job::Restore(p.id.clone()));
            writer.submit(Job::Remove(p.id.clone()));
            // Dropping the sender ends the thread once the queue is drained; the thread holds
            // the other clone of `errors`, so a count of one means every job has run.
            let Writer { send, errors, .. } = writer;
            drop(send);
            let deadline = Instant::now() + Duration::from_secs(30);
            while std::sync::Arc::strong_count(&errors) > 1 {
                assert!(Instant::now() < deadline, "the writer never finished");
                std::thread::sleep(Duration::from_millis(5));
            }
            let left = load_all(&own);
            assert_eq!(left.len(), 1, "threaded {threaded}");
            assert_ne!(left[0].id, p.id);
            assert!(errors.lock().unwrap().is_empty());
            let _ = std::fs::remove_dir_all(&own);
        }
    }

    #[test]
    fn autosave_waits_for_a_quiet_second() {
        let t = Instant::now();
        assert!(!due(None, t));
        assert!(!due(Some(t), t + Duration::from_millis(900)));
        assert!(due(Some(t), t + Duration::from_millis(1000)));
    }
}
