//! Copies a Workshop item into the game's local Mods folder on a worker.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use crate::app::{Action, App};
use crate::language::tr;
use crate::tr;

pub type Pending = Receiver<(
    Result<String, String>,
    Option<(rimstack_core::mods::library::Library, u64)>,
)>;

struct Job {
    name: String,
    source: PathBuf,
    workshop: PathBuf,
    id: String,
    game_dir: PathBuf,
    local: PathBuf,
    home: PathBuf,
    paths: rimstack_core::rimworld::paths::Paths,
}

fn job(app: &App, uid: u32) -> Option<Job> {
    let game = app.game.as_ref()?;
    let m = app.mods.get(uid)?;
    let (_, eligible) = game.library.to_copy(&[m.installed?]).pop()?;
    let installed = eligible.ok()?;
    Some(Job {
        name: m.name.clone(),
        source: installed.path.clone(),
        workshop: game.paths.workshop.clone()?,
        id: installed.folder.clone(),
        game_dir: game.paths.game.clone()?,
        local: game.paths.local_mods()?,
        home: game.home.clone(),
        paths: game.paths.clone(),
    })
}

pub fn available(app: &App, uid: u32) -> bool {
    app.local_copy.is_none() && job(app, uid).is_some()
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    let clear_own_confirm = |app: &mut App| {
        if app
            .confirm
            .as_ref()
            .is_some_and(|ask| matches!(ask.go, Action::CopyToLocalConfirm { .. }))
        {
            app.confirm = None;
        }
    };
    let (Action::CopyToLocal { name } | Action::CopyToLocalConfirm { name }) = action else {
        clear_own_confirm(app);
        return Ok(tr("Copy cancelled").into());
    };
    let uid = app
        .find(name)
        .ok_or_else(|| tr!("no mod is named {}", name))?;
    let job = job(app, uid)
        .filter(|_| app.local_copy.is_none())
        .ok_or_else(|| tr("This mod cannot be copied to the game's Mods folder"))?;
    match action {
        Action::CopyToLocal { .. } => {
            app.confirm = Some(crate::confirm::Ask {
                setting: None,
                title: tr!("Copy {} to the game's Mods folder", job.name),
                lines: vec![
                    job.local.display().to_string(),
                    tr("The copy can be removed from Inactive with Move to the Recycle Bin.")
                        .into(),
                ],
                go_label: "Copy",
                danger: false,
                go: Action::CopyToLocalConfirm {
                    name: format!("#{uid}"),
                },
                cancel: Action::CopyToLocalCancel,
                dont_ask: false,
            });
            Ok(tr("Confirm copying to Local").into())
        }
        _ => {
            clear_own_confirm(app);
            let waker = app
                .waker
                .clone()
                .ok_or_else(|| tr("Copying mods is available in the window"))?;
            let locale = crate::language::current_locale();
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("workshop-local-copy".into())
                .spawn(move || {
                    crate::language::install(Some(locale));
                    let result = copy(&job).map(|_| tr!("Copied {} to Local", job.name));
                    let fresh = result
                        .is_ok()
                        .then(|| crate::game::Game::load(job.home, &job.paths).ok())
                        .flatten()
                        .map(|game| (game.library, game.mod_stamp));
                    let _ = tx.send((result, fresh));
                    waker();
                })
                .map_err(|why| tr!("Could not start copying: {}", why))?;
            app.local_copy = Some(rx);
            Ok(tr("Copying Workshop mod…").into())
        }
    }
}

fn copy(job: &Job) -> Result<(), String> {
    use rimstack_core::rimworld::workshop::is_id;
    use rimstack_core::sources::maintenance;

    let checked = |path: &Path| {
        path.canonicalize()
            .map_err(|why| tr!("Could not open {}: {}", path.display(), why))
    };
    if !is_id(&job.id) || !crate::copy_removal::plain_dir(&job.source) {
        return Err(tr("The Workshop folder is no longer available").into());
    }
    if !job.local.exists() && crate::copy_removal::plain_dir(&job.game_dir) {
        std::fs::create_dir_all(&job.local)
            .map_err(|why| tr!("Could not open {}: {}", job.local.display(), why))?;
    }
    if !crate::copy_removal::plain_dir(&job.local) {
        return Err(tr!(
            "Could not open {}: {}",
            job.local.display(),
            "not a folder"
        ));
    }
    let source = checked(&job.source)?;
    let workshop = checked(&job.workshop)?;
    let local = checked(&job.local)?;
    if source.parent() != Some(workshop.as_path())
        || source
            .file_name()
            .is_none_or(|file| file != job.id.as_str())
        || local.starts_with(&workshop)
        || workshop.starts_with(&local)
    {
        return Err(tr("The Workshop folder does not match this item").into());
    }
    // Build the whole copy beside its destination so a failed copy never appears in the library.
    let temp = tempfile::Builder::new()
        .prefix(".rimhub-copy-")
        .tempdir_in(&local)
        .map_err(|why| tr!("Could not prepare a local copy: {}", why))?;
    let copied = maintenance::copy_to_local(&source, &job.id, temp.path())
        .map_err(|why| tr!("Could not copy {}: {}", job.name, why))?;
    let target = local.join(&job.id);
    match target.symlink_metadata() {
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err(tr!("{} is there already", target.display())),
    }
    std::fs::rename(copied, target).map_err(|why| tr!("Could not finish copying: {}", why))
}

