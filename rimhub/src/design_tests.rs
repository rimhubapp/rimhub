//! Headless checks for the agreed design audit: toolbar fit at 1280 and 1440, RimStack-level row
//! density, panel controls beside what they act on, no editing chrome outside customize mode,
//! single primary Play action, >= 4.5:1 contrast across built-in themes, and input-replay fixes.

use std::collections::HashSet;

use rune::{Color, Env, Key, KeyEvent, Runtime};

use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::Side;
use crate::palette::{self, Run};
use crate::prefs::Nav;
use crate::theme::{Theme, ThemeName};
use crate::ui;

fn runtime(app: App, size: (f32, f32)) -> Runtime<App> {
    let mut rt = Runtime::new(app, ui::view, size, Env::new(true, 1.0));
    rt.poll =
        Some(|s: &mut App, _, tx| ui::open_pending(s, tx) | s.poll() | ui::reveal_pending(s, tx));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt
}

fn find(rt: &Runtime<App>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is laid out"))
}

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    find(rt, key).rect
}

fn inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

fn assert_no_horizontal_overlap(rects: &[(&str, [f32; 4])], context: &str) {
    let mut sorted = rects.to_vec();
    sorted.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
    for pair in sorted.windows(2) {
        let (name_a, a) = pair[0];
        let (name_b, b) = pair[1];
        assert!(
            a[0] + a[2] <= b[0] + 0.5,
            "{context}: {name_a} ({a:?}) overlaps {name_b} ({b:?})"
        );
    }
}

fn approx_color(a: Color, b: Color) -> bool {
    (a.r - b.r).abs() < 0.02
        && (a.g - b.g).abs() < 0.02
        && (a.b - b.b).abs() < 0.02
        && (a.a - b.a).abs() < 0.02
}

fn over(fg: Color, bg: Color) -> Color {
    let a = fg.a;
    Color {
        r: bg.r * (1.0 - a) + fg.r * a,
        g: bg.g * (1.0 - a) + fg.g * a,
        b: bg.b * (1.0 - a) + fg.b * a,
        a: 1.0,
    }
}

fn contrast(a: Color, b: Color) -> f32 {
    let (la, lb) = (a.luminance(), b.luminance());
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[test]
fn toolbar_and_panel_headers_fit_at_1280_and_1440() {
    type Case = (&'static str, fn(&mut App));
    let cases: [Case; 4] = [
        ("workbench", |_| {}),
        ("dirty", |a| {
            let _ = a.apply(&Action::Activate { name: "#1".into() });
        }),
        ("sorting", |a| {
            let _ = a.apply(&Action::MoveBefore {
                name: "#121".into(),
                before: "#0".into(),
            });
            let _ = a.apply(&Action::SortPreview);
        }),
        ("rail", |a| {
            let _ = a.apply(&Action::Navigation { nav: Nav::Rail });
        }),
    ];
    for (w, h) in [(1280.0_f32, 720.0_f32), (1440.0, 880.0)] {
        for (name, setup) in cases {
            let mut a = App::demo();
            setup(&mut a);
            let rail = a.settings.prefs.nav == Nav::Rail;
            let rt = runtime(a, (w, h));
            let win = [0.0, 0.0, w, h];
            let tb = rect(&rt, "toolbar");
            assert!(
                inside(tb, win),
                "{name} at {w}x{h}: toolbar {tb:?} exceeds {win:?}"
            );

            let mut siblings = vec![
                ("brand", rect(&rt, "brand")),
                ("list-select", rect(&rt, "list-select")),
                ("palette-open", rect(&rt, "palette-open")),
                ("play", rect(&rt, "play")),
            ];
            if !rail {
                siblings.push(("tabs", rect(&rt, "tabs")));
                siblings.push(("settings-open", rect(&rt, "settings-open")));
                for screen in Screen::TABS {
                    let key = &format!("tab-{}", screen.key());
                    assert!(
                        inside(rect(&rt, key), tb),
                        "{name} at {w}x{h}: {key} clipped out of toolbar"
                    );
                }
            } else {
                let rail_rect = rect(&rt, "rail");
                assert!(inside(rail_rect, win));
                let tabs = Screen::TABS.map(|s| format!("tab-{}", s.key()));
                for key in tabs.iter().map(String::as_str).chain(["settings-open"]) {
                    assert!(
                        inside(rect(&rt, key), rail_rect),
                        "{name} at {w}x{h}: {key} outside rail"
                    );
                }
            }
            for (k, r) in &siblings {
                assert!(
                    inside(*r, tb) && inside(*r, win),
                    "{name} at {w}x{h}: {k} ({r:?}) outside toolbar {tb:?}"
                );
            }
            assert_no_horizontal_overlap(&siblings, &format!("{name} toolbar {w}x{h}"));

            let ah = rect(&rt, "panel-active-header");
            let active_items = [
                ("active-count", rect(&rt, "active-count")),
                ("active-issues-group", rect(&rt, "active-issues-group")),
                ("undo", rect(&rt, "undo")),
                ("redo", rect(&rt, "redo")),
                ("sort", rect(&rt, "sort")),
                ("save", rect(&rt, "save")),
            ];
            for (k, r) in &active_items {
                assert!(
                    inside(*r, ah),
                    "{name} at {w}x{h}: {k} ({r:?}) outside active header {ah:?}"
                );
            }
            assert_no_horizontal_overlap(&active_items, &format!("{name} active header {w}x{h}"));

            let ih = rect(&rt, "panel-inactive-header");
            let inactive_items = [
                ("inactive-count", rect(&rt, "inactive-count")),
                ("filter", rect(&rt, "filter")),
            ];
            for (k, r) in &inactive_items {
                assert!(
                    inside(*r, ih),
                    "{name} at {w}x{h}: {k} ({r:?}) outside inactive header {ih:?}"
                );
            }
            assert_no_horizontal_overlap(
                &inactive_items,
                &format!("{name} inactive header {w}x{h}"),
            );
        }
    }
}

#[test]
fn workbench_density_meets_rimstack_targets_at_1440x880() {
    let rt = runtime(App::demo(), (1440.0, 880.0));
    let count_visible = |list_key: &str| -> usize {
        let view = rect(&rt, list_key);
        let keys: HashSet<String> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter(|e| {
                let r = e.rect;
                r[0] >= view[0] - 1.0
                    && r[0] + r[2] <= view[0] + view[2] + 1.0
                    && r[1] + r[3] > view[1] + 1.0
                    && r[1] < view[1] + view[3] - 1.0
            })
            .filter_map(|e| {
                let k = e.key?;
                let rest = k.strip_prefix("mod-")?;
                rest.chars().all(|c| c.is_ascii_digit()).then_some(k)
            })
            .collect();
        keys.len()
    };
    let inactive = count_visible("list-inactive");
    let active = count_visible("list-active");
    assert!(
        inactive >= 28,
        "expected >= 28 inactive rows visible at 1440x880, got {inactive}"
    );
    assert!(
        active >= 15,
        "expected >= 15 active rows visible at 1440x880, got {active}"
    );
}

#[test]
fn controls_live_next_to_what_they_act_on() {
    let rt = runtime(App::demo(), (1440.0, 880.0));
    let tb = rect(&rt, "toolbar");
    let ah = rect(&rt, "panel-active-header");
    for key in ["undo", "redo", "sort", "save"] {
        let r = rect(&rt, key);
        assert!(inside(r, ah), "{key} sits in the load-order header");
        assert!(!inside(r, tb), "{key} stays out of the global toolbar");
    }
    assert!(inside(rect(&rt, "play"), tb), "Play lives in the top bar");
}

#[test]
fn no_panel_editing_chrome_outside_customize_mode() {
    let mut rt = runtime(App::demo(), (1440.0, 880.0));
    let has_editing_chrome = |rt: &Runtime<App>| -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key)
            .filter(|k| {
                k == "customize-bar"
                    || k.starts_with("tray-")
                    || k.starts_with("preset-")
                    || k.ends_with("-grip")
                    || k.ends_with("-close")
                    || k.ends_with("-maximize")
            })
            .collect()
    };
    assert_eq!(
        has_editing_chrome(&rt),
        Vec::<String>::new(),
        "default workbench hides panel editing chrome"
    );
    let before = rt.state.layout.clone();
    rt.click("customize");
    rt.frame(2.0 / 60.0);
    assert!(rt.state.is_customizing());
    for key in [
        "customize-bar",
        "tray-swipe",
        "panel-inactive-grip",
        "panel-active-grip",
        "panel-details-grip",
        "panel-active-close",
        "panel-active-maximize",
    ] {
        assert!(rt.find(key).is_some(), "{key} shows in customize mode");
    }
    rt.click("customize-cancel");
    rt.frame(3.0 / 60.0);
    assert!(!rt.state.is_customizing());
    assert_eq!(rt.state.layout, before);
    assert_eq!(has_editing_chrome(&rt), Vec::<String>::new());
}

