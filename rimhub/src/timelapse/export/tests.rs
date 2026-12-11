use super::*;
use crate::layout::Screen;
use crate::timelapse::editor::Edit;
use crate::timelapse::ffmpeg::Status;
use crate::timelapse::project::{Fit, Overlay, View};

#[derive(Default)]
struct Log {
    /// Red of the top-left pixel, and how long it was shown.
    pushes: Vec<(u8, u32)>,
    opened: Vec<Make>,
    finished: bool,
    aborted: bool,
}

struct Test {
    log: Arc<Mutex<Log>>,
    on_push: Option<Arc<dyn Fn(usize) + Send + Sync>>,
}

impl Test {
    fn new() -> (Test, Arc<Mutex<Log>>) {
        let log = Arc::new(Mutex::new(Log::default()));
        (
            Test {
                log: log.clone(),
                on_push: None,
            },
            log,
        )
    }
}

struct TestSink {
    log: Arc<Mutex<Log>>,
    partial: PathBuf,
    on_push: Option<Arc<dyn Fn(usize) + Send + Sync>>,
}

impl Encoder for Test {
    fn check(&self, _: Format) -> Result<(), String> {
        Ok(())
    }

    fn open(&self, make: Make, partial: &Path) -> Result<Box<dyn Sink>, String> {
        std::fs::write(partial, b"partial").map_err(|e| e.to_string())?;
        self.log.lock().unwrap().opened.push(make);
        Ok(Box::new(TestSink {
            log: self.log.clone(),
            partial: partial.to_path_buf(),
            on_push: self.on_push.clone(),
        }))
    }
}

impl Sink for TestSink {
    fn push(&mut self, frame: &RgbImage, repeat: u32) -> Result<(), String> {
        let n = {
            let mut log = self.log.lock().unwrap();
            log.pushes.push((frame.get_pixel(0, 0)[0], repeat));
            log.pushes.len()
        };
        if let Some(f) = &self.on_push {
            f(n);
        }
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        let mut log = self.log.lock().unwrap();
        log.finished = true;
        let body: Vec<u8> = log
            .pushes
            .iter()
            .flat_map(|(r, n)| [*r, *n as u8])
            .collect();
        std::fs::write(&self.partial, body).map_err(|e| e.to_string())
    }

    fn abort(self: Box<Self>) {
        self.log.lock().unwrap().aborted = true;
    }
}

