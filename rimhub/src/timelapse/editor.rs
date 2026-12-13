//! The open project: its pictures chosen, the playhead, the preview cache and ring, and the
//! actions that change them. Every edit is an `Action`; the project is saved on a thread a
//! second after the last one. No picture is ever written, moved or deleted here.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Instant;

use rune::Waker;
use serde::{Deserialize, Serialize};

use super::cache::{self, Progress};
use super::compose;
use super::frames::{Colony, GameDate};
use super::playback::{self, Playback, Ring, Spec};
use super::project::{
    self, Corner, DateForm, Fit, Format, Project, RenderPreset, Selection, Size, Style, View,
};
use crate::app::{Action, App};
use crate::images::Images;
use crate::language::tr;
use crate::tr;

/// What `TimelapseEdit` can change; every field that is set changes, the rest stay.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    pub from: Option<GameDate>,
    pub to: Option<GameDate>,
    /// Use the colony's whole run again.
    pub whole_run: Option<bool>,
    pub nth: Option<u32>,
    /// Pictures per in-game year to aim for (sets `nth`).
    pub per_year: Option<f32>,
    pub max_frames: Option<u32>,
    pub fps: Option<u32>,
    pub hold: Option<u32>,
    pub size: Option<Size>,
    pub fit: Option<Fit>,
    pub format: Option<Format>,
    /// How much of each picture is shown: 1 to 4 times in.
    pub zoom: Option<f32>,
    /// Where the shown part is centred, 0 to 1 each way.
    pub pan: Option<(f32, f32)>,
    pub date: Option<bool>,
    pub date_form: Option<DateForm>,
    pub date_corner: Option<Corner>,
    pub hour: Option<bool>,
    pub name: Option<bool>,
    pub name_text: Option<String>,
    pub name_corner: Option<Corner>,
    pub style: Option<Style>,
    pub text_size: Option<f32>,
    pub year_pop: Option<bool>,
    pub keep_abandoned: Option<bool>,
}

pub struct Editor {
    pub project: Project,
    /// Draft title while the rename row is open; committed only by Save.
    pub rename: Option<rune::TextEdit>,
    pub sel: Selection,
    pub play: Playback,
    /// A picture picked in the filmstrip (by file name), whether or not the video has it.
    pub focus: Option<String>,
    /// Pictures found missing on the disk.
    pub gone: HashSet<String>,
    pub ring: Ring,
    pub thumbs: Images,
    pub cache: Option<Arc<Progress>>,
    /// Colony picture index → place in the order the cache builds in.
    rank: std::collections::HashMap<usize, usize>,
    /// The pixels of the pictures, for the readout and the video's size.
    pub source: (u32, u32),
    dirty: Option<Instant>,
    forward: bool,
    known: Option<(usize, bool)>,
    cache_seen: usize,
    data: PathBuf,
    per_year: Option<f32>,
}

impl Editor {
    fn new(project: Project, waker: Option<Waker>) -> Editor {
        let thumbs = Images::bounded(400, 48 << 20);
        let mut thumbs = thumbs;
        if waker.is_some() {
            thumbs.run_in_background();
        }
        Editor {
            project,
            rename: None,
            sel: Selection::default(),
            play: Playback::default(),
            focus: None,
            gone: HashSet::new(),
            ring: Ring::new(waker),
            thumbs,
            cache: None,
            rank: Default::default(),
            source: (0, 0),
            dirty: None,
            forward: true,
            known: None,
            cache_seen: 0,
            data: PathBuf::new(),
            per_year: None,
        }
    }

    /// RimHub's own folder, where the preview cache is.
    pub fn cache_data(&self) -> PathBuf {
        self.data.clone()
    }

    /// Pictures per in-game year in the range, if the pictures have dates.
    pub fn per_year(&self) -> Option<f32> {
        self.per_year
    }

    /// The video's size in pixels.
    pub fn out(&self) -> (u32, u32) {
        self.project.out_size(match self.source {
            (0, _) | (_, 0) => (1080, 1080),
            s => s,
        })
    }

    /// Whether the cache has built the shrunk copy of colony picture `i` by now (a little
    /// behind the truth: the workers' latest few are counted as not yet).
    pub fn cached(&self, i: usize) -> bool {
        let Some(cache) = &self.cache else {
            return false;
        };
        match self.rank.get(&i) {
            Some(&r) => cache.complete() || r + 4 <= cache.done(),
            None => false,
        }
    }

    /// The colony picture the filmstrip is centred on.
    pub fn centre(&self, colony: &Colony) -> Option<usize> {
        let by_name = self.focus.as_ref().and_then(|file| {
            self.sel
                .browse
                .iter()
                .copied()
                .find(|&i| colony.frames[i].file == *file)
        });
        by_name.or_else(|| self.sel.play.get(self.play.at).copied())
    }

    pub fn play_started(&self) -> Option<Instant> {
        self.play.started()
    }

    pub fn playing_at(&self) -> Option<usize> {
        self.sel.play.get(self.play.at).copied()
    }
}

/// Set once a run with no folder of its own has used the throwaway one below.
static FALLBACK_USED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The throwaway data folder of a run without a folder of its own (a headless run, a test).
fn fallback_folder() -> PathBuf {
    std::env::temp_dir().join(format!("rimhub-timelapse-{}", std::process::id()))
}

/// Takes the throwaway folders of earlier runs (named for their process, over an hour old) away
/// the first time this run needs one of its own.
fn clear_stale_fallbacks() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
            return;
        };
        let old = std::time::Duration::from_secs(3600);
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let stale = name.starts_with("rimhub-timelapse-")
                && e.metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > old));
            if stale {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}

/// Removes this run's throwaway folder, if it made one. The timelapse state does this as it goes.
pub fn remove_fallback() {
    if FALLBACK_USED.load(std::sync::atomic::Ordering::Relaxed) {
        let _ = std::fs::remove_dir_all(fallback_folder());
    }
}