#[test]
fn play_is_primary_accent_and_details_tabs_do_not_truncate() {
    let k = Theme::built_in(ThemeName::default()).kit();
    // The shell is Atlas on every screen: on Mods, Play is its amber main action.
    let accent = Theme::built_in(ThemeName::default()).tokens().accent;
    for size in [(1440.0, 880.0), (1280.0, 720.0)] {
        let rt = runtime(App::demo(), size);
        let play = find(&rt, "play");
        assert!(
            approx_color(play.fill, accent),
            "Play at {size:?} uses the shell's accent: {:?} vs {accent:?}",
            play.fill,
        );
        for key in ["details-toggle", "sort", "save", "customize"] {
            let el = find(&rt, key);
            assert!(
                !approx_color(el.fill, k.c.bg_icon_button_contrast),
                "{key} at {size:?} must not use primary fill"
            );
        }
        let load_order_tab = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.text.as_deref() == Some("Load order"))
            .expect("Load order tab text rendered");
        assert!(
            !load_order_tab.text_cut,
            "Details 'Load order' tab must not truncate at {size:?}"
        );
    }
}

#[test]
fn built_in_themes_keep_wcag_contrast_on_selected_rows_and_submit_buttons() {
    for name in ThemeName::BUILT_IN {
        let theme = Theme::built_in(name);
        crate::theme::install(&theme, 1.0);
        let k = theme.kit();
        let sf = theme.surfaces();
        let selected_bg = over(ui::rows::selected_fill(&k), sf.win);
        let author_ratio = contrast(ui::rows::secondary(&k, true), selected_bg);
        assert!(
            author_ratio >= 4.5,
            "{name:?} selected author contrast {author_ratio:.2}:1 < 4.5:1"
        );
        for (label, bg) in [
            ("win", sf.win),
            ("panel", sf.panel),
            ("warning wash", over(k.c.warning.fg.alpha(0.06), sf.win)),
            ("error wash", over(k.c.danger.fg.alpha(0.10), sf.win)),
        ] {
            let ratio = contrast(ui::rows::secondary(&k, false), bg);
            assert!(
                ratio >= 4.5,
                "{name:?} unselected author on {label} contrast {ratio:.2}:1 < 4.5:1"
            );
        }
        let submit_ratio = contrast(k.c.submit_fg, k.c.bg_icon_button_contrast);
        assert!(
            submit_ratio >= 4.5,
            "{name:?} submit button contrast {submit_ratio:.2}:1 < 4.5:1"
        );
        for (label, bg) in [
            ("win", sf.win),
            ("chosen", sf.chosen),
            ("ctl_hi", sf.ctl_hi),
        ] {
            let ratio = contrast(k.c.text_accent, bg);
            assert!(
                ratio >= 4.5,
                "{name:?} text_accent on {label} contrast {ratio:.2}:1 < 4.5:1"
            );
        }
        let seg_danger = contrast(k.c.danger.fg, sf.seg);
        assert!(
            seg_danger >= 4.5,
            "{name:?} danger.fg on seg contrast {seg_danger:.2}:1 < 4.5:1"
        );
        for (label, bg) in [("win", sf.win), ("panel", sf.panel), ("seg", sf.seg)] {
            let ratio = contrast(k.c.info.fg, bg);
            assert!(
                ratio >= 4.5,
                "{name:?} info.fg on {label} contrast {ratio:.2}:1 < 4.5:1"
            );
        }
    }
}

#[test]
fn input_replay_fixes_hold() {
    // 1. Enter on Logs screen must never toggle or remove a mod.
    let mut a = App::demo();
    a.apply(&Action::LogsGenerate { lines: 500 }).unwrap();
    let mut rt = runtime(a, (1440.0, 880.0));
    assert_eq!(rt.state.screen, Screen::Logs);
    assert_eq!(rt.state.mods.changes(), 0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Default::default(),
    });
    rt.frame(2.0 / 60.0);
    assert_eq!(rt.state.mods.changes(), 0);

    // 2. Exact mod-name search in palette selects that mod instead of creating a list.
    let mut a = App::demo();
    for side in [Side::Active, Side::Inactive] {
        let uid = a.mods.list(side)[0];
        let name = a.mods.get(uid).unwrap().name.clone();
        let found = palette::matches(&a, &name);
        assert_eq!(
            found[0].run,
            Run::GoTo(uid),
            "exact match {name:?} ranks first"
        );
        a.apply(&Action::PaletteRun {
            query: name,
            at: None,
        })
        .unwrap();
        assert_eq!(a.selected, Some(uid));
        assert!(
            a.lists.kept.is_empty(),
            "exact mod match must not create a list"
        );
    }
}

#[test]
fn downloads_two_column_fit_and_slider_and_issues_reveal() {
    for (w, h) in [(1280.0_f32, 720.0_f32), (1440.0, 880.0)] {
        let mut a = App::demo();
        crate::downloads::scene(&mut a);
        let rt = runtime(a, (w, h));
        let top = rect(&rt, "downloads-top");
        let queue = rect(&rt, "downloads-queue");
        assert!(
            top[0] + top[2] <= queue[0] + 1.0,
            "Downloads {w}x{h} places Add stage beside Queue without overlap"
        );
    }

    let mut a = App::demo();
    a.apply(&Action::SettingsOpen).unwrap();
    a.apply(&Action::TextSize { scale: 0.75 }).unwrap();
    a.apply(&Action::SettingsPage {
        page: crate::settings_screen::Page::Appearance,
    })
    .unwrap();
    let rt = runtime(a, (1440.0, 880.0));
    assert!(rt.find("settings-text-slider").is_some());
    assert!(rt.find("settings-text-reset").is_some());

    // Moving a Loaders mod to the bottom and stepping issues reveals its row inside list-active.
    let mut a = App::demo();
    let active = a.mods.list(Side::Active).to_vec();
    let target_uid = active[0];
    let last = format!("#{}", active[active.len() - 1]);
    a.apply(&Action::MoveBefore {
        name: format!("#{target_uid}"),
        before: last,
    })
    .unwrap();
    let mut rt = runtime(a, (1440.0, 880.0));
    rt.click("issues-next");
    rt.frame(2.0 / 60.0);
    rt.settle_all();
    rt.frame(3.0 / 60.0);
    let view = rect(&rt, "list-active");
    let row = rect(&rt, &format!("mod-{target_uid}"));
    assert!(
        row[1] >= view[1] - 1.0 && row[1] + row[3] <= view[1] + view[3] + 1.0,
        "issues-next scrolls target row {row:?} into view {view:?}"
    );
}

