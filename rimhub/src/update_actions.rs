//! User actions, the check timer, and results from the updater's worker threads.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use rune::Tx;
use semver::Version;

use crate::app::{Action, App};
use crate::language::tr;
use crate::tr;
use crate::update::{GitHubReleases, Release, UpdateSource, should_offer};

const STARTUP_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    Launching,
    Started,
}

fn interval(app: &App) -> Duration {
    Duration::from_secs(u64::from(app.settings.prefs.update_hours.max(1)) * 60 * 60)
}

enum Done {
    /// What was found, whether the player asked, and whether pre-releases were looked for.
    Checked(Result<Option<Release>, String>, bool, bool),
    Downloaded(Result<Vec<u8>, String>),
    Launched(Result<(), String>),
}

#[derive(Default)]
pub struct Updates {
    source: Option<Arc<dyn UpdateSource>>,
    next_check: Option<Instant>,
    work: Option<Receiver<Done>>,
    pub phase: Phase,
    pub status: String,
    pub available: Option<Release>,
    dismissed: Option<Version>,
}

impl Updates {
    pub fn supported(&self) -> bool {
        self.source.is_some()
    }

    pub fn closing(&self) -> bool {
        matches!(self.phase, Phase::Launching | Phase::Started)
    }

    pub fn notice(&self) -> Option<&Release> {
        let release = self.available.as_ref()?;
        (self.dismissed.as_ref() != Some(&release.version)).then_some(release)
    }
}

pub fn attach(app: &mut App) {
    match GitHubReleases::new() {
        Ok(source) => {
            app.updates.source = Some(Arc::new(source));
            if app.settings.prefs.check_updates {
                app.updates.next_check = Some(Instant::now() + STARTUP_DELAY);
            }
        }
        Err(why) => app.updates.status = why,
    }
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::UpdateAuto { on } => {
            if *on && !app.updates.supported() {
                return Err(tr("Update checks are unavailable in this session").into());
            }
            if app.settings.prefs.check_updates != *on {
                app.settings.prefs.check_updates = *on;
                app.settings.changed();
                app.updates.next_check = on.then(|| Instant::now() + STARTUP_DELAY);
            }
            Ok(if *on {
                tr("Automatic update checks enabled").into()
            } else {
                tr("Automatic update checks disabled").into()
            })
        }
        Action::UpdateChannel { beta } => {
            if app.settings.prefs.update_beta != *beta {
                app.settings.prefs.update_beta = *beta;
                app.settings.changed();
                // What the other channel offered no longer stands.
                app.updates.available = None;
                app.updates.status.clear();
                if app.settings.prefs.check_updates && app.updates.supported() {
                    app.updates.next_check = Some(Instant::now());
                }
            }
            Ok(tr!(
                "{}: {}",
                tr("Versions to look for"),
                tr(if *beta { "Beta" } else { "Stable" })
            ))
        }
        Action::UpdateEvery { hours } => {
            if !crate::prefs::UPDATE_HOURS.contains(hours) {
                return Err(tr("Update checks run every 1, 6, 24 or 168 hours").into());
            }
            app.settings.prefs.update_hours = *hours;
            app.settings.changed();
            if app.settings.prefs.check_updates && app.updates.next_check.is_some() {
                app.updates.next_check = Some(Instant::now() + interval(app));
            }
            Ok(tr!("RimHub looks for its updates every {} hours", hours))
        }
        Action::UpdateCheck => {
            check(app, true, Instant::now())?;
            Ok(tr("Checking for updates…").into())
        }
        Action::UpdateInstall => {
            let release = app
                .updates
                .available
                .clone()
                .ok_or(tr("No update is available"))?;
            ready_to_install(app)?;
            start(app, Phase::Downloading, move |source| {
                Done::Downloaded(source.download(&release))
            })?;
            Ok(tr("Downloading the update…").into())
        }
        Action::UpdateDismiss => {
            let release = app
                .updates
                .notice()
                .ok_or(tr("No update notice is showing"))?;
            app.updates.dismissed = Some(release.version.clone());
            Ok(tr("Update notice dismissed").into())
        }
        _ => unreachable!("only update actions reach the updater"),
    }
}

fn ready_to_install(app: &App) -> Result<(), String> {
    if app.is_saving() || app.game.is_some() && app.mods.changes() > 0 {
        Err(tr("Save or revert your load order changes before installing the update").into())
    } else {
        Ok(())
    }
}