/// RimHub's own folder, or a throwaway one when there is none (a run without a real data folder).
pub(super) fn data(s: &App) -> PathBuf {
    s.mod_settings.own.clone().unwrap_or_else(|| {
        clear_stale_fallbacks();
        FALLBACK_USED.store(true, std::sync::atomic::Ordering::Relaxed);
        fallback_folder()
    })
}

fn windowed(s: &App) -> Option<Waker> {
    s.waker.clone().filter(|_| !rune::is_headless())
}

/// Hands a job to the one thread that does all the project file work, in order.
fn submit(s: &mut App, job: project::Job) {
    let Some(own) = s.mod_settings.own.clone() else {
        return;
    };
    let waker = windowed(s);
    let stale = s
        .timelapse
        .writer
        .as_ref()
        .is_none_or(|w| w.own() != own.as_path());
    if stale {
        s.timelapse.writer = Some(project::Writer::new(own, waker));
    }
    if let Some(writer) = &s.timelapse.writer {
        writer.submit(job);
    }
}

fn colony<'a>(s: &'a App, id: &str) -> Option<&'a Colony> {
    s.timelapse
        .found
        .as_ref()?
        .colonies
        .iter()
        .find(|c| c.id == id)
}

/// A project by id, or by name (case-blind).
fn find_project(s: &App, key: &str) -> Option<usize> {
    let all = &s.timelapse.projects;
    all.iter().position(|p| p.id == key).or_else(|| {
        all.iter()
            .position(|p| p.name.eq_ignore_ascii_case(key.trim()))
    })
}

fn find_colony(s: &App, key: &str) -> Option<String> {
    let found = s.timelapse.found.as_ref()?;
    let key = key.trim();
    found
        .colonies
        .iter()
        .find(|c| {
            c.id == key
                || c.seed == key
                || c.title().eq_ignore_ascii_case(key)
                || c.tile
                    .as_ref()
                    .is_some_and(|t| format!("{}/{t}", c.seed) == key)
        })
        .map(|c| c.id.clone())
}

fn editor(s: &mut App) -> Result<&mut Editor, String> {
    s.timelapse
        .editor
        .as_mut()
        .ok_or_else(|| tr("Open a timelapse first").to_owned())
}

/// Marks the open project changed: its file is written a second after the last edit.
fn touch(s: &mut App) {
    let Some(ed) = s.timelapse.editor.as_mut() else {
        return;
    };
    ed.project.changed = project::now_ms();
    ed.dirty = Some(Instant::now());
    let copy = ed.project.clone();
    if let Some(slot) = s.timelapse.projects.iter_mut().find(|p| p.id == copy.id) {
        *slot = copy;
    }
}

/// Writes the open project when its quiet second is over (`now` is the clock). Returns whether
/// anything changed on screen (a write that failed says so).
pub fn autosave(s: &mut App, now: Instant) -> bool {
    let mut changed = false;
    let failed = s
        .timelapse
        .writer
        .as_ref()
        .map(project::Writer::take_errors)
        .unwrap_or_default();
    if let Some(why) = failed.into_iter().next_back() {
        s.notice = tr!("Couldn't save the timelapse: {}", why);
        changed = true;
    }
    let Some(ed) = s.timelapse.editor.as_mut() else {
        return changed;
    };
    if !project::due(ed.dirty, now) {
        return changed;
    }
    ed.dirty = None;
    let copy = ed.project.clone();
    submit(s, project::Job::Write(Box::new(copy)));
    changed
}

/// How long until the project has to be written, if it has to.
pub fn save_in(s: &App, now: Instant) -> Option<std::time::Duration> {
    let at = s.timelapse.editor.as_ref()?.dirty?;
    Some((at + project::AUTOSAVE).saturating_duration_since(now))
}

/// Chooses the pictures, aims the ring at them, and (when the choice changed) restarts the
/// preview cache over them.
pub fn refresh(s: &mut App) {
    let own = data(s);
    let root = cache::root(&own);
    let windowed = windowed(s);
    let t = &mut s.timelapse;
    let (Some(ed), Some(found)) = (t.editor.as_mut(), t.found.as_ref()) else {
        return;
    };
    let Some(colony) = found.colonies.iter().find(|c| c.id == ed.project.colony) else {
        ed.sel = Selection::default();
        return;
    };
    ed.data = own;
    let sel = project::select(&ed.project, colony, &ed.gone);
    let changed = sel != ed.sel;
    ed.sel = sel;
    ed.play.at = ed.play.at.min(ed.sel.play.len().saturating_sub(1));
    let first_frame = ed.sel.play.first().map(|&i| &colony.frames[i]);
    ed.source = first_frame.map_or((0, 0), |f| (f.w, f.h));
    let first = colony.first(ed.project.keep_abandoned);
    let (a, b) = range_dates(Some(colony), &ed.sel);
    ed.per_year = project::per_year(a, b, ed.sel.play.len());
    let fps = ed.project.fps;
    let mut since_year = 0usize;
    let mut year = None;
    let frames = ed
        .sel
        .play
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
                path: cache::path_of(&root, &colony.id, &f.file, f.bytes, f.modified),
                date: f.date,
                pop: compose::pop(since_year, fps),
            }
        })
        .collect();
    let spec = Spec {
        frames,
        fit: ed.project.fit,
        view: ed.project.view.clamped(),
        overlay: ed.project.overlay.clone(),
        first,
        name: colony.title(),
        out: playback::preview_size(ed.out()),
    };
    ed.ring.set_spec(Some(spec));
    if changed || ed.cache.is_none() {
        // Build order: the video's pictures first, then the rest the filmstrip shows.
        let mut order = ed.sel.play.clone();
        let inside: HashSet<usize> = order.iter().copied().collect();
        order.extend(
            ed.sel
                .browse
                .iter()
                .copied()
                .filter(|i| !inside.contains(i)),
        );
        ed.rank = order.iter().enumerate().map(|(r, &i)| (i, r)).collect();
        let items: Vec<cache::Item> = order
            .iter()
            .map(|&i| {
                let f = &colony.frames[i];
                cache::Item {
                    file: f.file.clone(),
                    src: colony.folder.join(&f.file),
                    dst: cache::path_of(&root, &colony.id, &f.file, f.bytes, f.modified),
                    pixels: u64::from(f.w) * u64::from(f.h),
                }
            })
            .collect();
        if let Some(old) = ed.cache.take() {
            old.cancel();
        }
        ed.cache_seen = 0;
        let own = data_of(&root);
        let id = colony.id.clone();
        ed.cache = Some(match windowed {
            Some(waker) => cache::start(items, &own, &id, Some(waker)),
            None => cache::build_in_place(items, &own, &id),
        });
    }
    let (at, forward) = (ed.play.at, ed.forward);
    ed.ring.want(at, forward);
    landed(s);
}