#[test]
fn dependencies_density_lens_minimap_guard_and_inline_fixes() {
    use crate::deps::{DemoRoles, DepPrompt};
    use crate::workbench::DetailsTab;

    // 1. Density and width discipline with active + inactive dep cues at 1440x880 and 1280x720.
    let mut a = App::demo();
    let r = DemoRoles::for_mods(&a.mods).unwrap();
    a.apply(&Action::MoveBefore {
        name: format!("#{}", r.anchor_dependents[1]),
        before: format!("#{}", r.anchor_lib),
    })
    .unwrap();
    a.apply(&Action::Activate {
        name: format!("#{}", r.inact_clash),
    })
    .unwrap();
    a.apply(&Action::Select {
        name: format!("#{}", r.mid),
    })
    .unwrap();
    a.apply(&Action::DetailsTab {
        tab: DetailsTab::Order,
    })
    .unwrap();

    for (w, h) in [(1280.0_f32, 720.0_f32), (1440.0, 880.0)] {
        let rt = runtime(App::demo(), (w, h));
        if w >= 1440.0 {
            let count_in = |panel_key: &str| {
                let list = rect(&rt, panel_key);
                rt.elements()
                    .into_iter()
                    .filter(|e| {
                        !e.exiting
                            && e.key.as_deref().is_some_and(|k| {
                                k.starts_with("mod-") && k.matches('-').count() == 1
                            })
                            && inside(e.rect, list)
                    })
                    .count()
            };
            // The column headings take one compact row's worth of height.
            assert!(count_in("list-inactive") >= 27);
            assert!(count_in("list-active") >= 15);
        }
        let p_act = rect(&rt, "panel-active");
        let p_inact = rect(&rt, "panel-inactive");
        for e in rt.elements() {
            if !e.exiting
                && let Some(key) = e.key.as_deref()
                && key.ends_with("-dep")
            {
                // A row at or past the list's bottom edge (laid out ahead of scrolling) is
                // clipped by its scroll view: only the part that shows has to fit.
                let shown = |p: [f32; 4]| {
                    let edge = p[1] + p[3];
                    let top = e.rect[1].min(edge);
                    let bottom = (e.rect[1] + e.rect[3]).min(edge);
                    [e.rect[0], top, e.rect[2], (bottom - top).max(0.0)]
                };
                let fits_active = inside(shown(p_act), p_act) || inside(shown(p_inact), p_inact);
                assert!(
                    fits_active,
                    "{key} at {w}x{h} must fit inside panel: {:?}",
                    e.rect
                );
            }
        }
    }

    // 2. Selection lens pips, minimap ticks, and Anti-Flood (> 12 dependents wash suppression).
    let mut rt = runtime(a, (1440.0, 880.0));
    assert!(
        rt.find(&format!("mod-{}-rel", r.anchor_lib)).is_some(),
        "upstream requirement shows relation pip"
    );
    assert!(
        rt.find(&format!("mod-{}-rel", r.inact_clash)).is_some(),
        "incompatible peer shows relation pip"
    );
    assert!(
        rt.find("list-active-minimap").is_some(),
        "minimap track renders when selection has relations"
    );
    assert!(
        rt.find("list-active-tick-0").is_some(),
        "minimap renders relation tick(s)"
    );

    rt.state
        .apply(&Action::Select {
            name: format!("#{}", r.flood_lib),
        })
        .unwrap();
    rt.frame(2.0 / 60.0);
    assert!(rt.state.deps().suppress_downstream_wash(r.flood_lib));
    let mod20 = find(&rt, "mod-20");
    assert_eq!(
        mod20.fill.a, 0.0,
        "Anti-Flood suppresses downstream wash past 12 dependents"
    );

    // 3. Deactivate guard prompt & 1-click Undo through UI.
    rt.state
        .apply(&Action::Select {
            name: format!("#{}", r.anchor_lib),
        })
        .unwrap();
    rt.frame(3.0 / 60.0);
    rt.click("details-toggle");
    rt.frame(4.0 / 60.0);
    assert_eq!(
        rt.state.mods.place(r.anchor_lib).map(|(s, _)| s),
        Some(Side::Active),
        "guard prevents silent deactivation"
    );
    assert!(rt.find("dep-prompt").is_some());
    rt.click("dep-prompt-primary");
    rt.frame(5.0 / 60.0);
    assert_eq!(
        rt.state.mods.place(r.anchor_lib).map(|(s, _)| s),
        Some(Side::Inactive)
    );
    rt.click("undo");
    rt.frame(6.0 / 60.0);
    assert_eq!(
        rt.state.mods.place(r.anchor_lib).map(|(s, _)| s),
        Some(Side::Active)
    );

    // 4. Inline fix inside Details -> Load order resolves inactive requirement.
    let mut b = App::demo();
    b.apply(&Action::Activate {
        name: format!("#{}", r.inact_chain_top),
    })
    .unwrap();
    b.apply(&Action::DetailsTab {
        tab: DetailsTab::Order,
    })
    .unwrap();
    assert!(matches!(
        b.dep_prompt,
        Some(DepPrompt::NeedsInactive { .. })
    ));
    let mut rt_fix = runtime(b, (1440.0, 880.0));
    assert!(rt_fix.find("dep-req-0-fix").is_some());
    rt_fix.click("dep-req-0-fix");
    rt_fix.frame(2.0 / 60.0);
    assert_eq!(
        rt_fix.state.deps().of(r.inact_chain_top).inactive_req_count,
        0
    );
}

/// The Saves screen at the smallest window: every tab still in the toolbar, the list and the
/// comparison side by side, and "use this save's mods" on screen.
#[test]
fn saves_fit_the_smallest_window() {
    let (w, h) = (900.0_f32, 560.0_f32);
    let mut a = App::demo();
    a.apply(&Action::SavesSelect {
        name: "Ashfall Outpost".into(),
    })
    .unwrap();
    let rt = runtime(a, (w, h));
    let win = [0.0, 0.0, w, h];
    let tb = rect(&rt, "toolbar");
    let mut siblings = vec![
        ("brand", rect(&rt, "brand")),
        ("list-select", rect(&rt, "list-select")),
        ("palette-open", rect(&rt, "palette-open")),
        ("play", rect(&rt, "play")),
    ];
    // The screens are on the rail (the default): every one in the window, and the toolbar's
    // own controls, Play last, still inside it.
    let rail = rect(&rt, "rail");
    for screen in Screen::TABS {
        let key = format!("tab-{}", screen.key());
        assert!(
            inside(rect(&rt, &key), rail),
            "{key} clipped out of the rail"
        );
    }
    assert!(inside(rail, win), "rail {rail:?} outside the window");
    assert!(
        inside(rect(&rt, "play"), tb),
        "Play clipped out of the toolbar"
    );
    siblings.retain(|(_, r)| r[2] > 0.0);
    assert_no_horizontal_overlap(&siblings, "saves toolbar at 900x560");
    let list = rect(&rt, "saves-list-side");
    let compare = rect(&rt, "saves-compare");
    assert!(inside(list, win) && inside(compare, win));
    assert!(
        list[0] + list[2] <= compare[0] + 0.5,
        "list {list:?} overlaps {compare:?}"
    );
    assert!(inside(rect(&rt, "saves-use-list"), compare));
    assert!(inside(rect(&rt, "saves-item-2"), list));
}

