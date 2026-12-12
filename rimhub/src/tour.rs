//! The intro tour: a few callouts, each pointing at a real part of the window (found by its key),
//! with the rest dimmed. It runs once, right after the first run's Start in a player's window, and
//! again from Settings or Ctrl+K ("Take the tour").
//!
//! Where an anchor sits is only known once it has been drawn, so the elements a step points at
//! report their rect while the tour is on them (`ui::tour::mark`). A step whose anchor isn't on
//! screen (a narrow window, a closed panel, another screen) shows centred with nothing lit.
//!
//! Headless runs and tests never start it by themselves; an action or a scene asks.

use std::collections::HashMap;

use rimstack_core::base::translate::named;
use rune::{Align, Side};

use crate::app::App;
use crate::language::tr;
use crate::layout::Screen;

pub struct Step {
    /// Keys to point at; the first one drawn wins (the rail, or the tabs when navigation is tabs).
    pub anchors: &'static [&'static str],
    pub title: &'static str,
    pub body: &'static str,
    pub side: Side,
    pub align: Align,
}

pub const STEPS: [Step; 10] = [
    Step {
        anchors: &["rail", "tab-mods"],
        title: named("Move between screens"),
        body: named(
            "Every screen of RimHub is listed here: your mods, the Hub, Downloads, Logs and more. Ctrl+1 to Ctrl+9 jump straight to one.",
        ),
        side: Side::Right,
        align: Align::Start,
    },
    Step {
        anchors: &["panel-active-card"],
        title: named("Your workbench"),
        body: named(
            "A screen is made of panels. Drag the thin line between two panels to resize them, drag a panel's title to move it, and close one with its x; the tray at the bottom brings it back.",
        ),
        side: Side::Right,
        align: Align::Start,
    },
    Step {
        anchors: &["customize"],
        title: named("Make the layout yours"),
        body: named(
            "Layout switches on customize mode: move, close and dock panels, or start from a preset. RimHub remembers your layout.",
        ),
        side: Side::Bottom,
        align: Align::Start,
    },
    Step {
        anchors: &["sort"],
        title: named("The load order and Sort"),
        body: named(
            "The load order lists your active mods in the order the game loads them. Sort arranges them by the mods' own rules and community data. Nothing reaches the game until you Save.",
        ),
        side: Side::Bottom,
        align: Align::Start,
    },
    Step {
        anchors: &["play"],
        title: named("Play"),
        body: named(
            "Play starts RimWorld with your saved load order. If something could go wrong, Before you play lists the problems first.",
        ),
        side: Side::Bottom,
        align: Align::End,
    },
    Step {
        anchors: &["tab-downloads"],
        title: named("Downloads and updates"),
        body: named(
            "Paste Workshop links on Downloads to fetch mods, and see which of your mods have an update waiting.",
        ),
        side: Side::Right,
        align: Align::Start,
    },
    Step {
        anchors: &["tab-hub"],
        title: named("The Hub"),
        body: named(
            "The Hub shows what changed in your mods: version bumps, new requirements and more, newest first.",
        ),
        side: Side::Right,
        align: Align::Start,
    },
    Step {
        anchors: &["tab-mod-settings"],
        title: named("Mod config"),
        body: named(
            "Config shows every mod's saved settings file, with an editor for the mods that are on.",
        ),
        side: Side::Right,
        align: Align::Start,
    },
    Step {
        anchors: &["assistant-bubble"],
        title: named("The assistant"),
        body: named(
            "This button opens the assistant on any screen. It explains errors and proposes fixes, and sends nothing until you allow it.",
        ),
        side: Side::Left,
        align: Align::End,
    },
    Step {
        anchors: &["settings-open"],
        title: named("Settings"),
        body: named(
            "Pick a theme, language, text size and navigation here. Take the tour again from Settings or Ctrl+K any time.",
        ),
        side: Side::Right,
        align: Align::End,
    },
];