fn start(
    app: &mut App,
    phase: Phase,
    work: impl FnOnce(&dyn UpdateSource) -> Done + Send + 'static,
) -> Result<(), String> {
    let updates = &mut app.updates;
    if updates.phase != Phase::Idle {
        return Err(tr("An update is already in progress").into());
    }
    let source = updates
        .source
        .clone()
        .ok_or(tr("Update checks are unavailable in this session"))?;
    let (send, receive) = channel();
    let waker = app.waker.clone();
    let locale = crate::language::current_locale();
    std::thread::Builder::new()
        .name("rimhub-update".into())
        .spawn(move || {
            crate::language::install(Some(locale));
            let result = work(source.as_ref());
            let _ = send.send(result);
            if let Some(waker) = waker {
                waker();
            }
        })
        .map_err(|why| tr!("Couldn't start update work: {}", why))?;
    updates.phase = phase;
    updates.work = Some(receive);
    Ok(())
}

fn check(app: &mut App, manual: bool, now: Instant) -> Result<(), String> {
    let beta = app.settings.prefs.update_beta;
    let started = start(app, Phase::Checking, move |source| {
        let found = match beta {
            true => source.latest_beta(),
            false => source.latest(),
        };
        Done::Checked(found, manual, beta)
    });
    if app.settings.prefs.check_updates && (!manual || started.is_ok()) {
        app.updates.next_check = Some(now + interval(app));
    }
    started
}

pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if let Some(work) = &app.updates.work {
        let result = work.try_recv();
        if !matches!(result, Err(TryRecvError::Empty)) {
            app.updates.work = None;
            app.updates.phase = Phase::Idle;
            changed = true;
            match result {
                Ok(Done::Checked(result, manual, beta)) => {
                    // The channel changed while it looked: that answer is for the other one.
                    if beta == app.settings.prefs.update_beta {
                        finish_check(app, result, manual);
                    }
                }
                Ok(Done::Downloaded(result)) => {
                    let launch = result.and_then(|bytes| {
                        // A player can change their load order while the download runs.
                        ready_to_install(app)?;
                        start(app, Phase::Launching, move |source| {
                            Done::Launched(source.install(bytes))
                        })
                    });
                    if let Err(why) = launch {
                        app.updates.status = why.clone();
                        app.notice = why;
                    }
                }
                Ok(Done::Launched(Ok(()))) => app.updates.phase = Phase::Started,
                Ok(Done::Launched(Err(why))) => {
                    app.updates.status = why.clone();
                    app.notice = why;
                }
                Err(_) => app.updates.status = tr("Update work stopped unexpectedly").into(),
            }
        }
    }
    let now = Instant::now();
    if app.updates.phase == Phase::Idle && app.updates.next_check.is_some_and(|at| now >= at) {
        changed |= check(app, false, now).is_ok();
    }
    changed
}

fn finish_check(app: &mut App, result: Result<Option<Release>, String>, manual: bool) {
    if !manual && !app.settings.prefs.check_updates {
        return;
    }
    let beta = app.settings.prefs.update_beta;
    let updates = &mut app.updates;
    match result {
        Ok(release) => {
            updates.available = release.filter(|r| should_offer(&r.version, beta));
            updates.status = if updates.available.is_some() {
                if manual {
                    updates.dismissed = None;
                }
                String::new()
            } else {
                tr("You're up to date").into()
            };
        }
        Err(why) if manual => updates.status = why,
        Err(_) => {}
    }
    if manual {
        app.notice = if updates.available.is_some() && updates.status.is_empty() {
            tr("Update available").into()
        } else {
            updates.status.clone()
        };
    }
}

pub fn window_effects(app: &App, tx: &mut Tx) -> bool {
    if app.updates.phase == Phase::Started {
        tx.quit();
        return true;
    }
    if let Some(at) = app
        .updates
        .next_check
        .filter(|_| app.updates.phase == Phase::Idle)
    {
        tx.wake_after(at.saturating_duration_since(Instant::now()));
    }
    false
}

struct Demo;

impl UpdateSource for Demo {
    fn latest(&self) -> Result<Option<Release>, String> {
        Ok(Some(Release::demo()))
    }

    fn download(&self, _: &Release) -> Result<Vec<u8>, String> {
        Err(tr("The demo has no installer").into())
    }

    fn install(&self, _: Vec<u8>) -> Result<(), String> {
        Err("The demo has no installer".into())
    }
}