/// The survey at 900 px wide: every choice of a row, the footer and the "Show all" bar sit inside
/// the panel, and a row's three choices don't overlap.
#[test]
fn the_survey_fits_900_px() {
    let (w, h) = (900.0_f32, 700.0_f32);
    let mut a = App::demo();
    a.apply(&Action::ReportsAsk { on: true }).unwrap();
    let uids: Vec<u32> = a.mods.list(Side::Active)[..20].to_vec();
    a.sessions.prompt = Some(crate::session::Session {
        time: 10,
        ids: uids
            .iter()
            .map(|&u| crate::model::rule_key(a.mods.get(u).unwrap()))
            .collect(),
        ended: 100,
        game: "1.6".into(),
        before_time: 5,
        ..Default::default()
    });
    a.apply(&Action::SurveyOpen).unwrap();
    let rt = runtime(a, (w, h));
    let panel = rect(&rt, "survey");
    assert!(inside(panel, [0.0, 0.0, w, h]), "panel {panel:?}");
    for key in [
        "survey-title",
        "survey-more",
        "survey-show-all",
        "survey-footer",
        "survey-review",
        "survey-cancel",
    ] {
        assert!(
            inside(rect(&rt, key), panel),
            "{key} clipped out of the survey"
        );
    }
    let first = crate::session::rows(&rt.state)[0].uid;
    let choices: Vec<(&str, [f32; 4])> = ["worked", "didnt", "unknown"]
        .into_iter()
        .map(|c| {
            let key: &'static str = Box::leak(format!("survey-row-{first}-{c}").into_boxed_str());
            (key, rect(&rt, key))
        })
        .collect();
    let row = rect(&rt, &format!("survey-row-{first}"));
    for (key, r) in &choices {
        assert!(
            inside(*r, row),
            "{key} {r:?} clipped out of its row {row:?} panel {panel:?}"
        );
    }
    assert_no_horizontal_overlap(&choices, "survey choices at 900 px");
}

/// Down picks the next save and Enter uses its mods; nothing else on the Saves screen edits
/// the load order.
#[test]
fn saves_keys_pick_a_save_and_use_its_mods() {
    let mut a = App::demo();
    a.apply(&Action::Screen {
        screen: Screen::Saves,
    })
    .unwrap();
    let mut rt = runtime(a, (1440.0, 880.0));
    rt.on_key = Some(ui::on_key);
    assert_eq!(rt.state.saves.chosen().unwrap().name, "Hollow Creek");
    for _ in 0..2 {
        rt.key(KeyEvent {
            key: Key::Down,
            mods: Default::default(),
        });
        rt.frame(2.0 / 60.0);
    }
    assert_eq!(rt.state.saves.chosen().unwrap().name, "Ashfall Outpost");
    assert_eq!(rt.state.mods.changes(), 0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Default::default(),
    });
    rt.frame(2.0 / 60.0);
    assert!(rt.state.mods.changes() > 0, "{}", rt.state.notice);
    assert_eq!(rt.state.screen, Screen::Mods);
}

/// The write path (`mod_settings/write.rs`) is the only code in `src/` that creates, replaces or
/// removes a file in the game's `Config` folder; `ModsConfig.xml` goes through core's
/// `modsconfig::write`. A writer call within a few lines of the word `Config` anywhere else
/// (test code excluded: it works in temp dirs) fails, so a new writer has to go through
/// `Change`, with its backup, journal and take-back.
#[test]
fn only_the_write_path_touches_config() {
    const WRITERS: [&str; 6] = [
        "fs::write(",
        "File::create(",
        "rename(",
        "remove_file(",
        "fs::copy(",
        "OpenOptions::new(",
    ];
    fn rust_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                rust_files(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() > 50, "the walk found the sources");
    let mut found = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let in_tests = relative.contains("tests") || relative.ends_with("design_tests.rs");
        if relative == "mod_settings/write.rs" || in_tests {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let code = text.split("#[cfg(test)]").next().unwrap();
        let lines: Vec<&str> = code.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            if line.trim_start().starts_with("//") || !WRITERS.iter().any(|w| line.contains(w)) {
                continue;
            }
            let near = lines[at.saturating_sub(4)..(at + 2).min(lines.len())].join("\n");
            if near.contains("Config") {
                found.push(format!("{relative}:{}: {}", at + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "these write near \"Config\" outside mod_settings/write.rs:\n{}",
        found.join("\n")
    );
}

fn hub_app() -> App {
    let mut a = App::demo();
    crate::hub::made_up_feed(&mut a, crate::launches::now());
    a.apply(&Action::Screen {
        screen: Screen::Hub,
    })
    .unwrap();
    a.apply(&Action::HubScope {
        scope: crate::hub::view::Scope::Installed,
    })
    .unwrap();
    a
}

/// Where a key is laid out, if it is: the Hub's list builds only the rows it shows.
fn laid_out(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .map(|e| e.rect)
}

/// The rows of the feed that are laid out, with their items.
fn hub_rows(rt: &Runtime<App>) -> Vec<(String, [f32; 4], bool)> {
    let feed = crate::hub::view::feed(&rt.state);
    feed.lines
        .iter()
        .filter_map(|line| match line {
            crate::hub::view::Line::Item(i) => Some(&rt.state.hub.items[*i]),
            _ => None,
        })
        .filter_map(|item| {
            let key = format!("hub-row-{}", ui::hub::hash(&item.id));
            laid_out(rt, &key).map(|r| (key, r, item.body().is_empty()))
        })
        .collect()
}

/// A row is a few lines, not a card: closed, it is at most about 120 points tall, and one with
/// no note is shorter than 60, so a screenful holds many.
#[test]
fn hub_rows_stay_dense() {
    let rt = runtime(hub_app(), (900.0, 700.0));
    let rows = hub_rows(&rt);
    for (key, r, no_note) in &rows {
        let limit = if *no_note { 60.0 } else { 120.0 };
        assert!(r[3] <= limit, "{key} is {} tall", r[3]);
    }
    assert!(rows.len() >= 4, "{} rows laid out", rows.len());
}

/// Nothing in the Hub is clipped or overlapping at 900 points wide, closed or with a note open,
/// and the list scrolls inside the window rather than growing past it.
#[test]
fn hub_fits_at_900_wide_and_beside_details() {
    for details in [false, true] {
        let mut a = hub_app();
        a.apply(&Action::HubMore {
            id: "steam:1:1".into(),
            open: true,
        })
        .unwrap();
        if details {
            a.apply(&Action::Open {
                panel: crate::layout::Panel::Details,
            })
            .unwrap();
        }
        let rt = runtime(a, (900.0, 700.0));
        let list = rect(&rt, "hub-list");
        let win = [0.0, 0.0, 900.0, 700.0];
        assert!(inside(list, win), "{list:?}");
        let rows = hub_rows(&rt);
        assert!(rows.len() >= 4, "{} rows laid out", rows.len());
        for (key, row, _) in &rows {
            // Rows past the list's edge are scrolled out; across, each sits inside it.
            assert!(
                row[0] >= list[0] - 0.5 && row[0] + row[2] <= list[0] + list[2] + 0.5,
                "{key} {row:?} outside {list:?} across"
            );
            for part in ["source", "when", "title", "menu"] {
                let r = rect(&rt, &format!("{key}-{part}"));
                assert!(inside(r, *row), "{key}-{part} {r:?} outside {row:?}");
            }
        }
        // It scrolls: the rows are taller together than the list that shows them.
        let all = rect(&rt, "hub-rows");
        assert!(
            all[3] > list[3],
            "{all:?} fits in {list:?}: nothing to scroll"
        );
        let header = rect(&rt, "hub-header");
        for key in ["hub-mark-all", "hub-filters", "hub-summary"] {
            assert!(inside(rect(&rt, key), header), "{key} outside the header");
        }
    }
}

/// The source badges and the unread dot read in every built-in theme.
#[test]
fn hub_badges_and_the_unread_dot_keep_contrast_in_every_theme() {
    for name in ThemeName::BUILT_IN {
        let theme = Theme::built_in(name);
        crate::theme::install(&theme, 1.0);
        let k = theme.kit();
        let sf = theme.surfaces();
        for source in ui::hub::SOURCES {
            let hue = ui::panels::source_hue(source);
            let fill = over(hue.alpha(ui::hub::BADGE_TINT), sf.win);
            let ink = k.c.text_strong;
            let ratio = contrast(ink, over(fill, sf.win));
            assert!(
                ratio >= 4.5,
                "{name:?} {source:?} badge contrast {ratio:.2}:1 < 4.5:1"
            );
        }
        let dot = contrast(k.c.bg_accent, sf.win);
        assert!(dot >= 3.0, "{name:?} unread dot {dot:.2}:1 < 3:1");
        for (label, ink) in [("muted", k.c.text_muted), ("base", k.c.text_base)] {
            let ratio = contrast(ink, sf.win);
            assert!(ratio >= 4.5, "{name:?} {label} text {ratio:.2}:1 < 4.5:1");
        }
    }
}

/// A long note in Korean (wide characters) and a larger text size fit their rows beside Details.
#[test]
fn hub_long_wide_notes_fit_their_rows_at_any_text_size() {
    let korean = "수정 사항: 가축을 징집할 때 발생하던 충돌을 고쳤습니다. 설정 페이지가 다시 시작한 뒤에도 값을 기억하며, 새 탭은 마지막 위치를 기억합니다. 로그를 보내 주신 모든 분께 감사드립니다. 알려진 문제: 작은 글자 크기에서 새 기즈모의 툴팁이 잘립니다. ".repeat(3);
    for scale in [1.0_f32, 1.5] {
        let mut a = hub_app();
        a.hub.items[0].body = korean.clone();
        a.hub.items[0].title = "충돌 수정".into();
        a.hub.touch();
        a.settings.prefs.text_scale = scale;
        let first = a.hub.items[0].id.clone();
        a.apply(&Action::HubMore {
            id: first.clone(),
            open: true,
        })
        .unwrap();
        a.apply(&Action::Open {
            panel: crate::layout::Panel::Details,
        })
        .unwrap();
        let rt = runtime(a, (900.0, 1600.0));
        let key = format!("hub-row-{}", ui::hub::hash(&first));
        let row = rect(&rt, &key);
        let body = rect(&rt, &format!("{key}-body"));
        assert!(
            body[1] + body[3] <= row[1] + row[3] + 0.5,
            "scale {scale}: note {body:?} spills out of its row {row:?}"
        );
        let more = rect(&rt, &format!("{key}-more"));
        assert!(
            inside(more, row),
            "scale {scale}: Show less {more:?} outside {row:?}"
        );
    }
}

/// Panel titles and the Details tabs are never cut at the smallest window; other things in the
/// header (the filter box, column headings) give way first.
#[test]
fn panel_titles_and_tabs_are_whole_at_900_px() {
    use crate::layout::Panel;
    let pills = Action::Filter {
        text: "is:workshop has:code !is:outdated older:1 weapons".into(),
    };
    let states: [(&str, Vec<Action>); 3] = [
        ("workbench", vec![]),
        ("filter pills", vec![pills.clone()]),
        (
            "filter pills, Inactive closed",
            vec![
                Action::Close {
                    panel: Panel::Inactive,
                },
                pills,
            ],
        ),
    ];
    for (name, actions) in states {
        let mut app = App::demo();
        for a in &actions {
            app.apply(a).unwrap();
        }
        let rt = runtime(app, (900.0, 800.0));
        let cut: Vec<String> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.text_cut)
            .map(|e| format!("{:?} {:?}", e.key, e.text))
            .collect();
        let bad: Vec<&String> = cut
            .iter()
            .filter(|c| {
                [
                    "Inactive",
                    "Load order",
                    "Details",
                    "About",
                    "Files",
                    "Settings",
                    "Version",
                ]
                .iter()
                .any(|t| c.contains(&format!("Some(\"{t}\")")))
                    || c.contains("Filter")
            })
            .collect();
        assert!(bad.is_empty(), "{name}: cut text {bad:?}\nall: {cut:?}");
    }
}

/// At 900 px a failed download says why in full (it wraps), and plain downloads carry no
/// "Download" chip taking room from it.
#[test]
fn download_rows_show_their_error_and_no_plain_chip_at_900_px() {
    let mut a = App::demo();
    crate::downloads::scene(&mut a);
    a.apply(&Action::Screen {
        screen: Screen::Downloads,
    })
    .unwrap();
    let rt = runtime(a, (900.0, 800.0));
    let lines: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("download-") && k.ends_with("-line"))
        })
        .collect();
    assert!(!lines.is_empty(), "queue rows laid out");
    for l in &lines {
        assert!(!l.text_cut, "{:?} {:?} is cut", l.key, l.text);
    }
    assert!(
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .all(|e| e.text.as_deref() != Some("Download")
                || e.key.as_deref().is_some_and(|k| !k.ends_with("-kind"))),
        "a plain download row still has its chip"
    );
}

