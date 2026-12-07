//! RimHub: a RimWorld mod manager on Rune, built on RimStack's engine.
//!
//! `cargo run` opens the window on 2,300 made-up mods (`-- --installed` reads yours). Headless,
//! for agents and CI: `-- --snap out.png --scene review`, `-- --tree tree.json`,
//! `-- --describe`, and `-- --actions '[{"do":"preset","preset":"focus"}]' --snap out.png`.
//! See AGENTS.md.

#![forbid(unsafe_code)]
// `--describe` builds one large `serde_json::json!` object.
#![recursion_limit = "256"]

mod agent;
mod app;
mod brand;
mod downloads;
mod game;
mod images;
mod info;
mod layout;
mod lists;
mod logs;
mod model;
mod palette;
mod prefs;
mod sorting;
mod theme;
mod ui;
mod update;
mod update_actions;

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
    ("lists", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::Close {
                    panel: Panel::Overview,
                },
                Action::Dock {
                    panel: Panel::Lists,
                    target: Some(Panel::Details),
                    edge: rune_kit::shell::DockEdge::Bottom,
                },
                Action::ListSave {
                    name: "Vanilla plus".into(),
                },
                Action::Toggle { name: "#0".into() },
                Action::ListSave {
                    name: "Medieval run".into(),
                },
                Action::ListExport {
                    name: Some("Medieval run".into()),
                },
            ],
        );
        // A friend's copy of it, with two mods this game doesn't have.
        let text = s.lists.exported.take().unwrap_or_default()
            + "Rimfeller [madeup.rimfeller][No url specified]
               Glitter Tech [madeup.glitter_tech][No url specified]
";
        act_all(
            s,
            &[
                Action::ListImport {
                    name: "From a friend".into(),
                    text,
                },
                Action::Revert,
                Action::ListLoad {
                    name: "From a friend".into(),
                },
            ],
        )
    }),
    ("palette", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::PaletteOpen {
                    query: Some("lo".into()),
                },
            ],
        )
    }),
    ("details-rich", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::Close {
                    panel: Panel::Overview,
                },
                Action::Select {
                    name: "Outland Biomes 286".into(),
                },
            ],
        )
    }),
    ("downloads", |s| {
        act_all(
            s,
            &[Action::Preset {
                preset: Preset::Classic,
            }],
        );
        downloads::scene(s);
    }),
    ("logs", |s| {
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 200_000 },
                Action::LogsSelectGroup { at: 1 },
            ],
        )
    }),
    ("logs-filtered", |s| {
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 200_000 },
                Action::LogsFilter {
                    text: "cross-reference".into(),
                },
                Action::LogsSelectGroup { at: 0 },
            ],
        )
    }),
    ("empty", |s| {
        act_all(s, &Panel::ALL.map(|panel| Action::Close { panel }))
    }),
    ("theme-light", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
            ],
        )
    }),
    ("theme-contrast", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Classic,
                },
                Action::ThemeSet {
                    theme: theme::ThemeName::Contrast,
                },
            ],
        )
    }),
    ("settings", |s| {
        act_all(
            s,
            &[
                Action::Preset {
                    preset: Preset::Focus,
                },
                Action::SettingsOpen,
            ],
        )
    }),
    ("settings-update", |s| {
        crate::update_actions::demo(s);
        act_all(s, &[Action::SettingsOpen]);
    }),
];

fn main() {
    // A short-lived copy started to ask Steam to subscribe: it does only that.
    if let Some(code) = downloads::steamworks_request() {
        std::process::exit(code);
    }
    if agent::wants_describe() {
        let app = agent::startup();
        println!(
            "{}",
            serde_json::to_string_pretty(&agent::describe(&app)).unwrap_or_default()
        );
        return;
    }
    // The window's and taskbar's icon; the Windows program's own comes from build.rs.
    let _ = rune::set_app_icon(include_bytes!("../assets/rimhub-256.png").as_slice());
    rune::run(AppSpec {
        scenes: SCENES,
        min_size: Some((900.0, 560.0)),
        on_key: Some(ui::on_key),
        setup: Some(|s: &mut App, waker| {
            s.lists.read(Some(&waker));
            s.settings.watch(waker.clone());
            s.waker = Some(waker);
            s.images.run_in_background();
        }),
        poll: Some(|s: &mut App, _, tx| {
            ui::open_pending(s, tx)
                | s.poll()
                | s.settings.poll()
                | ui::logs::reveal(s, tx)
                | update_actions::window_effects(s, tx)
        }),
        ..AppSpec::new(brand::NAME, (1440.0, 880.0), agent::startup, ui::view)
    });
}