pub fn poll(app: &mut App) -> bool {
    let Some(rx) = &app.local_copy else {
        return false;
    };
    let (notice, fresh) = match rx.try_recv() {
        Ok((Ok(message) | Err(message), fresh)) => (message, fresh),
        Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            (tr("Copying the mod stopped").into(), None)
        }
    };
    app.local_copy = None;
    if let Some((library, stamp)) = fresh
        && app.game.is_some()
    {
        crate::live::take_library(app, library, stamp);
    }
    app.notice = notice;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{game::Game, model::Mods};
    use rimstack_core::rimworld::paths::Paths;
    use std::fs;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn write_mod(folder: &Path, name: &str, package: &str) {
        fs::create_dir_all(folder.join("About")).unwrap();
        fs::write(
            folder.join("About/About.xml"),
            format!(
                "<ModMetaData><name>{name}</name><packageId>{package}</packageId></ModMetaData>"
            ),
        )
        .unwrap();
    }

    fn fixture() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            game: Some(temp.path().join("RimWorld")),
            workshop: Some(temp.path().join("Workshop")),
            config: Some(temp.path().join("Settings")),
            ..Default::default()
        };
        fs::create_dir_all(temp.path().join("RimWorld/Data")).unwrap();
        write_mod(
            &paths.workshop.as_ref().unwrap().join("2009463077"),
            "Harmony",
            "brrainz.harmony",
        );
        write_mod(
            &paths.local_mods().unwrap().join("LocalOnly"),
            "Local only",
            "test.local",
        );
        let config = paths.mods_config().unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "<ModsConfigData><activeMods/></ModsConfigData>").unwrap();
        let game = Game::load(temp.path().to_path_buf(), &paths).unwrap();
        let mut app = App::with(
            Mods::new(game.library.active.clone(), game.library.inactive.clone()),
            "fixture",
        );
        app.game = Some(game);
        (temp, app)
    }

    #[test]
    fn copying_asks_first_needs_a_window_and_refreshes_the_library() {
        let (temp, mut app) = fixture();
        assert!(
            app.apply(&Action::CopyToLocal {
                name: "Local only".into(),
            })
            .is_err(),
            "local mods are not Workshop subscriptions"
        );
        app.apply(&Action::CopyToLocal {
            name: "Harmony".into(),
        })
        .unwrap();
        assert!(app.confirm.is_some());
        app.apply(&Action::CopyToLocalCancel).unwrap();
        assert!(app.confirm.is_none());

        app.apply(&Action::CopyToLocal {
            name: "Harmony".into(),
        })
        .unwrap();
        assert!(
            app.apply(&Action::ConfirmYes).is_err(),
            "headless runs without a window waker do not write"
        );

        app.waker = Some(Arc::new(|| {}));
        app.apply(&Action::CopyToLocal {
            name: "Harmony".into(),
        })
        .unwrap();
        app.apply(&Action::ConfirmYes).unwrap();
        assert!(app.confirm.is_none());
        assert!(app.local_copy.is_some());

        let start = Instant::now();
        while !poll(&mut app) {
            assert!(start.elapsed() < Duration::from_secs(10), "worker answers");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.notice.contains("Harmony"), "{}", app.notice);
        let copied = temp.path().join("RimWorld/Mods/2009463077");
        assert!(copied.join("About/About.xml").is_file());
        let uid = app.find("Harmony").unwrap();
        assert!(
            !available(&app, uid),
            "already copied into Mods, so Copy to Local is no longer offered"
        );
    }

    #[test]
    fn worker_refuses_mismatched_or_existing_destinations() {
        let (temp, app) = fixture();
        let uid = app.find("Harmony").unwrap();
        let mut valid = job(&app, uid).unwrap();

        let mut bad_id = Job {
            id: "not-numeric".into(),
            name: valid.name.clone(),
            source: valid.source.clone(),
            workshop: valid.workshop.clone(),
            game_dir: valid.game_dir.clone(),
            local: valid.local.clone(),
            home: valid.home.clone(),
            paths: valid.paths.clone(),
        };
        assert!(copy(&bad_id).is_err());

        bad_id.id = valid.id.clone();
        bad_id.source = temp.path().join("RimWorld/Mods/LocalOnly");
        assert!(copy(&bad_id).is_err(), "source outside Workshop is refused");

        // Overlapping local and Workshop paths are refused.
        valid.local = valid.workshop.join("nested");
        assert!(copy(&valid).is_err());
    }
}
