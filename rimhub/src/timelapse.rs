//! Timelapse (design/timelapse.md): Progress Renderer takes the pictures while the player plays;
//! everything after that is RimHub's own, with the game closed. This is the state and the
//! actions; `detect` finds the mod, and the screen is `ui::timelapse`.

pub mod detect;

use serde_json::{Value, json};

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Screen;
use crate::model::Side;
use detect::Pr;

/// What the Timelapse screen keeps.
#[derive(Default)]
pub struct Timelapse {}

/// Handles the timelapse actions. `App::run` hands them over.
pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::TimelapseScan => {
            s.show(Screen::Timelapse);
            Ok(said(&detect::pr(s)))
        }
        Action::TimelapseGet => get(s),
        _ => unreachable!("only the timelapse actions reach here"),
    }
}

/// One line on where Progress Renderer stands.
fn said(pr: &Pr) -> String {
    match pr {
        Pr::Missing => tr("Progress Renderer isn't installed").into(),
        Pr::Original { .. } => tr("Only the original Progress Renderer is installed").into(),
        Pr::Off(_) => tr("Progress Renderer is installed but not turned on").into(),
        Pr::On(_) => tr("Progress Renderer is on").into(),
    }
}

/// Queues Progress Renderer and Harmony, which it needs, as Steam subscriptions on Downloads.
/// The first is the answer; Harmony is skipped when it's installed or queued already.
fn get(s: &mut App) -> Result<String, String> {
    if detect::pr(s).found().is_some() {
        return Err(tr("Progress Renderer is installed already").into());
    }
    crate::downloads::run(
        s,
        &Action::DownloadsSubscribe {
            id: detect::PR_ID.into(),
        },
    )?;
    let harmony = crate::downloads::can_subscribe(s, detect::HARMONY_ID)
        && crate::downloads::run(
            s,
            &Action::DownloadsSubscribe {
                id: detect::HARMONY_ID.into(),
            },
        )
        .is_ok();
    Ok(match harmony {
        true => tr("Queued Progress Renderer and Harmony: press Download"),
        false => tr("Queued Progress Renderer: press Download"),
    }
    .into())
}

/// For `--describe`.
pub fn describe(s: &App) -> Value {
    let pr = detect::pr(s);
    json!({
        "progress_renderer": pr.key(),
        "found": pr.found().map(|f| json!({
            "name": f.name, "uid": f.uid, "settings_file": f.settings_file(),
            "fit": format!("{:?}", f.fit),
        })),
    })
}

/// A made-up Progress Renderer for scenes and tests, in the load order or not. A made-up mod
/// is cloned and renamed; the game isn't asked.
pub fn made_up_pr(s: &mut App, on: bool) -> Option<u32> {
    let original = *s.mods.list(Side::Active).get(11)?;
    let mut copy = s.mods.get(original)?.clone();
    copy.name = "Progress Renderer".into();
    copy.id = detect::PR_PACKAGE.into();
    copy.author = "Neptimus7".into();
    copy.workshop = true;
    copy.local = false;
    copy.latest_game = s.mods.current_game();
    let uid = s.mods.add_installed(copy);
    if on {
        s.mods.toggle(uid);
    }
    Some(uid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lanilors(s: &mut App) -> u32 {
        let uid = made_up_pr(s, false).unwrap();
        let mut m = s.mods.get(uid).unwrap().clone();
        m.id = "lanilor.progressrenderer".into();
        m.name = "Progress Renderer (original)".into();
        s.mods.forget(&[uid]);
        s.mods.add_installed(m)
    }

    #[test]
    fn progress_renderer_is_missing_off_or_on() {
        let mut s = App::demo();
        assert_eq!(detect::pr(&s), Pr::Missing);
        let uid = made_up_pr(&mut s, false).unwrap();
        let Pr::Off(found) = detect::pr(&s) else {
            panic!("installed but not in the load order")
        };
        assert_eq!(found.uid, uid);
        assert_eq!(found.settings_file(), "Mod_2010777010_PrMod.xml");
        s.mods.toggle(uid);
        assert!(matches!(detect::pr(&s), Pr::On(_)));
    }

    #[test]
    fn the_original_counts_only_when_the_current_one_is_absent() {
        let mut s = App::demo();
        lanilors(&mut s);
        assert!(matches!(detect::pr(&s), Pr::Original { .. }));
        let uid = made_up_pr(&mut s, true).unwrap();
        assert!(matches!(detect::pr(&s), Pr::On(f) if f.uid == uid));
    }

    #[test]
    fn the_version_fit_is_what_the_mod_lists() {
        let mut s = App::demo();
        let uid = made_up_pr(&mut s, true).unwrap();
        let fit = |s: &App| detect::pr(s).found().unwrap().fit.clone();
        assert!(matches!(fit(&s), detect::Fit::Lists(_)));
        // Made-up mods keep their lists in the model: change a copy and put it in.
        let mut older = s.mods.get(uid).unwrap().clone();
        older.latest_game = "1.0".into();
        s.mods.forget(&[uid]);
        s.mods.add_installed(older);
        assert!(matches!(fit(&s), detect::Fit::Older(v) if v == "1.0"));
    }

    #[test]
    fn get_queues_progress_renderer_and_harmony_and_refuses_when_installed() {
        let mut s = App::demo();
        s.apply(&Action::TimelapseGet).unwrap();
        assert!(s.downloads.is_queued(detect::PR_ID));
        assert!(s.downloads.is_queued(detect::HARMONY_ID));
        assert_eq!(s.screen, Screen::Downloads);
        // Asking again has nothing new to queue.
        assert!(s.apply(&Action::TimelapseGet).is_err());
        let mut installed = App::demo();
        made_up_pr(&mut installed, false);
        assert!(installed.apply(&Action::TimelapseGet).is_err());
        assert!(!installed.downloads.is_queued(detect::PR_ID));
    }

    #[test]
    fn the_screen_is_always_there() {
        let mut s = App::demo();
        assert!(Screen::TABS.contains(&Screen::Timelapse));
        s.apply(&Action::TimelapseScan).unwrap();
        assert_eq!(s.screen, Screen::Timelapse);
    }
}
