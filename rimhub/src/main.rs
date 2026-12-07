//! RimHub: a RimWorld mod manager on Rune, built on RimStack's engine.
//!
//! `cargo run` opens the window on 2,300 made-up mods (`-- --installed` reads yours). Headless,
//! for agents and CI: `-- --snap out.png --scene review`, `-- --tree tree.json`,
//! `-- --describe`, and `-- --actions '[{"do":"preset","preset":"focus"}]' --snap out.png`.
//! See AGENTS.md.

#![forbid(unsafe_code)]

mod agent;
mod app;
mod brand;
mod game;
mod layout;
mod logs;
mod model;
mod sorting;
mod ui;

#[cfg(test)]
mod ui_tests;

use rune::AppSpec;

use crate::app::{Action, App};
use crate::layout::{Panel, Preset};

fn act_all(s: &mut App, actions: &[Action]) {
    for a in actions {
        let _ = s.apply(a);
    }
}

/// Named states for `--snap --scene <name>`, each from the same start.
type Scene = (&'static str, fn(&mut App));

pub const SCENES: &[Scene] = &[
    ("classic", |s| {
        act_all(
            s,
            &[Action::Preset {
                preset: Preset::Classic,
            }],
        )
    }),
    ("review", |s| {
        act_all(
            s,
            &[Action::Preset {
                preset: Preset::Review,
            }],
        )
    }),
    ("focus", |s| {
        act_all(
            s,
            &[Action::Preset {
                preset: Preset::Focus,
            }],
        )
    }),
    ("filtered", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::Filter {
                    text: "fluffy weapons".into(),
                },
            ],
        )
    }),
    ("maximized", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::Maximize {
                    panel: Panel::Active,
                },
            ],
        )
    }),
    ("rearranged", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::Dock {
                    panel: Panel::Details,
                    target: None,
                    edge: rune_kit::shell::DockEdge::Left,
                },
                Action::Close {
                    panel: Panel::Overview,
                },
                Action::Open {
                    panel: Panel::Swipe,
                },
            ],
        )
    }),
    ("mirrored", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Mirrored,
                },
                Action::Lock { on: true },
            ],
        )
    }),
    ("sorting", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::MoveBefore {
                    name: "#121".into(),
                    before: "#0".into(),
                },
                Action::MoveBefore {
                    name: "#110".into(),
                    before: "#3".into(),
                },
                Action::MoveBefore {
                    name: "#60".into(),
                    before: "#1".into(),
                },
                Action::Sort,
            ],
        )
    }),
    ("empty", |s| {
        act_all(s, &Panel::ALL.map(|panel| Action::Close { panel }))
    }),
    // A 200,000-line log, maximized, its most frequent exception selected: its stack trace and
    // the mod it points at show in the detail strip.
    ("logs", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::LogsGenerate { lines: 200_000 },
                Action::Maximize { panel: Panel::Logs },
                Action::LogsSelectGroup { at: 1 },
            ],
        )
    }),
    // The same log beside the load order, filtered to one kind of error, its group selected.
    ("logs-filtered", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Focus,
                },
                Action::LogsGenerate { lines: 200_000 },
                Action::LogsFilter {
                    text: "cross-reference".into(),
                },
                Action::LogsSelectGroup { at: 0 },
            ],
        )
    }),
];

fn main() {
    if agent::wants_describe() {
        let app = agent::startup();
        println!(
            "{}",
            serde_json::to_string_pretty(&agent::describe(&app)).unwrap_or_default()
        );
        return;
    }
    rune::run(AppSpec {
        scenes: SCENES,
        min_size: Some((900.0, 560.0)),
        on_key: Some(ui::on_key),
        setup: Some(|s: &mut App, waker| s.waker = Some(waker)),
        poll: Some(|s: &mut App, _, tx| s.poll() | ui::logs::reveal(s, tx)),
        ..AppSpec::new(brand::NAME, (1440.0, 880.0), agent::startup, ui::view)
    });
}