/// `<own>` from `<own>/timelapse/cache`.
fn data_of(root: &std::path::Path) -> PathBuf {
    root.parent()
        .and_then(std::path::Path::parent)
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Notices what the cache build has done: pictures it found gone leave the video.
fn landed(s: &mut App) {
    let Some(ed) = s.timelapse.editor.as_mut() else {
        return;
    };
    let Some(cache) = ed.cache.clone() else {
        return;
    };
    if !cache.finished() {
        return;
    }
    let before = ed.gone.len();
    ed.gone.extend(cache.missing());
    if ed.gone.len() != before {
        refresh(s);
    }
}

/// Lands cache progress and pictures the ring finished. Returns whether the screen changed.
pub fn poll(s: &mut App) -> bool {
    let Some(ed) = s.timelapse.editor.as_mut() else {
        return false;
    };
    let mut changed = false;
    let done = ed.cache.as_ref().map_or(0, |c| c.done());
    if done != ed.cache_seen {
        ed.cache_seen = done;
        let (at, forward) = (ed.play.at, ed.forward);
        ed.ring.want(at, forward);
        changed = true;
    }
    let now = (ed.play.at, ed.ring.ready(ed.play.at));
    if ed.known != Some(now) {
        ed.known = Some(now);
        changed = true;
    }
    if ed.cache.as_ref().is_some_and(|c| c.finished()) {
        let before = ed.gone.len();
        landed(s);
        changed |= s
            .timelapse
            .editor
            .as_ref()
            .is_some_and(|e| e.gone.len() != before);
    }
    changed | autosave(s, Instant::now())
}

/// The clock moved: the playhead may move on. `now` is the clock; tests give their own.
pub fn tick(s: &mut App, now: Instant) -> bool {
    let Some(ed) = s.timelapse.editor.as_mut() else {
        return false;
    };
    let (fps, hold, len) = (ed.project.fps, ed.project.hold_last_s, ed.sel.play.len());
    let before = ed.play.at;
    let moved = {
        let ring = &ed.ring;
        ed.play.tick(now, fps, hold, len, |i| ring.ready(i))
    };
    if ed.play.at != before {
        ed.forward = ed.play.at > before || ed.play.at == 0;
        let (at, forward) = (ed.play.at, ed.forward);
        ed.focus = None;
        ed.ring.want(at, forward);
    } else if ed.play.buffering {
        let (at, forward) = (ed.play.at, ed.forward);
        ed.ring.want(at + 1, forward);
    }
    moved
}

/// For the window's poll: plays, saves, and asks to be woken for whichever is next.
pub fn window_effects(s: &mut App, tx: &mut rune::Tx) -> bool {
    let now = Instant::now();
    let mut changed = tick(s, now);
    changed |= autosave(s, now);
    if let Some(ed) = s.timelapse.editor.as_ref() {
        if let Some(wait) = ed.play.wake_in(
            now,
            ed.project.fps,
            ed.project.hold_last_s,
            ed.sel.play.len(),
        ) {
            tx.wake_after(wait);
        }
        if let Some(wait) = save_in(s, now) {
            tx.wake_after(wait);
        }
    }
    changed
}

fn open_project(s: &mut App, index: usize) -> Result<String, String> {
    let project = s.timelapse.projects[index].clone();
    if colony(s, &project.colony).is_none() {
        return Err(tr(
            "The pictures of this project aren't there. Look for pictures again, or open another project.",
        )
        .into());
    }
    let name = project.name.clone();
    s.timelapse.editor = Some(Editor::new(project, windowed(s)));
    refresh(s);
    Ok(tr!("Opened {}", name))
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn frame_name(s: &App, file: &str) -> Result<(), String> {
    let ed = s
        .timelapse
        .editor
        .as_ref()
        .ok_or_else(|| tr("Open a timelapse first").to_owned())?;
    let colony =
        colony(s, &ed.project.colony).ok_or_else(|| tr("Open a timelapse first").to_owned())?;
    match ed.sel.browse.iter().any(|&i| colony.frames[i].file == file) {
        true => Ok(()),
        false => Err(tr("That picture isn't in this timelapse's range").into()),
    }
}

fn apply_edit(s: &mut App, e: &Edit) -> Result<String, String> {
    let (first, last, count) = {
        let t = &s.timelapse;
        let ed = t
            .editor
            .as_ref()
            .ok_or_else(|| tr("Open a timelapse first").to_owned())?;
        let (first, last) = range_dates(s_found(t, &ed.project.colony), &ed.sel);
        (
            first,
            last,
            ed.sel.browse.len().saturating_sub(ed.sel.left_out),
        )
    };
    let mut p2 = editor(s)?.project.clone();
    let mut custom = false;
    let fail = |text: String| -> Result<String, String> { Err(text) };
    if let Some(from) = e.from {
        p2.from = Some(from);
    }
    if let Some(to) = e.to {
        p2.to = Some(to);
    }
    if e.whole_run == Some(true) {
        p2.from = None;
        p2.to = None;
    }
    if let (Some(a), Some(b)) = (p2.from, p2.to)
        && (a.year, a.quadrum, a.day) > (b.year, b.quadrum, b.day)
    {
        return fail(tr("The start is after the end").into());
    }
    if let Some(n) = e.nth {
        if !project::NTH.contains(&n) {
            return fail(tr!("Every Nth frame is 1 to {}", *project::NTH.end()));
        }
        p2.every_nth = n;
        custom = true;
    }
    if let Some(want) = e.per_year {
        if want <= 0.0 {
            return fail(tr("Pictures per year must be more than none").into());
        }
        let base = project::per_year(first, last, count).unwrap_or(want);
        p2.every_nth = ((base / want).round() as u32).clamp(1, *project::NTH.end());
        custom = true;
    }
    if let Some(n) = e.max_frames {
        p2.max_frames = (n > 0).then_some(n.min(20_000));
        custom = true;
    }
    if let Some(fps) = e.fps {
        if !project::FPS.contains(&fps) {
            return fail(tr!(
                "Speed is {} to {} frames per second",
                *project::FPS.start(),
                *project::FPS.end()
            ));
        }
        p2.fps = fps;
        custom = true;
    }
    if let Some(h) = e.hold {
        if !project::HOLD.contains(&h) {
            return fail(tr!(
                "The last picture can stay {} to {} seconds",
                *project::HOLD.start(),
                *project::HOLD.end()
            ));
        }
        p2.hold_last_s = h;
        custom = true;
    }
    if let Some(size) = e.size {
        p2.size = size;
        custom = true;
    }
    if let Some(fit) = e.fit {
        p2.fit = fit;
        custom = true;
    }
    if let Some(format) = e.format {
        p2.format = format;
        custom = true;
    }
    if let Some(zoom) = e.zoom {
        if !(1.0..=View::MOST_ZOOM).contains(&zoom) {
            return fail(tr!("Zoom is 1 to {} times", View::MOST_ZOOM));
        }
        p2.view.zoom = zoom;
    }
    if let Some((x, y)) = e.pan {
        p2.view.x = clamp01(x);
        p2.view.y = clamp01(y);
    }
    // Keep the centre where the picture can still fill the frame, so dragging past an edge
    // doesn't pile up and the next drag moves at once.
    if let source @ (1.., 1..) = editor(s)?.source {
        p2.view = compose::kept_inside(source, p2.out_size(source), p2.fit, p2.view);
    }
    let o = &mut p2.overlay;
    if let Some(v) = e.date {
        o.date = v;
    }
    if let Some(v) = e.date_form {
        o.date_form = v;
    }
    if let Some(v) = e.date_corner {
        o.date_corner = v;
    }
    if let Some(v) = e.hour {
        o.hour = v;
    }
    if let Some(v) = e.name {
        o.name = v;
    }
    if let Some(text) = &e.name_text {
        if text.chars().count() > 60 {
            return fail(tr("The name can be 60 letters at most").into());
        }
        o.name_text = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
    }
    if let Some(v) = e.name_corner {
        o.name_corner = v;
    }
    if let Some(v) = e.style {
        o.style = v;
    }
    if let Some(v) = e.text_size {
        if !(0.5..=2.0).contains(&v) {
            return fail(tr("Text size is 0.5 to 2 times").into());
        }
        o.scale = v;
    }
    if let Some(v) = e.year_pop {
        o.year_pop = v;
    }
    if let Some(v) = e.keep_abandoned {
        p2.keep_abandoned = v;
    }
    if custom {
        p2.preset = RenderPreset::Custom;
    }
    let ed = editor(s)?;
    if p2 == ed.project {
        return Ok(tr("Nothing changed").into());
    }
    ed.project = p2;
    touch(s);
    refresh(s);
    Ok(summary(s))
}

fn s_found<'a>(t: &'a super::Timelapse, id: &str) -> Option<&'a Colony> {
    t.found.as_ref()?.colonies.iter().find(|c| c.id == id)
}

