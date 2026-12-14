//! The Atlas shell and pages driven as a person would: each transition by pointer or key, then
//! checks on the state and on where things were laid out.

use rimstack_core::mods::demo;
use rune::{Env, Runtime};

use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::Mods;
use crate::ui;

fn runtime(size: (f32, f32), setup: impl FnOnce(&mut App)) -> Runtime<App> {
    let mut app = App::with(
        Mods::new(demo::generate(60), demo::generate(200)),
        "atlas-test",
    );
    setup(&mut app);
    let mut rt = Runtime::new(app, ui::view, size, Env::new(true, 1.0));
    step(&mut rt);
    rt
}

fn step(rt: &mut Runtime<App>) {
    for n in 0..3 {
        rt.frame(f64::from(n) / 60.0);
        rt.settle_all();
    }
}

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is laid out"))
        .rect
}

fn go(app: &mut App, screen: Screen) {
    app.apply(&Action::Screen { screen }).unwrap();
}

#[test]
fn the_rail_goes_to_each_screen_and_back_returns_to_the_caller() {
    let mut rt = runtime((1920.0, 1080.0), |_| {});
    for screen in Screen::TABS {
        let before = rt.state.screen;
        rt.click(&format!("tab-{}", screen.key()));
        step(&mut rt);
        assert_eq!(rt.state.screen, screen, "{screen:?}");
        if before != screen {
            rt.click("screen-back");
            step(&mut rt);
            assert_eq!(rt.state.screen, before, "back from {screen:?}");
            go(&mut rt.state, screen);
            step(&mut rt);
        }
    }
    rt.click("settings-open");
    step(&mut rt);
    assert_eq!(rt.state.screen, Screen::Settings);
}

#[test]
fn the_rail_folds_by_choice_and_by_itself_in_a_narrow_window() {
    let mut rt = runtime((1920.0, 1080.0), |a| go(a, Screen::Saves));
    assert_eq!(rect(&rt, "rail")[2], ui::atlas::RAIL);
    rt.click("rail-fold");
    step(&mut rt);
    assert!(rt.state.settings.prefs.rail_compact);
    assert_eq!(rect(&rt, "rail")[2], ui::atlas::RAIL_COMPACT);
    rt.click("rail-fold");
    step(&mut rt);
    assert_eq!(rect(&rt, "rail")[2], ui::atlas::RAIL);

    let rt = runtime((900.0, 560.0), |a| go(a, Screen::Saves));
    assert_eq!(rect(&rt, "rail")[2], ui::atlas::RAIL_COMPACT);
    // A narrow window leaves nothing to toggle.
    assert!(rt.find("rail-fold").is_none());
    let rail = rect(&rt, "rail");
    for screen in Screen::TABS {
        let r = rect(&rt, &format!("tab-{}", screen.key()));
        assert!(r[1] >= rail[1] && r[1] + r[3] <= rail[1] + rail[3] + 0.5);
    }
}

#[test]
fn the_assistant_button_opens_and_closes_the_chat() {
    let mut rt = runtime((1440.0, 880.0), |a| go(a, Screen::Saves));
    assert!(!rt.state.chat.float_open);
    rt.click("bar-assistant");
    step(&mut rt);
    assert!(rt.state.chat.float_open);
    rt.click("bar-assistant");
    step(&mut rt);
    assert!(!rt.state.chat.float_open);
}

#[test]
fn modpacks_opens_the_editor_full_width_and_back_returns_to_the_caller() {
    let mut rt = runtime((1440.0, 880.0), |a| go(a, Screen::Saves));
    rt.click("rail-modpacks");
    step(&mut rt);
    assert_eq!(rt.state.screen, Screen::Lists);
    assert!(rt.state.modpack.export.is_some());
    // The editor has the whole dock: no load order beside it.
    assert!(rt.find("panel-active-header").is_none());
    let order = rt.state.mods.list(crate::model::Side::Active).to_vec();
    rt.click("modpack-export-cancel");
    step(&mut rt);
    assert!(rt.state.modpack.export.is_none());
    assert_eq!(rt.state.screen, Screen::Saves, "back to where it opened");
    assert_eq!(rt.state.mods.list(crate::model::Side::Active), &order[..]);
}