/// Helper text and the off state of a switch read in every built-in theme, and the chosen
/// segment, the chosen pill and a typed value stand apart from what sits beside them.
#[test]
fn faint_text_switches_segments_and_placeholders_keep_contrast_in_every_theme() {
    for name in ThemeName::BUILT_IN {
        let theme = Theme::built_in(name);
        crate::theme::install(&theme, 1.0);
        let k = theme.kit();
        let sf = theme.surfaces();
        for (label, bg) in [("win", sf.win), ("panel", sf.panel), ("seg", sf.seg)] {
            for (what, fg) in [("text_faint", k.c.text_faint), ("text_weak", k.c.text_weak)] {
                let ratio = contrast(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{name:?} {what} on {label} contrast {ratio:.2}:1 < 4.5:1"
                );
            }
        }
        // A switch that is off: its track against the page, and its knob against the track.
        for (label, bg) in [("win", sf.win), ("panel", sf.panel)] {
            if theme.is_dark() && !theme.high_contrast {
                continue;
            }
            let track = contrast(k.c.layer_04, bg);
            assert!(
                track >= 3.0,
                "{name:?} off switch track on {label} contrast {track:.2}:1 < 3:1"
            );
        }
        let knob = contrast(k.c.knob, k.c.layer_04);
        assert!(
            knob >= 1.5,
            "{name:?} off switch knob on its track contrast {knob:.2}:1 < 1.5:1"
        );
        // A placeholder reads as a hint, not a value: clearly dimmer than typed text.
        let (hint, value) = (
            contrast(k.c.text_weak, sf.win),
            contrast(k.c.text_strong, sf.win),
        );
        assert!(
            value / hint >= 1.25,
            "{name:?} placeholder {hint:.2}:1 too close to a value {value:.2}:1"
        );
        // The chosen segment (window colour with a strong edge) against the groove it sits in,
        // and the chosen pill against an unchosen one.
        let seg = contrast(k.c.bg_base, k.c.layer_01);
        if theme.high_contrast {
            assert!(
                seg >= 2.0,
                "{name:?} chosen segment vs its groove {seg:.2}:1 < 2:1"
            );
            let pill = contrast(k.c.layer_02, sf.win);
            assert!(
                pill >= 1.5,
                "{name:?} chosen pill vs the page {pill:.2}:1 < 1.5:1"
            );
            let (muted, faint) = (
                contrast(k.c.text_muted, sf.win),
                contrast(k.c.text_faint, sf.win),
            );
            assert!(
                muted / faint >= 1.1,
                "{name:?} description {faint:.2}:1 too close to label {muted:.2}:1"
            );
        }
    }
}