/// The first and last dates among the pictures a selection browses.
fn range_dates(colony: Option<&Colony>, sel: &Selection) -> (Option<GameDate>, Option<GameDate>) {
    let Some(colony) = colony else {
        return (None, None);
    };
    let mut dates = sel.browse.iter().filter_map(|&i| colony.frames[i].date);
    (dates.clone().next(), dates.next_back())
}

/// "412 frames, 17 s at 24 fps": what the video comes to.
pub fn summary_of(ed: &Editor) -> String {
    tr!(
        "{} frames, {} s at {} fps",
        ed.sel.play.len(),
        format!("{:.0}", ed.project.seconds(ed.sel.play.len()).ceil()),
        ed.project.fps
    )
}

pub fn summary(s: &App) -> String {
    s.timelapse
        .editor
        .as_ref()
        .map(summary_of)
        .unwrap_or_default()
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::TimelapseNew { colony } => {
            if s.timelapse.projects.len() >= project::MAX_PROJECTS {
                return Err(tr("There are 200 timelapses. Delete one to make a new one.").into());
            }
            let id = find_colony(s, colony)
                .ok_or_else(|| tr("No colony by that name. Look for pictures first.").to_owned())?;
            let c = colony_clone(s, &id).ok_or_else(|| tr("No colony by that name").to_owned())?;
            let p = Project {
                id: project::new_id(&id),
                name: tr!("{}, whole run", c.title()),
                colony: id,
                folder: c.folder.clone(),
                keep_abandoned: s.timelapse.keep_reloaded,
                changed: project::now_ms(),
                ..Project::default()
            };
            s.timelapse.projects.insert(0, p);
            let said = open_project(s, 0)?;
            if let Some(ed) = s.timelapse.editor.as_mut() {
                ed.dirty = Some(Instant::now());
            }
            Ok(said)
        }
        Action::TimelapseOpen { project } => {
            let i = find_project(s, project)
                .ok_or_else(|| tr("No timelapse by that name").to_owned())?;
            open_project(s, i)
        }
        Action::TimelapseClose => {
            super::export::cancel(s);
            if let Some(ed) = s.timelapse.editor.as_mut() {
                if let Some(old) = ed.cache.take() {
                    old.cancel();
                }
                // The last edits go to disk now, after any write already queued.
                ed.dirty = None;
                let copy = ed.project.clone();
                submit(s, project::Job::Write(Box::new(copy)));
            }
            s.timelapse.editor = None;
            Ok(tr("Back to the timelapses").into())
        }
        Action::TimelapseRenameStart => {
            let ed = editor(s)?;
            ed.rename = Some(rune::TextEdit::new(ed.project.name.as_str()));
            Ok(tr("Rename timelapse").into())
        }
        Action::TimelapseRenameCancel => {
            editor(s)?.rename = None;
            Ok(tr("Rename cancelled").into())
        }
        Action::TimelapseRenameSave => {
            let (id, draft) = {
                let ed = editor(s)?;
                let draft = ed
                    .rename
                    .as_ref()
                    .map(|name| name.text.clone())
                    .ok_or_else(|| tr("Rename the timelapse first").to_owned())?;
                (ed.project.id.clone(), draft)
            };
            project_op(s, "rename", &id, Some(&draft))
        }
        Action::TimelapseProject { op, project, name } => {
            project_op(s, op, project, name.as_deref())
        }
        Action::TimelapseRenderPreset { preset } => {
            if *preset == RenderPreset::Custom {
                return Err(tr("Custom is what editing a setting makes it").into());
            }
            let ed = editor(s)?;
            ed.project.apply_preset(*preset);
            touch(s);
            refresh(s);
            Ok(tr!("{}: {}", tr(preset.label()), summary(s)))
        }
        Action::TimelapseEdit { edit } => apply_edit(s, edit),
        Action::TimelapseLeaveOut { frame, out } => {
            frame_name(s, frame)?;
            let ed = editor(s)?;
            if *out {
                if ed.project.excluded.len() >= project::MAX_LEFT_OUT
                    && !ed.project.excluded.contains(frame)
                {
                    return Err(tr("That's a lot of single pictures to leave out. Use the range or Every Nth frame instead.").into());
                }
                ed.project.excluded.insert(frame.clone());
            } else {
                ed.project.excluded.remove(frame);
            }
            touch(s);
            refresh(s);
            Ok(match out {
                true => tr("Left out of the video"),
                false => tr("Back in the video"),
            }
            .into())
        }
        Action::TimelapseSeek { frame } => {
            let ed = editor(s)?;
            let len = ed.sel.play.len();
            let before = ed.play.at;
            ed.play.seek(*frame, len);
            ed.forward = ed.play.at >= before;
            ed.focus = None;
            let (at, forward) = (ed.play.at, ed.forward);
            ed.ring.want(at, forward);
            Ok(tr!("Picture {} of {}", ed.play.at + 1, len))
        }
        Action::TimelapseStep { by } => {
            let ed = editor(s)?;
            let len = ed.sel.play.len();
            ed.play.pause();
            ed.play.step(*by, len);
            ed.forward = *by >= 0;
            ed.focus = None;
            let (at, forward) = (ed.play.at, ed.forward);
            ed.ring.want(at, forward);
            Ok(tr!("Picture {} of {}", ed.play.at + 1, len))
        }
        Action::TimelapseFocus { file } => {
            frame_name(s, file)?;
            let id = editor(s)?.project.colony.clone();
            let c = colony_clone(s, &id);
            let ed = editor(s)?;
            ed.play.pause();
            ed.focus = Some(file.clone());
            // The playhead goes to this picture, or the next one the video has.
            if let Some(c) = c
                && let Some(pos) = ed
                    .sel
                    .browse
                    .iter()
                    .position(|&i| c.frames[i].file == *file)
            {
                let target = ed.sel.browse[pos..]
                    .iter()
                    .find_map(|b| ed.sel.play.iter().position(|p| p == b))
                    .unwrap_or(ed.sel.play.len().saturating_sub(1));
                let len = ed.sel.play.len();
                ed.play.seek(target, len);
                let (at, forward) = (ed.play.at, ed.forward);
                ed.ring.want(at, forward);
            }
            Ok(file.clone())
        }
        Action::TimelapsePlay { on } => {
            let ed = editor(s)?;
            match on {
                true => {
                    if ed.sel.play.is_empty() {
                        return Err(tr("There are no pictures to play").into());
                    }
                    ed.focus = None;
                    ed.forward = true;
                    let len = ed.sel.play.len();
                    ed.play.play(Instant::now(), len);
                    Ok(tr("Playing"))
                }
                false => {
                    ed.play.pause();
                    Ok(tr("Paused"))
                }
            }
            .map(Into::into)
        }
        Action::TimelapseLoop { on } => {
            editor(s)?.play.looping = *on;
            Ok(match on {
                true => tr("Playing over and over"),
                false => tr("Playing once"),
            }
            .into())
        }
        Action::TimelapsePrepare => {
            editor(s)?.cache = None;
            refresh(s);
            Ok(tr("Preparing the preview").into())
        }
        Action::TimelapsePrepareCancel => {
            let ed = editor(s)?;
            if let Some(c) = &ed.cache {
                c.cancel();
            }
            Ok(tr("Stopped preparing the preview").into())
        }
        _ => Err("Not a project action".into()),
    }
}

