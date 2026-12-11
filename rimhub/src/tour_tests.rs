use super::*;
use crate::app::Action;
use std::sync::Arc;

fn app() -> App {
    App::demo()
}

#[test]
fn starts_steps_and_ends_through_actions() {
    let mut a = app();
    assert!(!a.tour.is_on());
    assert!(a.apply(&Action::TourStep { to: 1 }).is_err(), "not running");
    assert!(a.apply(&Action::TourSkip).is_err());
    a.apply(&Action::TourStart).unwrap();
    assert_eq!(a.tour.step, Some(0));
    a.apply(&Action::TourStep { to: 4 }).unwrap();
    assert_eq!(a.tour.step, Some(4));
    assert!(
        a.apply(&Action::TourStep { to: STEPS.len() }).is_err(),
        "past the last step"
    );
    assert_eq!(a.tour.step, Some(4));
    a.apply(&Action::TourDone).unwrap();
    assert!(!a.tour.is_on());
    assert!(a.apply(&Action::TourDone).is_err());
}

#[test]
fn skip_and_done_are_remembered_so_it_shows_once() {
    for end in [Action::TourSkip, Action::TourDone] {
        let mut a = app();
        assert!(!a.settings.prefs.tour_seen);
        a.apply(&Action::TourStart).unwrap();
        assert!(!a.settings.prefs.tour_seen, "seen only once it's left");
        a.apply(&end).unwrap();
        assert!(a.settings.prefs.tour_seen);
        // Kept in the settings file's JSON, and read back.
        let kept = serde_json::to_string(&a.settings.prefs).unwrap();
        let back: crate::prefs::Prefs = serde_json::from_str(&kept).unwrap();
        assert!(back.tour_seen);
        // A replay is still allowed.
        a.apply(&Action::TourStart).unwrap();
        assert!(a.tour.is_on());
    }
}

#[test]
fn never_starts_by_itself_in_headless_runs_or_once_seen() {
    let mut a = app();
    start_after_setup(&mut a);
    assert!(!a.tour.is_on(), "no window, no tour");
    a.settings.prefs.tour_seen = true;
    a.waker = Some(Arc::new(|| {}));
    start_after_setup(&mut a);
    assert!(!a.tour.is_on(), "seen already");
}

fn with_game() -> App {
    let mut a = app();
    a.game = Some(crate::game::Game::at(
        std::env::temp_dir().join("rimhub-tour-ModsConfig.xml"),
        Default::default(),
    ));
    a.waker = Some(Arc::new(|| {}));
    a
}

#[test]
fn follows_the_first_runs_start_in_a_window_with_a_game() {
    let mut a = with_game();
    start_after_setup(&mut a);
    assert!(a.tour.is_on(), "a window that hasn't seen it starts it");
    assert!(a.tour.target().is_none(), "nothing drawn yet: centred");
}

#[test]
fn a_made_up_window_never_starts_it() {
    let mut a = app();
    a.waker = Some(Arc::new(|| {}));
    start_after_setup(&mut a);
    assert!(!a.tour.is_on());
    assert!(!a.settings.prefs.tour_seen);
}

#[test]
fn staying_on_a_step_keeps_where_its_anchor_was_drawn() {
    let mut a = app();
    a.apply(&Action::TourStart).unwrap();
    a.tour.rects.insert("rail".into(), [0.0, 40.0, 60.0, 500.0]);
    a.apply(&Action::TourStart).unwrap();
    a.apply(&Action::TourStep { to: 0 }).unwrap();
    assert!(a.tour.rects.contains_key("rail"));
    a.apply(&Action::TourStep { to: 1 }).unwrap();
    assert!(a.tour.rects.is_empty(), "another step starts clean");
}

#[test]
fn the_first_run_blocks_it_while_showing() {
    let mut a = app();
    crate::first_run::begin(&mut a, 0, false);
    assert!(a.apply(&Action::TourStart).is_err());
}

#[test]
fn the_palette_offers_it() {
    let a = app();
    assert!(
        crate::palette::matches(&a, "tour")
            .iter()
            .any(|e| e.run == crate::palette::Run::Act(Action::TourStart))
    );
}