/// Errors and Raw log each fit at 900 px without overlapping controls.
#[test]
fn logs_fit_900_px() {
    let (w, h) = (900.0_f32, 700.0_f32);
    let mut a = App::demo();
    a.apply(&Action::LogsGenerate { lines: 400 }).unwrap();
    a.apply(&Action::LogsSelectGroup { at: 1 }).unwrap();
    a.apply(&Action::Screen {
        screen: Screen::Logs,
    })
    .unwrap();
    a.apply(&Action::LogsPage {
        page: crate::logs::Page::Errors,
    })
    .unwrap();
    let mut rt = runtime(a, (w, h));
    let window = [0.0, 0.0, w, h];
    let groups = rect(&rt, "logs-groups-side");
    let problem = rect(&rt, "logs-problem");
    for r in [groups, problem] {
        assert!(inside(r, window) && r[2] >= 100.0, "{r:?}");
    }
    assert!(
        groups[0] + groups[2] <= problem[0] + 0.5 || groups[1] + groups[3] <= problem[1] + 0.5,
        "overlap: {groups:?} {problem:?}"
    );
    rt.update(|s, _| {
        s.apply(&Action::LogsPage {
            page: crate::logs::Page::Raw,
        })
        .unwrap();
    });
    rt.frame(2.0 / 60.0);
    let keys = [
        "logs-right",
        "logs-filter-bar",
        "logs-filter",
        "logs-wrap-lines",
        "logs-lines",
        "logs-detail",
    ];
    for key in keys {
        let r = rect(&rt, key);
        assert!(inside(r, window), "{key} {r:?} leaves the window");
        assert!(r[2] >= 100.0, "{key} {r:?} is squeezed");
    }
    assert!(rect(&rt, "logs-right")[2] >= 300.0, "the log is too narrow");
    let bar = rect(&rt, "logs-filter-bar");
    for key in ["logs-filter", "logs-wrap-lines"] {
        assert!(inside(rect(&rt, key), bar), "{key} outside the filter bar");
    }
    assert_no_horizontal_overlap(
        &[
            ("filter", rect(&rt, "logs-filter")),
            ("wrap", rect(&rt, "logs-wrap-lines")),
        ],
        "logs filter bar at 900 px",
    );
    // Stacked in the log's column, in order, none on another.
    let right = rect(&rt, "logs-right");
    let mut y = bar[1] + bar[3];
    for key in ["logs-lines", "logs-detail"] {
        let r = rect(&rt, key);
        assert!(inside(r, right), "{key} {r:?} outside the log column");
        assert!(r[1] >= y - 0.5, "{key} {r:?} overlaps what is above it");
        y = r[1] + r[3];
    }
}

/// Details > Settings at 900 px: the panel is narrow, so each setting's control goes under its
/// name, and nothing leaves the panel or lands on the text above it.
#[test]
fn details_settings_stack_at_900_px() {
    use crate::workbench::DetailsTab;
    let mut a = App::demo();
    a.apply(&Action::ModSettingsScan).unwrap();
    a.apply(&Action::Screen {
        screen: Screen::Mods,
    })
    .unwrap();
    a.layout.restore();
    let uid = a.mods.list(Side::Active)[1];
    a.apply(&Action::Select {
        name: format!("#{uid}"),
    })
    .unwrap();
    a.apply(&Action::DetailsTab {
        tab: DetailsTab::Settings,
    })
    .unwrap();
    let mut rt = runtime(a, (900.0, 800.0));
    // The scan and the file's read land on threads; the narrow layout needs a frame after.
    for i in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(2.0 + f64::from(i) / 60.0);
        rt.settle_all();
        if rt.find("details-settings-editor-rows").is_some() {
            break;
        }
    }
    rt.frame(10.0);
    rt.settle_all();
    rt.frame(11.0);
    let panel = rect(&rt, "panel-details");
    let all = rt.elements();
    let named = |key: &str| {
        all.iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    };
    let rows: Vec<_> = all
        .iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| {
            e.key
                .as_deref()?
                .strip_prefix("details-settings-editor-row-")
        })
        .collect();
    assert!(!rows.is_empty(), "the made-up mod shows settings");
    for path in rows {
        let row = named(&format!("details-settings-editor-row-{path}")).unwrap();
        // Sideways only: a list scrolls, so a row may run past the panel's foot.
        assert!(
            row[0] >= panel[0] - 0.5 && row[0] + row[2] <= panel[0] + panel[2] + 0.5,
            "{path} {row:?} leaves the panel"
        );
        let set = format!("details-settings-editor-set-{path}");
        // Group and list headings have no control.
        let Some(control) = named(&set) else { continue };
        assert!(inside(control, row), "{set} {control:?} outside {row:?}");
        assert!(control[2] >= 100.0, "{set} {control:?} is squeezed");
        // Under the name and the default, not beside them.
        for above in ["default", "explain"] {
            if let Some(r) = named(&format!("details-settings-editor-{above}-{path}")) {
                assert!(
                    control[1] >= r[1] + r[3] - 0.5,
                    "{set} {control:?} sits on its {above} {r:?}"
                );
            }
        }
    }
}

/// The Stats screen in the smallest window (900 x 560): the rail still holds every screen above
/// Settings, nothing runs past the window's sides, and the cards and panels don't overlap whether
/// they sit side by side or wrap under each other.
#[test]
fn stats_fit_900_px() {
    let (w, h) = (900.0_f32, 560.0_f32);
    let mut a = App::demo();
    a.apply(&Action::Screen {
        screen: Screen::Stats,
    })
    .unwrap();
    let rt = runtime(a, (w, h));
    // The rail: the last tab and Settings end above the status bar.
    let status = 24.0;
    for key in ["tab-stats", "tab-mod-settings", "settings-open"] {
        let r = rect(&rt, key);
        assert!(
            r[1] + r[3] <= h - status + 0.5,
            "{key} {r:?} runs under the status bar"
        );
    }
    let keys = [
        "stats-header",
        "stats-cards",
        "stats-hours",
        "stats-worlds-count",
        "stats-unused-count",
        "stats-worlds",
        "stats-detail",
        "stats-top-mods",
        "stats-unused",
    ];
    for key in keys {
        let r = rect(&rt, key);
        assert!(
            r[0] >= -0.5 && r[0] + r[2] <= w + 0.5,
            "{key} {r:?} leaves the window's width"
        );
        assert!(r[2] >= 150.0, "{key} {r:?} is squeezed");
    }
    let apart = |a: [f32; 4], b: [f32; 4]| {
        a[0] + a[2] <= b[0] + 0.5
            || b[0] + b[2] <= a[0] + 0.5
            || a[1] + a[3] <= b[1] + 0.5
            || b[1] + b[3] <= a[1] + 0.5
    };
    for pair in [
        ("stats-hours", "stats-worlds-count"),
        ("stats-worlds-count", "stats-unused-count"),
        ("stats-worlds", "stats-detail"),
        ("stats-top-mods", "stats-unused"),
    ] {
        let (a, b) = (rect(&rt, pair.0), rect(&rt, pair.1));
        assert!(apart(a, b), "{} {a:?} overlaps {} {b:?}", pair.0, pair.1);
    }
    // The header's controls stay in the header.
    let header = rect(&rt, "stats-header");
    for key in ["stats-summary", "stats-show-excluded", "stats-read"] {
        assert!(inside(rect(&rt, key), header), "{key} outside the header");
    }
}