pub fn demo(app: &mut App) {
    app.updates = Updates {
        source: Some(Arc::new(Demo)),
        ..Updates::default()
    };
    // Scene setup has to finish before the first frame, regardless of worker scheduling.
    finish_check(app, Demo.latest(), true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Fake {
        checks: AtomicUsize,
        downloads: AtomicUsize,
        installs: AtomicUsize,
        reject_download: bool,
    }

    impl UpdateSource for Fake {
        fn latest(&self) -> Result<Option<Release>, String> {
            self.checks.fetch_add(1, Ordering::Relaxed);
            Ok(Some(Release::demo()))
        }

        fn download(&self, _: &Release) -> Result<Vec<u8>, String> {
            self.downloads.fetch_add(1, Ordering::Relaxed);
            if self.reject_download {
                return Err(tr("The signature is invalid").into());
            }
            Ok(vec![42])
        }

        fn install(&self, bytes: Vec<u8>) -> Result<(), String> {
            assert_eq!(bytes, [42]);
            self.installs.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    fn settle(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.updates.work.is_some() {
            assert!(Instant::now() < deadline, "update worker did not finish");
            app.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn opt_out_skips_auto_checks_and_manual_check_restores_the_notice() {
        let mut app = App::demo();
        let fake = Arc::new(Fake::default());
        assert!(!app.settings.prefs.check_updates, "off at first");
        assert!(
            app.apply(&Action::UpdateCheck).is_err(),
            "headless by default"
        );
        app.updates.source = Some(fake.clone());
        app.apply(&Action::UpdateAuto { on: false }).unwrap();
        assert!(app.updates.next_check.is_none());
        app.poll();
        assert_eq!(fake.checks.load(Ordering::Relaxed), 0);

        app.apply(&Action::UpdateAuto { on: true }).unwrap();
        assert!(app.updates.next_check.unwrap() > Instant::now());
        app.updates.next_check = Some(Instant::now());
        app.poll();
        settle(&mut app);
        assert!(app.updates.notice().is_some());
        assert!(app.updates.next_check.unwrap() > Instant::now() + STARTUP_DELAY);
        assert_eq!(fake.checks.load(Ordering::Relaxed), 1);
        assert_eq!(fake.downloads.load(Ordering::Relaxed), 0);

        app.apply(&Action::UpdateDismiss).unwrap();
        assert!(app.updates.notice().is_none());
        app.apply(&Action::UpdateAuto { on: false }).unwrap();
        assert!(app.updates.next_check.is_none());
        app.apply(&Action::UpdateCheck).unwrap();
        settle(&mut app);
        assert!(app.updates.notice().is_some());
        assert_eq!(fake.downloads.load(Ordering::Relaxed), 0);
        app.apply(&Action::UpdateInstall).unwrap();
        assert!(app.apply(&Action::UpdateInstall).is_err());
        settle(&mut app);
        assert_eq!(fake.downloads.load(Ordering::Relaxed), 1);
        assert_eq!(fake.installs.load(Ordering::Relaxed), 1);
        assert!(app.updates.closing());
    }

    #[test]
    fn the_channel_and_the_interval_are_the_players_and_nothing_checks_until_asked() {
        let mut app = App::demo();
        let fake = Arc::new(Fake::default());
        app.updates.source = Some(fake.clone());
        app.apply(&Action::UpdateEvery { hours: 6 }).unwrap();
        assert!(app.apply(&Action::UpdateEvery { hours: 5 }).is_err());
        app.apply(&Action::UpdateChannel { beta: true }).unwrap();
        assert!(app.updates.next_check.is_none(), "checks are off");
        app.apply(&Action::UpdateAuto { on: true }).unwrap();
        app.updates.next_check = Some(Instant::now());
        app.poll();
        settle(&mut app);
        let next = app.updates.next_check.unwrap();
        assert!(next <= Instant::now() + Duration::from_secs(6 * 3600));
        assert!(next > Instant::now() + Duration::from_secs(5 * 3600));
        app.apply(&Action::UpdateChannel { beta: false }).unwrap();
        assert!(app.updates.notice().is_none(), "the beta offer is gone");
    }

    #[test]
    fn a_download_error_never_starts_the_installer() {
        let mut app = App::demo();
        let fake = Arc::new(Fake {
            reject_download: true,
            ..Fake::default()
        });
        app.updates.source = Some(fake.clone());
        app.apply(&Action::UpdateCheck).unwrap();
        settle(&mut app);
        app.apply(&Action::UpdateInstall).unwrap();
        settle(&mut app);
        assert_eq!(app.updates.status, "The signature is invalid");
        assert_eq!(fake.installs.load(Ordering::Relaxed), 0);
    }
}