fn colony_clone(s: &App, id: &str) -> Option<Colony> {
    colony(s, id).cloned()
}

fn project_op(s: &mut App, op: &str, key: &str, name: Option<&str>) -> Result<String, String> {
    if op == "restore" {
        let p = s
            .timelapse
            .removed
            .take()
            .ok_or_else(|| tr("There is no deleted timelapse to bring back").to_owned())?;
        submit(s, project::Job::Restore(p.id.clone()));
        let said = tr!("Brought back {}", p.name);
        s.timelapse.projects.insert(0, p);
        return Ok(said);
    }
    let i = find_project(s, key).ok_or_else(|| tr("No timelapse by that name").to_owned())?;
    let id = s.timelapse.projects[i].id.clone();
    match op {
        "edit-name" => {
            open_project(s, i)?;
            s.run(&Action::TimelapseRenameStart)
        }
        "rename" => {
            let name = project::title(name.unwrap_or_default()).map_err(|why| match why {
                project::NameError::Empty => tr("Give the timelapse a name").to_owned(),
                project::NameError::TooLong => {
                    tr("A timelapse's name can be 80 characters at most").to_owned()
                }
                project::NameError::Unsafe => {
                    tr("A timelapse name can't contain line breaks or control characters")
                        .to_owned()
                }
            })?;
            s.timelapse.projects[i].name = name.clone();
            if let Some(ed) = s.timelapse.editor.as_mut().filter(|e| e.project.id == id) {
                ed.project.name = name.clone();
                ed.project.changed = project::now_ms();
                ed.rename = None;
                ed.dirty = None;
                let copy = ed.project.clone();
                s.timelapse.projects[i] = copy.clone();
                submit(s, project::Job::Write(Box::new(copy)));
            } else {
                s.timelapse.projects[i].changed = project::now_ms();
                let copy = s.timelapse.projects[i].clone();
                submit(s, project::Job::Write(Box::new(copy)));
            }
            Ok(tr!("Renamed to {}", name))
        }
        "duplicate" => {
            if s.timelapse.projects.len() >= project::MAX_PROJECTS {
                return Err(tr("There are 200 timelapses. Delete one to make a new one.").into());
            }
            let mut copy = s.timelapse.projects[i].clone();
            copy.id = project::new_id(&id);
            copy.name = tr!("{} (copy)", copy.name);
            copy.changed = project::now_ms();
            submit(s, project::Job::Write(Box::new(copy.clone())));
            let said = tr!("Made {}", copy.name);
            s.timelapse.projects.insert(0, copy);
            Ok(said)
        }
        "delete" => {
            let p = s.timelapse.projects.remove(i);
            if s.timelapse
                .editor
                .as_ref()
                .is_some_and(|e| e.project.id == id)
            {
                s.timelapse.editor = None;
            }
            submit(s, project::Job::Remove(p.id.clone()));
            let said = tr!("Deleted {}. The pictures are untouched.", p.name);
            s.timelapse.removed = Some(p);
            Ok(said)
        }
        _ => Err(tr("Projects can be renamed, duplicated, deleted or restored").into()),
    }
}