#[test]
fn timelapse_playback_range_and_export_stay_above_the_status_bar() {
    for size in [(900.0, 560.0), (1550.0, 720.0), (1920.0, 1080.0)] {
        let mut a = App::demo();
        a.mod_settings.own = Some(std::env::temp_dir().join(format!(
            "rimhub-design-map-{}-{}",
            size.0,
            std::process::id()
        )));
        assert!(crate::timelapse::editor::made_up_project(&mut a, 12));
        let rt = runtime(a, size);
        let viewport = [0.0, 40.0, size.0, size.1 - 64.0];
        for key in [
            "timelapse-preview",
            "timelapse-transport",
            "timelapse-scrub",
            "timelapse-filmstrip",
            "timelapse-range-card",
            "timelapse-export-card",
            "timelapse-export-go",
        ] {
            let r = rect(&rt, key);
            assert!(inside(r, viewport), "{size:?}: {key} {r:?}");
        }
    }
}

#[test]
fn the_timelapse_editor_fits_900_px_in_every_theme_and_every_control_is_keyed() {
    use crate::theme::ThemeName;
    for theme in [
        ThemeName::Midnight,
        ThemeName::RimhubLight,
        ThemeName::Contrast,
    ] {
        let mut a = App::demo();
        a.mod_settings.own = Some(std::env::temp_dir().join(format!(
            "rimhub-design-timelapse-{theme:?}-{}",
            std::process::id()
        )));
        assert!(crate::timelapse::editor::made_up_project(&mut a, 12));
        a.settings.prefs.theme = theme;
        let size = (900.0, 1500.0);
        let rt = runtime(a, size);
        let column = rect(&rt, "timelapse-editor-column");
        assert!(
            column[0] >= -0.5 && column[0] + column[2] <= size.0 + 0.5,
            "{theme:?}: {column:?}"
        );
        for key in [
            "timelapse-back",
            "timelapse-preview",
            "timelapse-play",
            "timelapse-step-prev",
            "timelapse-step-next",
            "timelapse-loop",
            "timelapse-scrub",
            "timelapse-strip",
            "timelapse-leave-out",
            "timelapse-range",
            "timelapse-from-here",
            "timelapse-to-here",
            "timelapse-fps-less",
            "timelapse-nth-more",
            "timelapse-hold-more",
            "timelapse-render-preset-share",
            "timelapse-size-1080",
            "timelapse-fit-cover",
            "timelapse-date",
            "timelapse-name",
            "timelapse-style-plaque",
            "timelapse-text-size-more",
            "timelapse-zoom-more",
            "timelapse-crop",
            "timelapse-export-format-mp4",
            "timelapse-export-format-gif",
            "timelapse-export-choose-folder",
            "timelapse-export-folder",
            "timelapse-ffmpeg-find",
            "timelapse-export-go",
        ] {
            let info = find(&rt, key);
            let r = info.rect;
            assert!(
                r[0] >= -0.5 && r[0] + r[2] <= size.0 + 0.5 && r[2] > 0.0 && r[3] > 0.0,
                "{theme:?}: {key} {r:?}"
            );
        }
        // Nothing in the side column is clipped by the card around it.
        let card = rect(&rt, "timelapse-video-card");
        for key in ["timelapse-fps", "timelapse-nth", "timelapse-size-1080"] {
            assert!(inside(rect(&rt, key), card), "{theme:?}: {key}");
        }
        let export = rect(&rt, "timelapse-export-card");
        for key in [
            "timelapse-export-format-webm",
            "timelapse-export-choose-folder",
            "timelapse-ffmpeg-find",
            "timelapse-export-go",
        ] {
            assert!(inside(rect(&rt, key), export), "{theme:?}: {key}");
        }
        // The transport row doesn't run past the main column.
        let main = rect(&rt, "timelapse-editor-main");
        assert!(inside(rect(&rt, "timelapse-transport"), main), "{theme:?}");
    }
}
/// Every tour step's callout (and its lit cut-out) stays inside the window, at the smallest
/// window and at a normal one, and in every theme.
#[test]
fn tour_callouts_stay_inside_the_window() {
    for size in [(900.0, 560.0), (1440.0, 880.0)] {
        for theme in [
            ThemeName::Midnight,
            ThemeName::Daylight,
            ThemeName::Contrast,
        ] {
            for at in 0..crate::tour::STEPS.len() {
                let mut a = App::demo();
                a.settings.prefs.theme = theme;
                a.apply(&Action::TourStart).unwrap();
                a.apply(&Action::TourStep { to: at }).unwrap();
                let mut rt = runtime(a, size);
                for n in 2..6 {
                    rt.frame(n as f64 / 60.0);
                }
                let window = [0.0, 0.0, size.0, size.1];
                let callout = rect(&rt, "tour-dialog");
                assert!(
                    inside(callout, window),
                    "step {at} at {size:?}: callout {callout:?} leaves the window"
                );
                for key in ["tour-title", "tour-body", "tour-dots"] {
                    assert!(
                        inside(rect(&rt, key), callout),
                        "step {at} at {size:?}: {key} spills out of the callout"
                    );
                }
                let buttons = if at + 1 == crate::tour::STEPS.len() {
                    "tour-done"
                } else {
                    "tour-next"
                };
                assert!(inside(rect(&rt, buttons), callout), "step {at}: {buttons}");
                if let Some(lit) = rt
                    .elements()
                    .into_iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some("tour-highlight"))
                {
                    assert!(
                        inside(lit.rect, window),
                        "step {at} at {size:?}: cut-out {:?} leaves the window",
                        lit.rect
                    );
                }
            }
        }
    }
}

/// A step whose anchor isn't on screen shows centred, with nothing lit.
#[test]
fn a_tour_step_with_no_anchor_centres_without_a_highlight() {
    let mut a = App::demo();
    a.apply(&Action::TourStart).unwrap();
    // Navigation as tabs: the rail isn't drawn, and the Customize step's panel is on a screen
    // the tour never visits; closing the load order's panel removes that step's anchor.
    a.apply(&Action::Close {
        panel: crate::layout::Panel::Active,
    })
    .unwrap();
    a.apply(&Action::TourStep { to: 1 }).unwrap();
    let mut rt = runtime(a, (1440.0, 880.0));
    for n in 2..6 {
        rt.frame(n as f64 / 60.0);
    }
    assert!(rt.state.tour.target().is_none());
    assert!(
        !rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("tour-highlight"))
    );
    let callout = rect(&rt, "tour-dialog");
    let centre = callout[0] + callout[2] / 2.0;
    assert!((centre - 720.0).abs() < 2.0, "centred, at {centre}");
}