#[derive(Default)]
pub struct Tour {
    /// The step on show; `None` when the tour isn't running.
    pub step: Option<usize>,
    /// Where the current step's anchors were drawn, by key.
    pub rects: HashMap<String, [f32; 4]>,
    /// The anchors the latest view built: a rect only counts while its element is still drawn
    /// (a screen switch, a navigation change or a closed panel takes the anchor away).
    pub built: std::cell::RefCell<std::collections::HashSet<String>>,
}

impl Tour {
    pub fn is_on(&self) -> bool {
        self.step.is_some()
    }

    /// Whether the element keyed `key` should report where it's drawn.
    pub fn wants(&self, key: &str) -> bool {
        self.step.is_some_and(|at| STEPS[at].anchors.contains(&key))
    }

    /// The anchor to point at: the first of the step's keys that was drawn with some size.
    pub fn target(&self) -> Option<(&'static str, [f32; 4])> {
        let step = &STEPS[self.step?];
        step.anchors.iter().find_map(|key| {
            self.rects
                .get(*key)
                .filter(|r| r[2] > 0.0 && r[3] > 0.0 && self.built.borrow().contains(*key))
                .map(|r| (*key, *r))
        })
    }
}

/// Starts the tour at its first step, on the mods screen where most of it points.
pub fn start(s: &mut App) -> Result<String, String> {
    if s.first_run.is_some() {
        return Err(tr("Finish the setup first").into());
    }
    s.show(Screen::Mods);
    // Starting again at the step already on show keeps what was drawn: an anchor that hasn't
    // moved doesn't report itself twice.
    if s.tour.step != Some(0) {
        s.tour.rects.clear();
    }
    s.tour.step = Some(0);
    Ok(tr("Tour started").into())
}

pub fn step(s: &mut App, to: usize) -> Result<String, String> {
    if !s.tour.is_on() {
        return Err(tr("The tour isn't showing").into());
    }
    if to >= STEPS.len() {
        return Err(tr("The tour has no such step").into());
    }
    // A step about the assistant's button has nothing to point at when the button is off.
    let from = s.tour.step.unwrap_or(0);
    let mut to = to;
    while to > 0
        && to < STEPS.len() - 1
        && STEPS[to].anchors.contains(&"assistant-bubble")
        && !s.settings.prefs.assistant.bubble
    {
        to = if to > from { to + 1 } else { to - 1 };
    }
    if s.tour.step != Some(to) {
        s.tour.rects.clear();
    }
    s.tour.step = Some(to);
    Ok(tr(STEPS[to].title).to_owned())
}

/// Leaves the tour for good: it was seen, and doesn't start again by itself.
fn end(s: &mut App) {
    s.tour = Tour::default();
    if !s.settings.prefs.tour_seen {
        s.settings.prefs.tour_seen = true;
        s.settings.changed();
    }
}

pub fn skip(s: &mut App) -> Result<String, String> {
    if !s.tour.is_on() {
        return Err(tr("The tour isn't showing").into());
    }
    end(s);
    Ok(tr("Tour skipped").into())
}

pub fn done(s: &mut App) -> Result<String, String> {
    if !s.tour.is_on() {
        return Err(tr("The tour isn't showing").into());
    }
    end(s);
    Ok(tr("Tour done").into())
}

/// After the first run's Start: in a player's window, and only once.
pub fn start_after_setup(s: &mut App) {
    // Only for a game that was found: a made-up window mustn't mark the real install's tour seen.
    if s.waker.is_some() && s.game.is_some() && !s.settings.prefs.tour_seen {
        let _ = start(s);
    }
}

pub fn describe(s: &App) -> serde_json::Value {
    let Some(at) = s.tour.step else {
        return serde_json::json!({"showing": false, "seen": s.settings.prefs.tour_seen});
    };
    serde_json::json!({
        "showing": true, "seen": s.settings.prefs.tour_seen, "step": at,
        "steps": STEPS.iter().map(|st| st.title).collect::<Vec<_>>(),
        "pointing_at": s.tour.target().map(|(k, _)| k),
    })
}

#[cfg(test)]
#[path = "tour_tests.rs"]
mod tests;