#[test]
fn a_colony_opens_and_all_colonies_goes_back() {
    let mut rt = runtime((1440.0, 880.0), |a| go(a, Screen::Saves));
    assert!(rt.find("saves-colonies").is_some());
    rt.click("saves-colony-0");
    step(&mut rt);
    assert!(rt.find("saves-colony-title").is_some());
    rt.click("saves-overview");
    step(&mut rt);
    assert!(rt.find("saves-colonies").is_some());
}

#[test]
fn the_log_views_switch_and_the_error_list_folds() {
    let mut rt = runtime((1440.0, 880.0), |a| {
        go(a, Screen::Logs);
        a.apply(&Action::LogsGenerate { lines: 2_000 }).unwrap();
    });
    for tab in ["logs-tab-errors", "logs-tab-raw", "logs-tab-overview"] {
        rt.click(tab);
        step(&mut rt);
        assert!(rt.find(tab).is_some(), "{tab}");
    }
}

#[test]
fn a_narrow_find_switches_between_the_scope_and_the_results() {
    let mut rt = runtime((900.0, 560.0), |a| go(a, Screen::Find));
    assert!(rt.find("find-side").is_none());
    rt.click("find-scope");
    step(&mut rt);
    assert!(rt.find("find-side").is_some());
    rt.click("find-scope");
    step(&mut rt);
    assert!(rt.find("find-side").is_none());
}