/// Reads the projects on a thread (in place without a window) once.
pub fn load_projects(s: &mut App) {
    if s.timelapse.projects_loaded || s.timelapse.loading_projects.is_some() {
        return;
    }
    let Some(own) = s.mod_settings.own.clone() else {
        s.timelapse.projects_loaded = true;
        return;
    };
    match windowed(s) {
        None => {
            s.timelapse.projects = project::load_all(&own);
            s.timelapse.projects_loaded = true;
        }
        Some(waker) => {
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(project::load_all(&own));
                waker();
            });
            s.timelapse.loading_projects = Some(receive);
        }
    }
}

/// Lands the project list when its thread is done.
pub fn poll_projects(s: &mut App) -> bool {
    let Some(receive) = &s.timelapse.loading_projects else {
        return false;
    };
    match receive.try_recv() {
        Ok(mut list) => {
            s.timelapse.loading_projects = None;
            s.timelapse.projects_loaded = true;
            // Projects made while it read stay on top.
            list.retain(|p| !s.timelapse.projects.iter().any(|q| q.id == p.id));
            s.timelapse.projects.extend(list);
            true
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => false,
        Err(_) => {
            s.timelapse.loading_projects = None;
            false
        }
    }
}

/// Real small pictures on disk for the first made-up colony, so scenes and tests have something
/// to shrink and play. A frame every `every` of the made-up colony, each a gradient that turns
/// from spring green to autumn gold with the years. Returns the folder.
pub fn made_up_pictures(s: &mut App, every: usize) -> PathBuf {
    let dir = data(s).join("made-up-frames");
    let _ = std::fs::create_dir_all(&dir);
    if let Some(found) = s.timelapse.found.as_mut()
        && let Some(c) = found.colonies.first_mut()
    {
        c.folder = dir.clone();
        c.frames = c.frames.iter().step_by(every.max(1)).cloned().collect();
        let n = c.frames.len().max(2) - 1;
        for (k, f) in c.frames.iter_mut().enumerate() {
            let t = k as f32 / n as f32;
            let (w, h) = (360u32, 360u32);
            let img = image::RgbImage::from_fn(w, h, |x, y| {
                let sky = y as f32 / h as f32;
                let grass = [60.0 + 120.0 * t, 130.0 - 30.0 * t, 70.0 - 30.0 * t];
                let air = [120.0 + 40.0 * t, 170.0 - 40.0 * t, 220.0 - 90.0 * t];
                let mix = |a: f32, b: f32| a * (1.0 - sky) + b * sky;
                // A little path of "buildings" that grows as the colony does.
                let built =
                    (x as f32 / w as f32) < 0.15 + 0.6 * t && y > h * 3 / 5 && y < h * 3 / 4;
                let base = if built {
                    [150.0, 110.0, 80.0]
                } else {
                    [
                        mix(air[0], grass[0]),
                        mix(air[1], grass[1]),
                        mix(air[2], grass[2]),
                    ]
                };
                image::Rgb([base[0] as u8, base[1] as u8, base[2] as u8])
            });
            f.w = w;
            f.h = h;
            let path = dir.join(&f.file);
            let _ = img.save_with_format(&path, image::ImageFormat::Jpeg);
            f.bytes = std::fs::metadata(&path).map_or(f.bytes, |m| m.len());
        }
    }
    dir
}

/// Scenes and tests: the made-up colony's pictures on disk and a project open over them, the
/// playhead part-way in. Returns whether there was a colony to open.
pub fn made_up_project(s: &mut App, every: usize) -> bool {
    s.show(crate::layout::Screen::Timelapse);
    if s.timelapse.found.is_none() {
        s.timelapse.found = Some(super::frames::made_up());
    }
    made_up_pictures(s, every);
    let Some(colony) = s.timelapse.found.as_ref().map(|f| f.colonies[0].id.clone()) else {
        return false;
    };
    s.apply(&Action::TimelapseNew { colony }).is_ok()
        && s.apply(&Action::TimelapseSeek { frame: 14 }).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Screen;
    use std::time::Duration;

    /// A demo app with a made-up colony of 24 real pictures and an own folder in the temp dir.
    fn app(name: &str) -> (App, PathBuf) {
        let mut s = App::demo();
        let own = std::env::temp_dir().join(format!("rimhub-editor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&own);
        std::fs::create_dir_all(&own).unwrap();
        s.mod_settings.own = Some(own.clone());
        s.timelapse.found = Some(crate::timelapse::frames::made_up());
        s.show(Screen::Timelapse);
        made_up_pictures(&mut s, 18);
        (s, own)
    }

    fn colony_id(s: &App) -> String {
        s.timelapse.found.as_ref().unwrap().colonies[0].id.clone()
    }

    fn open(s: &mut App) {
        let id = colony_id(s);
        s.apply(&Action::TimelapseNew { colony: id }).unwrap();
    }

    fn edit(s: &mut App, edit: Edit) -> Result<String, String> {
        s.apply(&Action::TimelapseEdit { edit })
            .map(|()| String::new())
    }

    #[test]
    fn a_new_project_covers_the_whole_run_and_plays_from_the_cache() {
        let (mut s, own) = app("new");
        open(&mut s);
        let ed = s.timelapse.editor.as_ref().unwrap();
        let total = s.timelapse.found.as_ref().unwrap().colonies[0]
            .frames
            .iter()
            .filter(|f| !f.reloaded)
            .count();
        assert_eq!(ed.sel.play.len(), total);
        assert!(ed.project.name.contains("Greenhaven"));
        assert!(ed.cache.as_ref().unwrap().finished());
        // The first picture was composed from its shrunk copy and is ready to show.
        assert!(ed.ring.ready(0));
        assert!(cache::root(&own).join(colony_id(&s)).is_dir());
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn edits_change_the_selection_and_turn_the_preset_custom() {
        let (mut s, own) = app("edits");
        open(&mut s);
        let all = s.timelapse.editor.as_ref().unwrap().sel.play.len();
        edit(
            &mut s,
            Edit {
                nth: Some(2),
                ..Edit::default()
            },
        )
        .unwrap();
        let ed = s.timelapse.editor.as_ref().unwrap();
        assert_eq!(ed.sel.play.len(), all.div_ceil(2));
        assert_eq!(ed.project.preset, RenderPreset::Custom);
        s.apply(&Action::TimelapseRenderPreset {
            preset: RenderPreset::Share,
        })
        .unwrap();
        let ed = s.timelapse.editor.as_ref().unwrap();
        assert_eq!(
            (ed.sel.play.len(), ed.project.preset),
            (all, RenderPreset::Share)
        );
        // Out of range values are refused with a sentence, and change nothing.
        assert!(
            edit(
                &mut s,
                Edit {
                    fps: Some(2),
                    ..Edit::default()
                }
            )
            .is_err()
        );
        assert!(
            edit(
                &mut s,
                Edit {
                    zoom: Some(9.0),
                    ..Edit::default()
                }
            )
            .is_err()
        );
        assert_eq!(s.timelapse.editor.as_ref().unwrap().project.fps, 24);
        // A range by date, and back to the whole run.
        let c = colony_clone(&s, &colony_id(&s)).unwrap();
        let (a, b) = (c.frames[3].date, c.frames[6].date);
        edit(
            &mut s,
            Edit {
                from: a,
                to: b,
                ..Edit::default()
            },
        )
        .unwrap();
        assert_eq!(s.timelapse.editor.as_ref().unwrap().sel.play.len(), 4);
        assert!(
            edit(
                &mut s,
                Edit {
                    from: b,
                    to: a,
                    ..Edit::default()
                }
            )
            .is_err()
        );
        edit(
            &mut s,
            Edit {
                whole_run: Some(true),
                ..Edit::default()
            },
        )
        .unwrap();
        assert_eq!(s.timelapse.editor.as_ref().unwrap().sel.play.len(), all);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn leaving_a_frame_out_and_back_in() {
        let (mut s, own) = app("leave");
        open(&mut s);
        let c = colony_clone(&s, &colony_id(&s)).unwrap();
        let file = c.frames[2].file.clone();
        let all = s.timelapse.editor.as_ref().unwrap().sel.play.len();
        s.apply(&Action::TimelapseLeaveOut {
            frame: file.clone(),
            out: true,
        })
        .unwrap();
        let ed = s.timelapse.editor.as_ref().unwrap();
        assert_eq!(
            (ed.sel.play.len(), ed.sel.left_out, ed.sel.browse.len()),
            (all - 1, 1, all)
        );
        s.apply(&Action::TimelapseLeaveOut {
            frame: file.clone(),
            out: false,
        })
        .unwrap();
        assert_eq!(s.timelapse.editor.as_ref().unwrap().sel.play.len(), all);
        assert!(
            s.apply(&Action::TimelapseLeaveOut {
                frame: "nothing.jpg".into(),
                out: true
            })
            .is_err()
        );
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn the_playhead_follows_the_clock_through_actions() {
        let (mut s, own) = app("play");
        open(&mut s);
        s.apply(&Action::TimelapsePlay { on: true }).unwrap();
        let t = s.timelapse.editor.as_ref().unwrap().play_started().unwrap();
        let frame = Duration::from_secs_f64(1.0 / 24.0);
        assert!(!tick(&mut s, t + frame / 2));
        assert!(tick(&mut s, t + frame));
        assert_eq!(s.timelapse.editor.as_ref().unwrap().play.at, 1);
        assert!(tick(&mut s, t + frame * 2));
        assert_eq!(s.timelapse.editor.as_ref().unwrap().play.at, 2);
        s.apply(&Action::TimelapsePlay { on: false }).unwrap();
        assert!(!tick(&mut s, t + frame * 9));
        s.apply(&Action::TimelapseSeek { frame: 5 }).unwrap();
        s.apply(&Action::TimelapseStep { by: -2 }).unwrap();
        assert_eq!(s.timelapse.editor.as_ref().unwrap().play.at, 3);
        s.apply(&Action::TimelapseSeek { frame: 9999 }).unwrap();
        let ed = s.timelapse.editor.as_ref().unwrap();
        assert_eq!(ed.play.at, ed.sel.play.len() - 1);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn edits_are_saved_a_quiet_second_later_and_close_saves_at_once() {
        let (mut s, own) = app("save");
        open(&mut s);
        let id = s.timelapse.editor.as_ref().unwrap().project.id.clone();
        let t = Instant::now();
        edit(
            &mut s,
            Edit {
                fps: Some(30),
                ..Edit::default()
            },
        )
        .unwrap();
        assert!(project::load_all(&own).is_empty(), "not yet");
        autosave(&mut s, t);
        assert!(
            project::load_all(&own).is_empty(),
            "still inside the second"
        );
        autosave(&mut s, t + Duration::from_secs(2));
        let saved = project::load_all(&own);
        assert_eq!(
            (saved.len(), saved[0].fps, saved[0].id.as_str()),
            (1, 30, id.as_str())
        );
        edit(
            &mut s,
            Edit {
                fps: Some(12),
                ..Edit::default()
            },
        )
        .unwrap();
        s.apply(&Action::TimelapseClose).unwrap();
        assert_eq!(project::load_all(&own)[0].fps, 12);
        assert!(s.timelapse.editor.is_none());
        // Open it again by name.
        let name = s.timelapse.projects[0].name.clone();
        s.apply(&Action::TimelapseOpen { project: name }).unwrap();
        assert_eq!(s.timelapse.editor.as_ref().unwrap().project.fps, 12);
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn projects_are_renamed_duplicated_deleted_and_brought_back() {
        let (mut s, own) = app("ops");
        open(&mut s);
        s.apply(&Action::TimelapseClose).unwrap();
        let id = s.timelapse.projects[0].id.clone();
        let op = |op: &str, name: Option<&str>| Action::TimelapseProject {
            op: op.into(),
            project: id.clone(),
            name: name.map(str::to_owned),
        };
        s.apply(&op("rename", Some("My run"))).unwrap();
        assert_eq!(s.timelapse.projects[0].name, "My run");
        assert!(s.apply(&op("rename", Some("  "))).is_err());
        s.apply(&op("duplicate", None)).unwrap();
        assert_eq!(s.timelapse.projects.len(), 2);
        assert_eq!(s.timelapse.projects[0].name, "My run (copy)");
        s.apply(&op("delete", None)).unwrap();
        assert_eq!(s.timelapse.projects.len(), 1);
        assert_eq!(project::load_all(&own).len(), 1);
        s.apply(&op("restore", None)).unwrap();
        assert_eq!(s.timelapse.projects.len(), 2);
        assert_eq!(project::load_all(&own).len(), 2);
        // The pictures themselves were never touched.
        let c = colony_clone(&s, &colony_id(&s)).unwrap();
        assert!(c.folder.join(&c.frames[0].file).exists());
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn the_editor_rename_saves_a_safe_title_and_cancel_discards_the_draft() {
        let (mut s, own) = app("rename-editor");
        open(&mut s);
        let original = s.timelapse.editor.as_ref().unwrap().project.name.clone();
        let project = s.timelapse.editor.as_ref().unwrap().project.id.clone();
        s.apply(&Action::TimelapseClose).unwrap();
        s.apply(&Action::TimelapseProject {
            op: "edit-name".into(),
            project,
            name: None,
        })
        .unwrap();
        assert!(s.timelapse.editor.as_ref().unwrap().rename.is_some());
        s.timelapse.editor.as_mut().unwrap().rename = Some(rune::TextEdit::new("Discard me"));
        s.apply(&Action::TimelapseRenameCancel).unwrap();
        assert_eq!(s.timelapse.editor.as_ref().unwrap().project.name, original);
        assert!(s.timelapse.editor.as_ref().unwrap().rename.is_none());

        s.apply(&Action::TimelapseRenameStart).unwrap();
        s.timelapse.editor.as_mut().unwrap().rename = Some(rune::TextEdit::new("  Valley\nRun  "));
        assert!(s.apply(&Action::TimelapseRenameSave).is_err());
        assert_eq!(s.timelapse.editor.as_ref().unwrap().project.name, original);

        s.timelapse.editor.as_mut().unwrap().rename = Some(rune::TextEdit::new("  Valley Run  "));
        s.apply(&Action::TimelapseRenameSave).unwrap();
        assert_eq!(
            s.timelapse.editor.as_ref().unwrap().project.name,
            "Valley Run"
        );
        assert!(s.timelapse.editor.as_ref().unwrap().rename.is_none());
        assert_eq!(s.timelapse.projects[0].name, "Valley Run");
        assert_eq!(project::load_all(&own)[0].name, "Valley Run");
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn a_picture_that_vanished_is_counted_and_skipped() {
        let (mut s, own) = app("gone");
        let c = colony_clone(&s, &colony_id(&s)).unwrap();
        std::fs::remove_file(c.folder.join(&c.frames[1].file)).unwrap();
        open(&mut s);
        let ed = s.timelapse.editor.as_ref().unwrap();
        assert!(ed.gone.contains(&c.frames[1].file));
        assert_eq!(ed.sel.missing, 1);
        assert!(!ed.sel.play.contains(&1));
        let _ = std::fs::remove_dir_all(own);
    }

    #[test]
    fn the_preview_cache_is_built_once_per_picture() {
        let (mut s, own) = app("once");
        open(&mut s);
        let id = colony_id(&s);
        let dir = cache::root(&own).join(&id);
        let stamps = |dir: &std::path::Path| {
            let mut all: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .map(|e| (e.file_name(), e.metadata().unwrap().modified().unwrap()))
                .collect();
            all.sort();
            all
        };
        let before = stamps(&dir);
        let c = colony_clone(&s, &id).unwrap();
        assert_eq!(
            before.len(),
            c.frames.iter().filter(|f| !f.reloaded).count()
        );
        // Asked to prepare again, every file is already there and none is written again.
        s.apply(&Action::TimelapsePrepare).unwrap();
        assert_eq!(stamps(&dir), before);
        let _ = std::fs::remove_dir_all(own);
    }
}