fn folder(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("rimhub-export-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// `n` made-up pictures of solid colour, the red of the i-th being `i * 10`.
fn made_up_plan(own: &Path, n: usize, format: Format) -> Plan {
    let pictures = own.join("pictures");
    std::fs::create_dir_all(&pictures).unwrap();
    let frames = (0..n)
        .map(|i| {
            let path = pictures.join(format!("{i}.png"));
            RgbImage::from_pixel(8, 8, image::Rgb([(i * 10) as u8, 40, 40]))
                .save(&path)
                .unwrap();
            playback::Frame {
                path,
                date: None,
                pop: 1.0,
            }
        })
        .collect();
    Plan {
        spec: Spec {
            frames,
            fit: Fit::Cover,
            view: View::default(),
            overlay: Overlay {
                date: false,
                name: false,
                ..Overlay::default()
            },
            first: None,
            name: "Made Up".into(),
            out: (16, 16),
        },
        format,
        fps: 10,
        hold: 20,
        project: "Made up".into(),
        colony: "Made Up".into(),
        years: (Some(5500), Some(5501)),
        source_pixels: 64,
    }
}

fn request(own: &Path, plan: Plan) -> Request {
    Request {
        dir: videos_dir(own),
        plan,
        own: own.to_path_buf(),
        chosen: None,
    }
}

fn go(req: &Request, enc: &dyn Encoder) -> Outcome {
    render(req, enc, &|_| None, &Progress::default(), &|| {})
}

#[test]
fn pictures_come_out_in_order_and_the_last_is_held() {
    let own = folder("order");
    let (enc, log) = Test::new();
    let out = go(&request(&own, made_up_plan(&own, 12, Format::Mp4)), &enc);
    let Outcome::Made { made, skipped } = out else {
        panic!("{out:?}")
    };
    assert_eq!(skipped, 0);
    let log = log.lock().unwrap();
    let reds: Vec<u8> = log.pushes.iter().map(|p| p.0).collect();
    assert_eq!(reds, (0..12).map(|i| i * 10).collect::<Vec<u8>>());
    let shown: Vec<u32> = log.pushes.iter().map(|p| p.1).collect();
    assert_eq!(shown[..11], [1; 11]);
    // Two seconds at 10 fps, and its own turn.
    assert_eq!(shown[11], 21);
    assert!(log.finished && !log.aborted);
    assert_eq!(log.opened[0].out, (16, 16));
    assert_eq!(
        made.path,
        videos_dir(&own).join("Made up 5500\u{2013}5501.mp4")
    );
    assert_eq!(made.bytes, std::fs::metadata(&made.path).unwrap().len());
    // Only the finished video is there: no partial, no placeholder.
    assert_eq!(files_in(&videos_dir(&own)).len(), 1);
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn made_json_records_each_video_with_its_hash() {
    let own = folder("record");
    let (enc, _) = Test::new();
    let out = go(&request(&own, made_up_plan(&own, 3, Format::Mp4)), &enc);
    let Outcome::Made { made, .. } = out else {
        panic!("{out:?}")
    };
    let all: Vec<Made> =
        serde_json::from_str(&std::fs::read_to_string(made_file(&own)).unwrap()).unwrap();
    assert_eq!(all, vec![made.clone()]);
    assert_eq!(hash_file(&made.path).unwrap().0, made.sha);
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn cancelling_leaves_no_file_at_all() {
    let own = folder("cancel");
    let (mut enc, log) = Test::new();
    let progress = Arc::new(Progress::default());
    let stop = progress.clone();
    enc.on_push = Some(Arc::new(move |n| {
        if n == 2 {
            stop.cancel();
        }
    }));
    let req = request(&own, made_up_plan(&own, 40, Format::Mp4));
    let out = render(&req, &enc, &|_| None, &progress, &|| {});
    assert_eq!(out, Outcome::Stopped);
    assert!(log.lock().unwrap().aborted);
    assert!(files_in(&videos_dir(&own)).is_empty());
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn a_name_in_use_is_never_overwritten() {
    let own = folder("names");
    let dir = videos_dir(&own);
    std::fs::create_dir_all(&dir).unwrap();
    let mine = dir.join("Made up 5500\u{2013}5501.mp4");
    std::fs::write(&mine, b"mine").unwrap();
    let (enc, _) = Test::new();
    let req = request(&own, made_up_plan(&own, 3, Format::Mp4));
    let Outcome::Made { made, .. } = go(&req, &enc) else {
        panic!()
    };
    assert!(made.path.to_string_lossy().ends_with("5501 (2).mp4"));
    let Outcome::Made { made: third, .. } = go(&req, &enc) else {
        panic!()
    };
    assert!(third.path.to_string_lossy().ends_with("5501 (3).mp4"));
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn it_writes_only_to_its_own_folder_or_the_chosen_one() {
    let own = folder("place");
    let elsewhere = folder("place-else");
    let (enc, log) = Test::new();
    let mut req = request(&own, made_up_plan(&own, 3, Format::Mp4));
    req.dir = elsewhere.clone();
    let Outcome::Failed(why) = go(&req, &enc) else {
        panic!()
    };
    assert!(why.contains("only"), "{why}");
    assert!(files_in(&elsewhere).is_empty() && log.lock().unwrap().opened.is_empty());
    // The chosen folder is fine, once chosen.
    req.chosen = Some(elsewhere.clone());
    assert!(matches!(go(&req, &enc), Outcome::Made { .. }));
    assert_eq!(files_in(&elsewhere).len(), 1);
    // A parent or a sibling of the chosen folder is not.
    assert!(place(&own, Some(&elsewhere), &elsewhere.join("sub")).is_err());
    assert!(place(&own, Some(&elsewhere), elsewhere.parent().unwrap()).is_err());
    let _ = std::fs::remove_dir_all(own);
    let _ = std::fs::remove_dir_all(elsewhere);
}

#[test]
fn too_little_room_refuses_before_anything_is_written() {
    let own = folder("room");
    let (enc, log) = Test::new();
    let req = request(&own, made_up_plan(&own, 3, Format::Mp4));
    let out = render(&req, &enc, &|_| Some(10), &Progress::default(), &|| {});
    let Outcome::Failed(why) = out else { panic!() };
    assert!(why.contains("room"), "{why}");
    assert!(log.lock().unwrap().opened.is_empty());
    assert!(files_in(&videos_dir(&own)).is_empty());
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn big_pictures_are_made_one_at_a_time() {
    assert_eq!(workers_for(8000 * 8000, 16), 1);
    assert_eq!(workers_for(1920 * 1080, 16), 4);
    assert_eq!(workers_for(3840 * 2160, 16), 4);
    assert_eq!(workers_for(64, 3), 2);
    assert_eq!(workers_for(64, 1), 1);
    assert_eq!(workers_for(0, 8), 4);
}

#[test]
fn a_picture_that_cant_be_read_is_skipped_and_counted() {
    let own = folder("skip");
    let mut plan = made_up_plan(&own, 5, Format::Mp4);
    std::fs::write(&plan.spec.frames[2].path, b"not a picture").unwrap();
    let (enc, log) = Test::new();
    let Outcome::Made { skipped, .. } = go(&request(&own, plan.clone()), &enc) else {
        panic!()
    };
    assert_eq!(skipped, 1);
    assert_eq!(log.lock().unwrap().pushes.len(), 4);
    for f in &plan.spec.frames {
        std::fs::write(&f.path, b"nope").unwrap();
    }
    plan.hold = 0;
    let Outcome::Failed(_) = go(&request(&own, plan), &enc) else {
        panic!()
    };
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn stale_partials_of_ours_are_cleared_and_nothing_else() {
    let dir = folder("stale");
    for name in [
        "A 5500.rimhub-partial.mp4",
        "B.rimhub-partial.gif",
        "mine.mp4",
        "other.partial.mp4",
        "notes.rimhub-partial.txt",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    clear_stale(&dir);
    assert_eq!(
        files_in(&dir),
        ["mine.mp4", "notes.rimhub-partial.txt", "other.partial.mp4"]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn file_names_hold_only_what_a_file_name_can() {
    let own = folder("stem");
    let mut plan = made_up_plan(&own, 1, Format::Mp4);
    plan.project = "  A/B:C*D?.. ".into();
    assert_eq!(file_stem(&plan), "A B C D 5500\u{2013}5501");
    plan.years = (Some(5500), Some(5500));
    plan.project = String::new();
    assert_eq!(file_stem(&plan), "Timelapse 5500");
    plan.years = (None, None);
    assert_eq!(file_stem(&plan), "Timelapse");
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn the_built_in_encoder_makes_a_gif_without_ffmpeg() {
    let own = folder("gif");
    let native = Native { ffmpeg: None };
    assert!(native.check(Format::Mp4).is_err() && native.check(Format::Webm).is_err());
    let out = go(&request(&own, made_up_plan(&own, 5, Format::Gif)), &native);
    let Outcome::Made { made, .. } = out else {
        panic!("{out:?}")
    };
    let bytes = std::fs::read(&made.path).unwrap();
    assert_eq!(&bytes[..6], b"GIF89a");
    assert_eq!(&bytes[6..10], [16, 0, 16, 0]);
    let _ = std::fs::remove_dir_all(own);
}

fn app(name: &str) -> (App, PathBuf, Arc<Mutex<Log>>) {
    let mut s = App::demo();
    let own = folder(name);
    s.mod_settings.own = Some(own.clone());
    s.timelapse.found = Some(crate::timelapse::frames::made_up());
    s.show(Screen::Timelapse);
    editor::made_up_pictures(&mut s, 18);
    let (enc, log) = Test::new();
    s.timelapse.export.encoder = Some(Arc::new(enc));
    s.timelapse.export.space = |_| None;
    let id = s.timelapse.found.as_ref().unwrap().colonies[0].id.clone();
    s.apply(&Action::TimelapseNew { colony: id }).unwrap();
    (s, own, log)
}

fn edit(s: &mut App, edit: Edit) {
    s.apply(&Action::TimelapseEdit { edit }).unwrap();
}

#[test]
fn every_nth_left_out_and_hold_shape_the_video() {
    let (mut s, own, log) = app("shape");
    edit(
        &mut s,
        Edit {
            nth: Some(2),
            fps: Some(12),
            hold: Some(3),
            ..Edit::default()
        },
    );
    let wanted = s.timelapse.editor.as_ref().unwrap().sel.play.len();
    let first_file = {
        let ed = s.timelapse.editor.as_ref().unwrap();
        let colony = &s.timelapse.found.as_ref().unwrap().colonies[0];
        colony.frames[ed.sel.play[0]].file.clone()
    };
    s.apply(&Action::TimelapseExport).unwrap();
    {
        let log = log.lock().unwrap();
        assert_eq!(log.pushes.len(), wanted);
        // The held end: 3 s at 12 fps, and its own turn.
        assert_eq!(log.pushes.last().unwrap().1, 37);
        let before: u32 = log.pushes[..wanted - 1].iter().map(|p| p.1).sum();
        assert_eq!(before as usize, wanted - 1);
    }
    assert!(matches!(s.timelapse.export.done, Some(Done::Made { .. })));
    // Leaving a picture out makes the next video one shorter.
    s.apply(&Action::TimelapseLeaveOut {
        frame: first_file,
        out: true,
    })
    .unwrap();
    log.lock().unwrap().pushes.clear();
    s.apply(&Action::TimelapseExport).unwrap();
    assert_eq!(log.lock().unwrap().pushes.len(), wanted - 1);
    assert_eq!(files_in(&videos_dir(&own)).len(), 2);
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn the_plan_uses_the_projects_size_fit_and_view() {
    let (mut s, own, _) = app("plan");
    edit(
        &mut s,
        Edit {
            size: Some(project::Size::P720),
            zoom: Some(2.0),
            ..Edit::default()
        },
    );
    let ed = s.timelapse.editor.as_ref().unwrap();
    let colony = &s.timelapse.found.as_ref().unwrap().colonies[0];
    let plan = plan(ed, colony);
    assert_eq!(plan.spec.out, (1280, 720));
    assert_eq!(plan.spec.view.zoom, 2.0);
    assert_eq!(plan.spec.frames.len(), ed.sel.play.len());
    assert!(plan.spec.frames[0].path.starts_with(&colony.folder));
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn gifs_are_held_to_720p_and_600_pictures() {
    let (mut s, own, _) = app("caps");
    edit(
        &mut s,
        Edit {
            format: Some(Format::Gif),
            size: Some(project::Size::P2160),
            ..Edit::default()
        },
    );
    let colony = s.timelapse.found.as_ref().unwrap().colonies[0].clone();
    let ed = s.timelapse.editor.as_mut().unwrap();
    let n = colony.frames.len();
    ed.sel.play = (0..1500).map(|i| i % n).collect();
    let p = plan(ed, &colony);
    assert_eq!(p.spec.out, (1280, 720));
    assert_eq!(p.spec.frames.len(), GIF_MOST_FRAMES);
    // MP4 keeps them all, at the size asked.
    ed.project.format = Format::Mp4;
    let p = plan(ed, &colony);
    assert_eq!(p.spec.frames.len(), 1500);
    assert_eq!(p.spec.out, (3840, 2160));
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn without_ffmpeg_mp4_is_refused_in_words_and_gif_goes_ahead() {
    let (mut s, own, _) = app("noff");
    s.timelapse.export.encoder = None;
    let said = s.apply(&Action::TimelapseExport).unwrap_err();
    assert!(said.contains("FFmpeg"), "{said}");
    assert!(!running(&s) && !videos_dir(&own).exists());
    edit(
        &mut s,
        Edit {
            format: Some(Format::Gif),
            size: Some(project::Size::P480),
            ..Edit::default()
        },
    );
    s.apply(&Action::TimelapseExport).unwrap();
    let Some(Done::Made { made, .. }) = s.timelapse.export.done.clone() else {
        panic!("{:?}", s.timelapse.export.done)
    };
    assert!(made.path.to_string_lossy().ends_with(".gif"));
    assert_eq!(&std::fs::read(&made.path).unwrap()[..6], b"GIF89a");
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn the_folder_is_chosen_checked_and_remembered() {
    let (mut s, own, _) = app("choose");
    let chosen = folder("chosen-videos");
    assert!(
        s.apply(&Action::TimelapseOut {
            path: Some("videos".into())
        })
        .is_err()
    );
    assert!(
        s.apply(&Action::TimelapseOut {
            path: Some(chosen.join("nope").display().to_string())
        })
        .is_err()
    );
    s.apply(&Action::TimelapseOut {
        path: Some(chosen.display().to_string()),
    })
    .unwrap();
    assert_eq!(super::folder(&s), chosen);
    s.apply(&Action::TimelapseExport).unwrap();
    assert_eq!(files_in(&chosen).len(), 1);
    assert!(!videos_dir(&own).exists());
    s.apply(&Action::TimelapseOut { path: None }).unwrap();
    assert_eq!(super::folder(&s), videos_dir(&own));
    let _ = std::fs::remove_dir_all(own);
    let _ = std::fs::remove_dir_all(chosen);
}

fn journal_entry(s: &App) -> Entry {
    s.history
        .kept
        .journal
        .iter()
        .rev()
        .find(|e| e.kind == JOURNAL)
        .unwrap()
        .clone()
}

#[test]
fn the_journal_takes_a_video_back_only_while_its_hash_matches() {
    let (mut s, own, _) = app("takeback");
    s.apply(&Action::TimelapseExport).unwrap();
    let Some(Done::Made { made, .. }) = s.timelapse.export.done.clone() else {
        panic!()
    };
    let entry = journal_entry(&s);
    assert!(entry.what.contains("Greenhaven"));
    assert!(s.history.takes_back(&entry));
    // Unchanged: deleted, and the entry is marked.
    s.apply(&Action::HistoryTakeBack { id: entry.id }).unwrap();
    assert!(!made.path.exists());
    assert!(s.history.entry(entry.id).unwrap().taken_back);
    // A second video, which the player then edited: kept.
    s.apply(&Action::TimelapseExport).unwrap();
    let Some(Done::Made { made, .. }) = s.timelapse.export.done.clone() else {
        panic!()
    };
    let entry = journal_entry(&s);
    std::fs::write(&made.path, b"edited by the player").unwrap();
    let said = s
        .apply(&Action::HistoryTakeBack { id: entry.id })
        .unwrap_err();
    assert!(said.contains("changed"), "{said}");
    assert!(made.path.exists());
    assert!(!s.history.entry(entry.id).unwrap().taken_back);
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn deleting_checks_the_hash_and_forgives_a_missing_file() {
    let dir = folder("delete");
    let path = dir.join("a.mp4");
    std::fs::write(&path, b"video").unwrap();
    let sha = crate::mod_settings::write::sha256(b"video");
    assert!(delete_if_unchanged(&path, &"0".repeat(64)).is_err());
    assert!(path.exists());
    assert!(delete_if_unchanged(&path, &sha).is_ok());
    assert!(!path.exists());
    assert!(
        delete_if_unchanged(&path, &sha)
            .unwrap()
            .contains("already gone")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stopping_through_the_action_needs_a_run() {
    let (mut s, own, _) = app("nostop");
    assert!(s.apply(&Action::TimelapseExportCancel).is_err());
    assert!(s.apply(&Action::TimelapseMadeOpen).is_err());
    made_up_running(&mut s, 3, 10);
    assert!(running(&s));
    s.apply(&Action::TimelapseExportCancel).unwrap();
    assert!(
        s.timelapse
            .export
            .running
            .as_ref()
            .unwrap()
            .progress
            .stopped()
    );
    assert!(s.apply(&Action::TimelapseFfmpegRemove).is_err());
    let _ = std::fs::remove_dir_all(own);
}

#[test]
#[ignore = "needs a real FFmpeg with libx264 on this machine"]
fn a_real_ffmpeg_makes_a_playable_mp4() {
    let own = folder("real");
    let Status::Found(found) = ffmpeg::detect(&ffmpeg::Real, &own, None) else {
        println!("no FFmpeg here; nothing to check");
        return;
    };
    if !found.h264 {
        println!("this FFmpeg has no libx264; nothing to check");
        return;
    }
    let native = Native {
        ffmpeg: Some(found),
    };
    let out = go(&request(&own, made_up_plan(&own, 12, Format::Mp4)), &native);
    let Outcome::Made { made, .. } = out else {
        panic!("{out:?}")
    };
    let bytes = std::fs::read(&made.path).unwrap();
    // An MP4 starts with a box whose type is `ftyp`.
    assert_eq!(&bytes[4..8], b"ftyp");
    assert!(made.bytes > 500);
    assert_eq!(files_in(&videos_dir(&own)).len(), 1);
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn no_file_of_the_final_name_exists_until_the_video_is_whole() {
    let own = folder("late");
    let (mut enc, _) = Test::new();
    let dir = videos_dir(&own);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (watch, now) = (dir.clone(), seen.clone());
    enc.on_push = Some(Arc::new(move |_| {
        now.lock().unwrap().push(files_in(&watch));
    }));
    let out = go(&request(&own, made_up_plan(&own, 4, Format::Mp4)), &enc);
    assert!(matches!(out, Outcome::Made { .. }));
    for names in seen.lock().unwrap().iter() {
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].contains(".rimhub-partial."), "{names:?}");
    }
    let _ = std::fs::remove_dir_all(own);
}

/// A sink whose `push` blocks (a full pipe) until it is interrupted from outside.
struct Stuck {
    open: Arc<AtomicBool>,
}

impl Sink for Stuck {
    fn push(&mut self, _: &RgbImage, _: u32) -> Result<(), String> {
        let start = Instant::now();
        while self.open.load(Ordering::Relaxed) {
            if start.elapsed() > Duration::from_secs(20) {
                return Err("never interrupted".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("pipe closed".into())
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        Ok(())
    }

    fn abort(self: Box<Self>) {}

    fn interrupt(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        let open = self.open.clone();
        Some(Arc::new(move || open.store(false, Ordering::Relaxed)))
    }
}

struct StuckEncoder;

impl Encoder for StuckEncoder {
    fn check(&self, _: Format) -> Result<(), String> {
        Ok(())
    }

    fn open(&self, _: Make, partial: &Path) -> Result<Box<dyn Sink>, String> {
        std::fs::write(partial, b"x").map_err(|e| e.to_string())?;
        Ok(Box::new(Stuck {
            open: Arc::new(AtomicBool::new(true)),
        }))
    }
}

#[test]
fn cancelling_frees_a_push_that_is_blocked_on_the_pipe() {
    let own = folder("stuck");
    let progress = Arc::new(Progress::default());
    let stop = progress.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        stop.cancel();
    });
    let started = Instant::now();
    let req = request(&own, made_up_plan(&own, 6, Format::Mp4));
    let out = render(&req, &StuckEncoder, &|_| None, &progress, &|| {});
    canceller.join().unwrap();
    assert_eq!(out, Outcome::Stopped);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(files_in(&videos_dir(&own)).is_empty());
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn a_write_error_is_kept_for_the_gif_to_report() {
    let dir = folder("capture");
    let path = dir.join("a.bin");
    std::fs::write(&path, b"x").unwrap();
    // A file opened for reading refuses writes.
    let failed = Arc::new(Mutex::new(None));
    let mut capture = Capture {
        file: std::fs::File::open(&path).unwrap(),
        failed: failed.clone(),
    };
    assert!(capture.write_all(b"data").is_err());
    assert!(failed.lock().unwrap().is_some());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_unknown_amount_of_room_goes_ahead_with_a_warning() {
    let (mut s, own, _) = app("unknown");
    s.apply(&Action::TimelapseExport).unwrap();
    assert!(matches!(s.timelapse.export.done, Some(Done::Made { .. })));
    assert!(s.timelapse.export.warning.is_some());
    s.timelapse.export.space = |_| Some(u64::MAX);
    s.apply(&Action::TimelapseExport).unwrap();
    assert!(s.timelapse.export.warning.is_none());
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn the_last_videos_are_read_back_after_a_restart() {
    let (mut s, own, _) = app("restart");
    s.apply(&Action::TimelapseExport).unwrap();
    let Some(Done::Made { made, .. }) = s.timelapse.export.done.clone() else {
        panic!()
    };
    let mut fresh = App::demo();
    fresh.mod_settings.own = Some(own.clone());
    assert!(fresh.timelapse.export.done.is_none());
    wanted(&mut fresh);
    let Some(Done::Made { made: again, .. }) = fresh.timelapse.export.done.clone() else {
        panic!()
    };
    assert_eq!(again, made);
    // A video the player deleted is not offered.
    std::fs::remove_file(&made.path).unwrap();
    assert!(load_made(&own).is_empty());
    let _ = std::fs::remove_dir_all(own);
}

#[test]
fn only_the_latest_fifty_records_are_read_back() {
    let own = folder("fifty");
    let dir = own.join("kept");
    std::fs::create_dir_all(&dir).unwrap();
    let all: Vec<Made> = (0..70)
        .map(|i| {
            let path = dir.join(format!("{i}.mp4"));
            std::fs::write(&path, b"x").unwrap();
            Made {
                path,
                sha: String::new(),
                bytes: 1,
                at: i,
                project: "p".into(),
            }
        })
        .collect();
    std::fs::create_dir_all(made_file(&own).parent().unwrap()).unwrap();
    std::fs::write(made_file(&own), serde_json::to_string(&all).unwrap()).unwrap();
    let read = load_made(&own);
    assert_eq!(read.len(), SHOWN_MADE);
    assert_eq!(read[0].at, 20);
    let _ = std::fs::remove_dir_all(own);
}