/// The assistant at 900 points wide, in a light, a dark and the high-contrast theme: its setup
/// cards, consent card and chat with a proposal keep inside the window, the proposal's buttons
/// stay inside their card, and the text it uses keeps its contrast.
#[test]
fn the_assistant_fits_900_px_and_keeps_contrast_in_three_themes() {
    use crate::assistant::chat;
    for name in [
        ThemeName::Midnight,
        ThemeName::Daylight,
        ThemeName::Contrast,
    ] {
        let theme = Theme::built_in(name);
        crate::theme::install(&theme, 1.0);
        let (k, sf) = (theme.kit(), theme.surfaces());
        for (label, ink) in [
            ("muted", k.c.text_muted),
            ("base", k.c.text_base),
            ("strong", k.c.text_strong),
            ("warning", k.c.warning.fg),
            ("success", k.c.success.fg),
        ] {
            let ratio = contrast(ink, sf.win);
            assert!(ratio >= 4.5, "{name:?} {label} {ratio:.2}:1 < 4.5:1");
        }
        let (w, h) = (900.0_f32, 640.0_f32);
        let window = [0.0, 0.0, w, h];
        for view in ["chat", "setup", "consent"] {
            let mut a = App::demo();
            a.apply(&Action::ThemeSet { theme: name }).unwrap();
            match view {
                "chat" => chat::made_up(&mut a, true),
                "consent" => {
                    a.settings.prefs.assistant.backend =
                        Some(crate::assistant::openai::Backend::OpenRouter);
                    a.apply(&Action::AssistantPreview { show: true }).unwrap();
                }
                _ => {}
            }
            a.apply(&Action::Open {
                panel: crate::layout::Panel::Assistant,
            })
            .unwrap();
            a.apply(&Action::Maximize {
                panel: crate::layout::Panel::Assistant,
            })
            .unwrap();
            let rt = runtime(a, (w, h));
            let page = rect(&rt, "assistant");
            assert!(inside(page, window), "{name:?} {view}: {page:?}");
            let keys: &[&str] = match view {
                "chat" => &[
                    "assistant-bar",
                    "assistant-model",
                    "assistant-usage",
                    "assistant-transcript",
                    "assistant-compose",
                    "assistant-input",
                    "assistant-send",
                    "assistant-proposal-1",
                    "assistant-approve-1",
                    "assistant-dismiss-1",
                    "assistant-view-1",
                    "assistant-proposal-2",
                    "assistant-approve-2",
                ],
                "setup" => &[
                    "assistant-setup",
                    "assistant-use-openrouter",
                    "assistant-use-custom",
                ],
                _ => &[
                    "assistant-consent",
                    "assistant-allow",
                    "assistant-sent",
                    "assistant-preview",
                ],
            };
            for key in keys {
                let r = rect(&rt, key);
                assert!(
                    inside(r, window),
                    "{name:?} {view}: {key} {r:?} leaves the window"
                );
            }
            if view == "chat" {
                for id in [1, 2] {
                    let card = rect(&rt, &format!("assistant-proposal-{id}"));
                    for part in ["approve", "view"] {
                        let r = rect(&rt, &format!("assistant-{part}-{id}"));
                        assert!(
                            inside(r, card),
                            "{name:?}: {part}-{id} {r:?} outside {card:?}"
                        );
                    }
                }
                assert_no_horizontal_overlap(
                    &[
                        ("model", rect(&rt, "assistant-model")),
                        ("usage", rect(&rt, "assistant-usage")),
                    ],
                    "assistant bar",
                );
                let (input, send) = (rect(&rt, "assistant-input"), rect(&rt, "assistant-send"));
                assert!(input[0] + input[2] <= send[0] + 0.5, "the box overlaps Ask");
            }
        }
    }
    crate::theme::install(&Theme::built_in(ThemeName::Midnight), 1.0);
}

/// The assistant's bubble, its floating chat and its Settings section at 900x560 points, in a
/// light, a dark and the high-contrast theme: the chat stays inside the window and above the
/// status bar, the bubble clears the status bar, and the Settings rows stay inside their column.
#[test]
fn the_assistant_bubble_float_and_settings_fit_900_px_in_three_themes() {
    use crate::assistant::chat;
    for name in [
        ThemeName::Midnight,
        ThemeName::Daylight,
        ThemeName::Contrast,
    ] {
        let theme = Theme::built_in(name);
        crate::theme::install(&theme, 1.0);
        let (w, h) = (900.0_f32, 560.0_f32);
        let window = [0.0, 0.0, w, h];
        let mut a = App::demo();
        a.apply(&Action::ThemeSet { theme: name }).unwrap();
        chat::made_up_review(&mut a);
        a.chat.review.unseen = 2;
        // The remembered size is bigger than the window allows: it is cut to fit.
        a.apply(&Action::AssistantFloatSize {
            width: 720.0,
            height: 900.0,
        })
        .unwrap();
        let mut rt = runtime(a, (w, h));
        let (bubble, badge) = (
            rect(&rt, "assistant-bubble"),
            rect(&rt, "assistant-bubble-badge"),
        );
        let status = rect(&rt, "status");
        assert!(inside(bubble, window), "{name:?} bubble {bubble:?}");
        assert!(
            bubble[1] + bubble[3] <= status[1] + 0.5,
            "{name:?}: the bubble covers the status bar"
        );
        assert!(badge[0] + badge[2] <= w + 0.5, "{name:?} badge {badge:?}");
        rt.update(|s, _| {
            s.apply(&Action::AssistantFloat { open: true }).unwrap();
        });
        rt.frame(2.0 / 60.0);
        rt.settle_all();
        rt.frame(3.0 / 60.0);
        let float = rect(&rt, "assistant-float");
        assert!(inside(float, window), "{name:?} float {float:?}");
        assert!(
            float[1] + float[3] <= status[1] + 0.5,
            "{name:?}: the chat covers the status bar"
        );
        for key in [
            "assistant-float-min",
            "assistant-float-resize",
            "assistant-input",
            "assistant-send",
        ] {
            let r = rect(&rt, key);
            assert!(inside(r, float), "{name:?} {key} {r:?} outside {float:?}");
        }
        // Whichever corner the bubble rests in, it clears the top bar and the status bar, and
        // the chat opens toward the centre without covering either or the bubble.
        for corner in [
            chat::Corner::TopLeft,
            chat::Corner::TopRight,
            chat::Corner::BottomLeft,
            chat::Corner::BottomRight,
        ] {
            let mut a = App::demo();
            a.apply(&Action::ThemeSet { theme: name }).unwrap();
            chat::made_up_review(&mut a);
            a.apply(&Action::AssistantBubbleCorner { corner }).unwrap();
            a.apply(&Action::AssistantFloatSize {
                width: 720.0,
                height: 900.0,
            })
            .unwrap();
            let mut rt = runtime(a, (w, h));
            let (bubble, top, status) = (
                rect(&rt, "assistant-bubble"),
                [0.0, 0.0, w, 40.0],
                rect(&rt, "status"),
            );
            assert!(inside(bubble, window), "{name:?} {corner:?} {bubble:?}");
            assert!(
                bubble[1] >= top[1] + top[3] - 0.5,
                "{name:?} {corner:?} over the top bar"
            );
            assert!(
                bubble[1] + bubble[3] <= status[1] + 0.5,
                "{name:?} {corner:?} over the status bar"
            );
            rt.update(|s, _| {
                s.apply(&Action::AssistantFloat { open: true }).unwrap();
            });
            rt.frame(2.0 / 60.0);
            rt.settle_all();
            rt.frame(3.0 / 60.0);
            let float = rect(&rt, "assistant-float");
            assert!(inside(float, window), "{name:?} {corner:?} float {float:?}");
            assert!(
                float[1] + float[3] <= status[1] + 0.5,
                "{name:?} {corner:?} chat over the status bar"
            );
            assert!(
                float[1] >= top[1] + top[3] - 0.5,
                "{name:?} {corner:?} chat over the top bar"
            );
        }
        // The Settings section, in the same window.
        let mut a = App::demo();
        a.apply(&Action::ThemeSet { theme: name }).unwrap();
        chat::made_up(&mut a, false);
        a.apply(&Action::SettingsOpen).unwrap();
        a.apply(&Action::SettingsPage {
            page: crate::settings_screen::Page::Assistant,
        })
        .unwrap();
        a.apply(&Action::AssistantPreview { show: true }).unwrap();
        let rt = runtime(a, (w, h));
        let column = rect(&rt, "settings-column");
        for key in [
            "settings-assistant-backend",
            "settings-assistant-consent",
            "settings-assistant-forget-key",
            "settings-assistant-steps",
            "settings-assistant-sent",
            "settings-assistant-preview",
            "settings-assistant-bubble",
            "settings-assistant-review-mode",
            "settings-assistant-reviews-per-day",
            "settings-assistant-review-now",
        ] {
            let r = rect(&rt, key);
            assert!(
                r[0] >= column[0] - 0.5 && r[0] + r[2] <= column[0] + column[2] + 0.5,
                "{name:?} {key} {r:?} outside the column {column:?}"
            );
        }
    }
    crate::theme::install(&Theme::built_in(ThemeName::Midnight), 1.0);
}