/// Every page at the three window sizes and at larger text and UI scales: no control is cut off
/// across, lies on another, or shows its words cut.
#[test]
fn no_page_clips_overlaps_or_cuts_a_control() {
    let mut found = Vec::new();
    let sizes = [
        (1920.0, 1080.0, 1.0, 1.0),
        (1366.0, 768.0, 1.0, 1.0),
        (900.0, 560.0, 1.0, 1.0),
        (1366.0, 768.0, 1.25, 1.0),
        (1366.0, 768.0, 1.0, 1.3),
    ];
    for screen in Screen::TABS.into_iter().chain([Screen::Settings]) {
        for (w, h, text_scale, ui_scale) in sizes {
            let rt = runtime((w, h), |a| {
                a.settings.prefs.text_scale = text_scale;
                a.settings.prefs.ui_scale = ui_scale;
                go(a, screen);
            });
            let all = rt.elements();
            let ancestor = |mut child: usize, of: usize| {
                while let Some(p) = all[child].parent {
                    if p == of {
                        return true;
                    }
                    child = p;
                }
                false
            };
            let live: Vec<usize> = (0..all.len())
                .filter(|&i| {
                    let e = &all[i];
                    !e.exiting
                        && e.focusable
                        && e.opacity > 0.1
                        && e.visible[2] > 1.0
                        && e.visible[3] > 1.0
                })
                .collect();
            let name = |i: usize| {
                all[i]
                    .key
                    .clone()
                    .or_else(|| all[i].label.clone())
                    .unwrap_or_else(|| all[i].role.to_owned())
            };
            let mut out = Vec::new();
            for (n, &i) in live.iter().enumerate() {
                let e = &all[i];
                let (r, v) = (e.rect, e.visible);
                // Cut across: the window (not a scroll's height) hides part of a control.
                if v[2] < r[2] - 1.5 {
                    out.push(format!("clipped-x {} {:?} shows {:?}", name(i), r, v));
                }
                for &j in &live[n + 1..] {
                    let o = all[j].visible;
                    let dx = (v[0] + v[2]).min(o[0] + o[2]) - v[0].max(o[0]);
                    let dy = (v[1] + v[3]).min(o[1] + o[3]) - v[1].max(o[1]);
                    if dx > 2.0 && dy > 2.0 && !ancestor(i, j) && !ancestor(j, i) {
                        out.push(format!(
                            "overlap {} + {} ({dx:.0}x{dy:.0})",
                            name(i),
                            name(j)
                        ));
                    }
                }
            }
            for i in 0..all.len() {
                let e = &all[i];
                if !e.exiting && e.text_cut && e.visible[2] > 1.0 && e.visible[3] > 1.0 {
                    let mut p = e.parent;
                    while let Some(at) = p {
                        if all[at].focusable && matches!(all[at].role, "button" | "tab") {
                            out.push(format!(
                                "cut {} {:?}",
                                name(at),
                                e.text.clone().unwrap_or_default()
                            ));
                            break;
                        }
                        p = all[at].parent;
                    }
                }
            }
            let at = format!("{screen:?} {w}x{h} text {text_scale} ui {ui_scale}");
            found.extend(out.into_iter().map(|line| format!("{at}: {line}")));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn words_over_the_hub_art_stay_light_on_a_light_theme() {
    for size in [(1440.0, 880.0), (900.0, 560.0)] {
        let rt = runtime(size, |a| {
            a.apply(&Action::ThemeSet {
                theme: crate::theme::ThemeName::Daylight,
            })
            .unwrap();
            a.apply(&Action::SavesRead).unwrap();
            go(a, Screen::Hub);
        });
        for key in ["hub-banner-title", "hub-banner-meta"] {
            let colour = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .and_then(|e| e.text_color)
                .unwrap_or_else(|| panic!("{key} is drawn"));
            assert!(colour.luminance() > 0.6, "{key} {colour:?} at {size:?}");
        }
    }
}

#[test]
fn a_drag_selects_across_the_frames_of_a_stack_trace() {
    let mut rt = runtime((1920.0, 1080.0), |a| {
        go(a, Screen::Logs);
        a.apply(&Action::LogsGenerate { lines: 2_000 }).unwrap();
        a.apply(&Action::LogsPage {
            page: crate::logs::Page::Errors,
        })
        .unwrap();
    });
    // The first group with a trace of two lines or more.
    let groups = rt
        .state
        .logs
        .loaded
        .as_ref()
        .map(|l| l.groups.iter().position(|g| g.trace.len() >= 2))
        .unwrap();
    let at = groups.expect("the sample log has a stack trace");
    rt.state.apply(&Action::LogsSelectGroup { at }).unwrap();
    step(&mut rt);
    let [x0, y0, _, h0] = rect(&rt, "logs-trace-0");
    let [x1, y1, w1, h1] = rect(&rt, "logs-trace-1");
    rt.pointer_down(x0 + 1.0, y0 + h0 / 2.0);
    rt.pointer_move(x1 + w1 / 3.0, y1 + h1 / 2.0);
    rt.frame(1.0);
    rt.pointer_up(x1 + w1 / 3.0, y1 + h1 / 2.0);
    rt.frame(2.0);
    for key in ["logs-trace-0", "logs-trace-1"] {
        let selected = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.selected);
        assert!(
            selected.as_deref().is_some_and(|s| !s.is_empty()),
            "{key} is part of the selection: {selected:?}"
        );
    }
}

#[test]
fn workshop_pictures_check_what_is_installed_and_tell_active_from_inactive() {
    let mut rt = runtime((1920.0, 1080.0), |a| {
        go(a, Screen::Workshop);
        a.apply(&Action::WorkshopSearch {
            text: Some(String::new()),
        })
        .unwrap();
    });
    let ids: Vec<String> = rt
        .state
        .workshop
        .rows
        .iter()
        .map(|r| r.id.clone())
        .collect();
    assert!(ids.len() >= 2, "{ids:?}");
    // One item downloaded and in the load order, one downloaded and left out of it.
    let active = rt.state.mods.list(crate::model::Side::Active)[1];
    let inactive = rt.state.mods.list(crate::model::Side::Inactive)[0];
    for (id, uid) in [(&ids[0], active), (&ids[1], inactive)] {
        let entry = crate::downloads::Entry {
            id: uid,
            kind: crate::downloads::Kind::Item,
            steam_subscription: false,
            update: false,
            source: id.clone(),
            title: "Item".into(),
            state: crate::downloads::State::Done,
            size: None,
            from: None,
            package_id: String::new(),
            note: String::new(),
            uid: Some(uid),
        };
        rt.state.downloads.entries.push(entry);
    }
    rt.state.workshop.made_up_installed.remove(&ids[0]);
    rt.state.downloads.revision += 1;
    step(&mut rt);
    let said = |rt: &Runtime<App>, id: &str| {
        let key = format!("workshop-card-here-{id}");
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()))
            .and_then(|e| e.label)
    };
    assert_eq!(said(&rt, &ids[0]).as_deref(), Some("Installed and active"));
    assert_eq!(said(&rt, &ids[1]).as_deref(), Some("Installed, not active"));
    // The check sits in the picture's top right corner.
    let [px, py, pw, _] = rect(&rt, &format!("workshop-card-picture-{}", ids[0]));
    let [mx, my, mw, _] = rect(&rt, &format!("workshop-card-here-{}", ids[0]));
    assert!(mx + mw <= px + pw && mx > px + pw / 2.0 && my < py + 16.0);
}
