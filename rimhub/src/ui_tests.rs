//! The window driven headlessly, as a person would: real pointer drags on title bars and rows,
//! clicks on keyed controls, then checks on the state and on where things were laid out.

use rimstack_core::mods::demo;
use rune::{Env, Runtime};
use rune_kit::shell::{DockAxis, DockNode};

use crate::app::{Action, App};
use crate::layout::{self, Panel, Preset};
use crate::model::{Mods, Side};
use crate::ui;

const SIZE: (f32, f32) = (1440.0, 880.0);

fn runtime(app: App) -> Runtime<App> {
    let mut rt = Runtime::new(app, ui::view, SIZE, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt
}

fn app() -> App {
    App::with(Mods::new(demo::generate(60), demo::generate(200)), "test")
}

#[test]
fn right_click_on_an_active_mod_opens_its_actions() {
    let mut rt = rune::App::new(rune::AppSpec::new("test", SIZE, app, ui::view))
        .on_popup_menu(|s, request, _| s.row_popup = Some(request))
        .in_window_popup_menus(true)
        .headless_runtime(SIZE, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    let uid = rt
        .state
        .mods
        .list(Side::Active)
        .iter()
        .copied()
        .skip(1)
        .find(|uid| rt.find(&format!("mod-{uid}")).is_some())
        .expect("a visible, deactivatable row");
    let (x, y) = rt.find(&format!("mod-{uid}")).unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(2.0 / 60.0);
    assert!(rt.state.row_popup.is_some());
    rt.click("mod-context-item-toggle-off");
    rt.frame(3.0 / 60.0);
    assert!(rt.state.row_popup.is_none());
    assert!(
        rt.state
            .mods
            .place(uid)
            .is_some_and(|(side, _)| side == Side::Inactive)
            || rt.state.dep_prompt.is_some()
    );
}

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is laid out"))
        .rect
}

/// Presses on `from`, travels past the drag threshold, then on to `to` and lets go.
fn drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) {
    let mut t = 2.0;
    let mut tick = |rt: &mut Runtime<App>| {
        rt.frame(t / 60.0);
        t += 1.0;
    };
    rt.pointer_down(from.0, from.1);
    rt.pointer_move(from.0 + 30.0, from.1 + 4.0);
    tick(rt);
    assert!(rt.is_app_dragging(), "the press became a drag");
    rt.pointer_move(to.0, to.1);
    tick(rt);
    rt.pointer_move(to.0 + 1.0, to.1 + 1.0);
    tick(rt);
    rt.pointer_up(to.0 + 1.0, to.1 + 1.0);
    tick(rt);
    tick(rt);
}

#[test]
fn dragging_a_title_bar_onto_another_panels_bottom_edge_stacks_them() {
    let mut a = app();
    a.apply(&crate::app::Action::Customize).unwrap();
    let mut rt = runtime(a);
    let grip = rect(&rt, "panel-details-grip");
    let inactive = rect(&rt, "panel-inactive");
    let from = (grip[0] + 60.0, grip[1] + grip[3] / 2.0);
    // In the panel's own bottom quarter, clear of the window-edge band below it.
    let to = (
        inactive[0] + inactive[2] / 2.0,
        inactive[1] + inactive[3] * 0.85,
    );
    drag(&mut rt, from, to);

    let layout = &rt.state.layout;
    let json = layout::to_json(layout);
    assert!(layout.contains(&Panel::Details));
    let path = layout.find_pane(&Panel::Details).unwrap();
    let parent = layout.node_at(&path[..path.len() - 1]).unwrap();
    let DockNode::Split {
        axis,
        first,
        second,
        ..
    } = parent
    else {
        panic!("details sits in a split: {json}")
    };
    assert_eq!(*axis, DockAxis::Vertical);
    assert!(matches!(**first, DockNode::Leaf(Panel::Inactive)), "{json}");
    assert!(matches!(**second, DockNode::Leaf(Panel::Details)));

    let moved = rect(&rt, "panel-details");
    let inactive = rect(&rt, "panel-inactive");
    assert!(
        moved[1] > inactive[1] && (moved[0] - inactive[0]).abs() < 1.0,
        "laid out below it: {moved:?}"
    );
}

#[test]
fn a_closed_panel_drags_out_of_the_tray_onto_the_window_edge() {
    let mut rt = runtime(app());
    rt.click("customize");
    rt.frame(2.0 / 60.0);
    rt.click("panel-details-close");
    rt.frame(3.0 / 60.0);
    assert_eq!(
        layout::closed(&rt.state.layout),
        vec![
            Panel::Details,
            Panel::Swipe,
            Panel::Overview,
            Panel::Assistant
        ]
    );

    let chip = rect(&rt, "tray-swipe");
    let dock = rect(&rt, "dock");
    let from = (chip[0] + chip[2] / 2.0, chip[1] + chip[3] / 2.0);
    let to = (dock[0] + 8.0, dock[1] + dock[3] / 2.0);
    drag(&mut rt, from, to);

    assert!(rt.state.layout.contains(&Panel::Swipe));
    let swipe = rect(&rt, "panel-swipe");
    assert!(
        swipe[0] < dock[0] + 20.0 && swipe[3] > dock[3] * 0.9,
        "spans the dock's left edge: {swipe:?}"
    );
    assert_eq!(
        layout::closed(&rt.state.layout),
        vec![Panel::Details, Panel::Overview, Panel::Assistant]
    );
}

#[test]
fn mod_settings_screen_lists_by_state_and_a_row_opens_the_editor() {
    use crate::mod_settings::{Filter, made_up_folder};

    // The made-up files hang off the full set of made-up mods.
    let mut app = App::demo();
    app.apply(&crate::app::Action::ModSettingsScan).unwrap();
    let mut rt = runtime(app);
    rt.frame(2.0 / 60.0);
    rt.frame(3.0 / 60.0);
    rt.frame(4.0 / 60.0);
    assert_eq!(rt.state.screen, layout::Screen::ModSettings);
    for key in [
        "mod-settings-header",
        "mod-settings-export",
        "mod-settings-import",
        "mod-settings-search",
        "mod-settings-group-Active",
        "mod-settings-pick",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    rt.click("mod-settings-filter-not-installed");
    rt.frame(3.0 / 60.0);
    assert_eq!(rt.state.mod_settings.filter, Filter::NotInstalled);
    let orphan = "mod-settings-file-Mod_RetiredTweaks_TweakSettings.xml";
    assert!(rt.find(orphan).is_some());

    rt.click("mod-settings-filter-all");
    rt.frame(4.0 / 60.0);
    let uid = rt.state.mods.list(Side::Active)[1];
    let folder = made_up_folder(&rt.state.mods.get(uid).unwrap().name);
    let file = format!("Mod_{folder}_Settings.xml");
    rt.click(&format!("mod-settings-file-{file}"));
    rt.frame(5.0 / 60.0);
    rt.frame(6.0 / 60.0);
    assert_eq!(rt.state.mod_settings.open.as_deref(), Some(file.as_str()));
    let path = "SettingsBlock/ModSettings/showLetters";
    let steel = "SettingsBlock/ModSettings/steelCostFactor";
    for key in [
        "mod-settings-editor".to_owned(),
        "mod-settings-editor-raw".to_owned(),
        "mod-settings-editor-labels-note".to_owned(),
        format!("mod-settings-editor-row-{steel}"),
        format!("mod-settings-editor-explain-{steel}"),
        format!("mod-settings-editor-set-{path}"),
    ] {
        assert!(rt.find(&key).is_some(), "{key}");
    }
    assert!(
        rt.find("mod-settings-editor-save").is_none(),
        "nothing to save yet"
    );

    // A switch makes an unsaved change; Discard puts it back.
    rt.click(&format!("mod-settings-editor-set-{path}"));
    rt.frame(7.0 / 60.0);
    rt.frame(8.0 / 60.0);
    assert!(rt.state.mod_settings.edit.is_some());
    for key in [
        "mod-settings-editor-save".to_owned(),
        "mod-settings-editor-discard".to_owned(),
        "mod-settings-editor-dirty".to_owned(),
        format!("mod-settings-editor-changed-{path}"),
    ] {
        assert!(rt.find(&key).is_some(), "{key}");
    }
    // A number is typed into one field at a time.
    rt.click(&format!("mod-settings-editor-set-{steel}"));
    rt.frame(9.0 / 60.0);
    rt.frame(10.0 / 60.0);
    assert_eq!(rt.state.mod_settings.field.as_deref(), Some(steel));
    assert!(
        rt.find(&format!("mod-settings-editor-set-{steel}"))
            .is_some()
    );
    rt.click("mod-settings-editor-discard");
    rt.frame(11.0 / 60.0);
    assert!(rt.state.mod_settings.edit.is_none());
    assert!(rt.find("mod-settings-editor-save").is_none());

    // The raw XML is a toggle away.
    rt.click("mod-settings-editor-raw");
    rt.frame(12.0 / 60.0);
    rt.frame(13.0 / 60.0);
    assert!(rt.state.mod_settings.raw);
    assert!(rt.find("mod-settings-editor-line-0").is_some());
}

#[test]
fn a_list_setting_has_add_and_remove_buttons_that_make_unsaved_edits() {
    use crate::mod_settings::made_up_folder;

    let mut app = App::demo();
    app.apply(&crate::app::Action::ModSettingsScan).unwrap();
    let uid = app.mods.list(Side::Active)[1];
    let folder = made_up_folder(&app.mods.get(uid).unwrap().name);
    app.apply(&crate::app::Action::ModSettingsOpen {
        file: format!("Mod_{folder}_PresetSettings.xml"),
    })
    .unwrap();
    let mut rt = runtime(app);
    for n in 2..6 {
        rt.frame(f64::from(n) / 60.0);
    }
    let list = "SettingsBlock/ModSettings/perDef";
    let (add, item) = (
        format!("mod-settings-editor-add-{list}"),
        format!("mod-settings-editor-remove-{list}/li[0]"),
    );
    assert!(rt.find(&add).is_some() && rt.find(&item).is_some());
    rt.click(&add);
    rt.frame(7.0 / 60.0);
    rt.frame(8.0 / 60.0);
    let count = |rt: &Runtime<App>| {
        let doc = crate::mod_settings::shown_doc(
            &rt.state,
            rt.state.mod_settings.open.as_deref().unwrap(),
        )
        .unwrap();
        doc.find(list).unwrap().children.len()
    };
    assert_eq!(count(&rt), 5);
    assert!(rt.find("mod-settings-editor-save").is_some());
    rt.click(&item);
    rt.frame(9.0 / 60.0);
    rt.frame(10.0 / 60.0);
    assert_eq!(count(&rt), 4);
}

#[test]
fn a_mod_that_is_off_is_read_only_with_a_reason_and_a_gone_file_says_reset() {
    use crate::mod_settings::made_up_folder;

    let mut app = App::demo();
    app.apply(&crate::app::Action::ModSettingsScan).unwrap();
    let mut rt = runtime(app);
    rt.frame(2.0 / 60.0);
    let uid = rt.state.mods.list(Side::Inactive)[0];
    let folder = made_up_folder(&rt.state.mods.get(uid).unwrap().name);
    rt.click(&format!("mod-settings-file-Mod_{folder}_Settings.xml"));
    rt.frame(3.0 / 60.0);
    rt.frame(4.0 / 60.0);
    assert!(rt.find("mod-settings-editor-reason").is_some());
    assert!(rt.find("mod-settings-editor-save").is_none());
    // An active mod's file that was seen and is gone says so on its row.
    let active = rt.state.mods.list(Side::Active)[2];
    let folder = made_up_folder(&rt.state.mods.get(active).unwrap().name);
    assert!(
        rt.find(&format!("mod-settings-reset-Mod_{folder}_Settings.xml"))
            .is_some()
    );
}

#[test]
fn the_details_tab_shows_the_same_editor() {
    use crate::mod_settings::made_up_folder;

    let mut app = App::demo();
    app.apply(&crate::app::Action::ModSettingsScan).unwrap();
    let uid = app.mods.list(Side::Active)[1];
    let folder = made_up_folder(&app.mods.get(uid).unwrap().name);
    app.apply(&crate::app::Action::ModSettingsShow {
        file: format!("Mod_{folder}_Settings.xml"),
    })
    .unwrap();
    let mut rt = runtime(app);
    rt.frame(5.0 / 60.0);
    rt.frame(6.0 / 60.0);
    assert_eq!(rt.state.selected, Some(uid));
    for key in [
        "details-tab-settings",
        "details-settings-editor",
        "details-settings-editor-raw",
        "details-settings-editor-rows",
        "details-settings-folder",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
}

#[test]
fn dragging_a_mod_onto_the_load_order_activates_it() {
    let mut rt = runtime(app());
    let uid = rt
        .state
        .mods
        .rows(Side::Inactive)
        .iter()
        .find_map(|r| match r {
            crate::model::Row::Mod(u) => Some(*u),
            _ => None,
        });
    let uid = uid.unwrap();
    let row = rect(&rt, &format!("mod-{uid}"));
    let list = rect(&rt, "list-active");
    drag(
        &mut rt,
        (row[0] + 40.0, row[1] + row[3] / 2.0),
        (list[0] + list[2] / 2.0, list[1] + list[3] - 30.0),
    );
    assert_eq!(rt.state.mods.place(uid).map(|(s, _)| s), Some(Side::Active));
    assert_eq!(rt.state.mods.changes(), 1);

    rt.click("undo");
    rt.frame(20.0 / 60.0);
    assert_eq!(
        rt.state.mods.place(uid).map(|(s, _)| s),
        Some(Side::Inactive)
    );
}

#[test]
fn presets_maximize_and_the_status_line_are_reachable_by_key() {
    let mut rt = runtime(app());
    rt.click("customize");
    rt.frame(2.0 / 60.0);
    rt.click("preset-focus");
    rt.frame(3.0 / 60.0);
    assert_eq!(rt.state.layout, Preset::Focus.layout());
    rt.click("panel-active-maximize");
    rt.frame(4.0 / 60.0);
    assert!(rt.state.layout.is_maximized(&Panel::Active));
    let full = rect(&rt, "panel-active");
    let dock = rect(&rt, "dock");
    assert!((full[2] - dock[2]).abs() < 1.0, "fills the dock");
    assert!(rt.find("panel-details").is_none(), "the others step aside");
    assert!(rt.state.notice.contains("fills the window"));
}

/// The palette as a person uses it: the toolbar button, typing in its field, Down, then Return.
#[test]
fn the_palette_runs_what_is_typed() {
    use rune::{Key, KeyEvent};
    let press = |rt: &mut Runtime<App>, key: Key, t: f64| {
        rt.key(KeyEvent {
            key,
            mods: Default::default(),
        });
        rt.frame(t / 60.0);
    };
    let mut rt = runtime(app());
    rt.click("palette-open");
    rt.frame(2.0 / 60.0);
    rt.settle_all();
    assert!(rt.state.palette.open);
    press(&mut rt, Key::Text("layout".into()), 3.0);
    assert_eq!(rt.state.palette.query.text, "layout");
    let found = crate::palette::matches(&rt.state, "layout");
    let second = found[1].clone();
    press(&mut rt, Key::Down, 4.0);
    assert_eq!(rt.state.palette.at, 1);
    press(&mut rt, Key::Enter, 5.0);
    assert!(!rt.state.palette.open, "running closes it");
    let crate::palette::Run::Act(ran) = second.run else {
        panic!("a command first: {second:?}")
    };
    // Whatever the second match was, the app is now as if that action had run.
    let mut want = app();
    want.apply(&ran).unwrap();
    assert_eq!(rt.state.layout, want.layout, "ran {:?}", second.label);
    assert_eq!(rt.state.customizing, want.customizing);

    rt.click("palette-open");
    rt.frame(6.0 / 60.0);
    press(&mut rt, Key::Escape, 7.0);
    assert!(!rt.state.palette.open, "Escape closes it");
}

#[test]
fn rows_keep_a_thumbnail_centred_while_scrolling_two_thousand_mods() {
    let mut rt = runtime(App::with(
        Mods::new(demo::generate(2_000), demo::generate(40)),
        "test",
    ));
    let list = rect(&rt, "panel-active");
    for n in 0..120 {
        rt.wheel(list[0] + list[2] / 2.0, list[1] + list[3] / 2.0, -600.0);
        rt.frame(f64::from(n + 2) / 60.0);
    }
    rt.settle_all();
    let thumbs: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.ends_with("-thumb")))
        .collect();
    assert!(thumbs.len() > 10, "rows in view show thumbnails");
    for t in &thumbs {
        let [_, _, w, h] = t.rect;
        assert!(
            (w - 52.0).abs() < 0.5 && (h - 30.0).abs() < 0.5,
            "52x30 thumbnail: {w}x{h}"
        );
        let row_key = t.key.as_deref().unwrap().trim_end_matches("-thumb");
        if let Some(row) = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(row_key))
        {
            let centre = |r: [f32; 4]| r[1] + r[3] / 2.0;
            assert!(
                (centre(row.rect) - centre(t.rect)).abs() < 1.0,
                "centred in its row"
            );
        }
    }
    let uids: Vec<u32> = thumbs
        .iter()
        .filter_map(|t| {
            t.key
                .as_deref()?
                .strip_prefix("mod-")?
                .split('-')
                .next()?
                .parse()
                .ok()
        })
        .collect();
    let deep = rt.state.mods.list(Side::Active).len() / 3;
    assert!(
        uids.iter()
            .any(|&u| rt.state.mods.place(u).is_some_and(|(_, at)| at > deep)),
        "scrolled well past the top"
    );
}

#[test]
fn a_requirement_in_details_selects_that_mod() {
    let mut a = app();
    a.selected = Some(15);
    a.apply(&crate::app::Action::DetailsTab {
        tab: crate::workbench::DetailsTab::Order,
    })
    .unwrap();
    let mut rt = runtime(a);
    assert!(rt.find("details-glyph").is_some());
    let needed = rt.state.info(15).unwrap().requires[0].uid.unwrap();
    rt.click("details-need-0");
    rt.frame(2.0 / 60.0);
    assert_eq!(rt.state.selected, Some(needed));
}

/// The Logs screen on a made-up log of `lines` lines, with the app's poll
/// (which lands reads and filters, and brings jumped-to lines into view).
fn logs_runtime(lines: usize) -> Runtime<App> {
    logs_page_runtime(lines, crate::logs::Page::Raw)
}

fn logs_page_runtime(lines: usize, page: crate::logs::Page) -> Runtime<App> {
    let mut a = app();
    a.apply(&Action::LogsGenerate { lines }).unwrap();
    a.apply(&Action::LogsPage { page }).unwrap();
    a.apply(&Action::Screen {
        screen: crate::layout::Screen::Logs,
    })
    .unwrap();
    let mut rt = runtime(a);
    rt.poll = Some(|s: &mut App, _, tx| s.poll() | ui::logs::reveal(s, tx));
    rt.frame(2.0 / 60.0);
    ui::logs::work::take();
    rt
}

/// The log lines laid out inside the list's viewport, by number (0-based).
fn visible_lines(rt: &Runtime<App>) -> Vec<usize> {
    let view = rect(rt, "logs-lines");
    let mut found: Vec<usize> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter(|e| e.rect[1] >= view[1] - 1.0 && e.rect[1] + e.rect[3] <= view[1] + view[3] + 1.0)
        .filter_map(|e| e.key.as_deref()?.strip_prefix("log-")?.parse().ok())
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[test]
fn find_the_broken_mod_in_the_logs_header_starts_a_hunt() {
    let mut rt = logs_page_runtime(2_000, crate::logs::Page::Overview);
    assert!(rt.find("logs-hunt").is_some());
    rt.click("logs-hunt");
    rt.frame(3.0 / 60.0);
    assert!(rt.state.hunt.is_some(), "{}", rt.state.notice);
    assert_eq!(rt.state.screen, crate::layout::Screen::Mods);
    rt.update(|s, _| {
        s.show(crate::layout::Screen::Logs);
    });
    rt.frame(4.0 / 60.0);
    assert!(rt.find("logs-hunt").is_none(), "not offered while one runs");
}

fn tap(rt: &mut Runtime<App>, key: rune::Key, at: &mut f64) {
    rt.key(rune::KeyEvent {
        key,
        mods: Default::default(),
    });
    *at += 1.0 / 60.0;
    rt.frame(*at);
}

#[test]
fn arrows_move_through_the_log_lines_the_error_groups_and_the_launches() {
    use rune::Key;
    let mut rt = logs_runtime(5_000);
    let mut at = 3.0 / 60.0;
    rt.click("log-3");
    tap(&mut rt, Key::Down, &mut at);
    assert_eq!(rt.state.logs.line, Some(4));
    tap(&mut rt, Key::End, &mut at);
    rt.frame(1.0);
    let last = rt.state.logs.loaded.as_ref().unwrap().lines() - 1;
    assert_eq!(rt.state.logs.line, Some(last));
    assert!(visible_lines(&rt).contains(&last));

    rt.update(|s, _| {
        s.apply(&Action::LogsPage {
            page: crate::logs::Page::Errors,
        })
        .unwrap();
    });
    rt.frame(1.5);
    let first = rt.state.logs.listed()[0];
    let second = rt.state.logs.listed()[1];
    at = 2.0;
    rt.click(&format!("logs-group-{first}"));
    tap(&mut rt, Key::Down, &mut at);
    assert_eq!(rt.state.logs.group, Some(second));

    // The history is beside the report without asking for it.
    rt.frame(2.5);
    rt.click("logs-launch-last");
    at = 3.0;
    tap(&mut rt, Key::Down, &mut at);
    assert_eq!(rt.state.logs.picked, Some(crate::launches::Pick::Previous));
}

#[test]
fn log_drag_updates_the_range_before_release_and_scrolls_at_the_edge() {
    let mut rt = logs_runtime(400);
    let (x, start) = rt.find("log-2").unwrap();
    let (_, end) = rt.find("log-6").unwrap();
    rt.pointer_down(x, start);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x, end);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.logs.selection_count(), 5);
    assert!(rt.find("logs-copy-selection").is_some());

    rt.pointer_move(x, start);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.logs.selection_count(), 1);
    let [_, top, _, height] = rect(&rt, "logs-lines");
    let edge = top + height - 4.0;
    rt.pointer_move(x, edge);
    for _ in 0..75 {
        rt.frame(1.0 / 60.0);
    }
    assert!(visible_lines(&rt)[0] > 32);
    assert!(rt.state.logs.selection_count() > 32);
    rt.pointer_up(x, edge);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.logs.selection_count() > 32);
}

#[test]
fn escape_keeps_the_focused_log_line_and_hides_bulk_copy() {
    use crate::logs::LineSelection::{Only, Range};

    let mut rt = logs_runtime(400);
    rt.on_key = Some(ui::on_key);
    rt.update(|s, _| {
        s.apply(&Action::LogsSelectLine { line: 1, how: Only })
            .unwrap();
        s.apply(&Action::LogsSelectLine {
            line: 4,
            how: Range,
        })
        .unwrap();
    });
    rt.frame(3.0 / 60.0);
    rt.settle_all();
    rt.frame(4.0 / 60.0);
    assert!(rt.find("logs-copy-selection").is_some());
    let mut at = 4.0 / 60.0;
    tap(&mut rt, rune::Key::Escape, &mut at);
    assert_eq!(rt.state.logs.selection_count(), 1);
    assert_eq!(rt.state.logs.line, Some(3));
    assert!(rt.find("logs-copy-selection").is_none());
}

#[test]
fn overview_review_links_open_issues_and_mod_updates() {
    use crate::{downloads::Section, layout::Screen, workbench::Inspector};

    let mut rt = runtime(App::demo());
    assert!(rt.find("overview-conflicts-show").is_none());
    assert!(rt.find("overview-updates-show").is_none());

    rt.update(|s, _| {
        let roles = crate::deps::DemoRoles::for_mods(&s.mods).unwrap();
        s.apply(&Action::Activate {
            name: format!("#{}", roles.inact_clash),
        })
        .unwrap();
        s.apply(&Action::DismissPrompt).unwrap();
        crate::mod_updates::remote::made_up(s);
        s.selected = None;
    });
    rt.frame(2.0 / 60.0);
    rt.click("overview-updates-show");
    rt.frame(3.0 / 60.0);
    assert_eq!(rt.state.screen, Screen::Downloads);
    assert_eq!(rt.state.downloads.section, Section::Updates);

    rt.update(|s, _| {
        s.apply(&Action::Screen {
            screen: Screen::Mods,
        })
        .unwrap()
    });
    rt.frame(4.0 / 60.0);
    rt.click("overview-conflicts-show");
    rt.frame(5.0 / 60.0);
    assert_eq!(rt.state.inspector, Inspector::Issues);
}

#[test]
fn a_right_click_on_a_line_copies_it_and_wrapped_lines_grow_without_building_more() {
    let mut rt = rune::App::new(rune::AppSpec::new("test", SIZE, app, ui::view))
        .on_popup_menu(|s, request, _| s.row_popup = Some(request))
        .in_window_popup_menus(true)
        .headless_runtime(SIZE, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.update(|s, _| {
        s.apply(&Action::LogsGenerate { lines: 200_000 }).unwrap();
        s.apply(&Action::LogsPage {
            page: crate::logs::Page::Raw,
        })
        .unwrap();
    });
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(2.0 / 60.0);
    let row = rect(&rt, "log-1");
    rt.secondary_down(row[0] + 100.0, row[1] + row[3] / 2.0);
    rt.secondary_up(row[0] + 100.0, row[1] + row[3] / 2.0);
    rt.frame(3.0 / 60.0);
    rt.frame(4.0 / 60.0);
    assert!(rt.find("mod-context-item-copy-line").is_some());
    rt.click("mod-context-item-copy-line");
    rt.frame(5.0 / 60.0);

    ui::logs::work::take();
    rt.click("logs-wrap-lines");
    for t in 6..10 {
        rt.frame(t as f64 / 60.0);
    }
    assert!(rt.state.logs.wrap_lines);
    let tallest = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("log-")))
        .map(|e| e.rect[3])
        .fold(0.0, f32::max);
    assert!(
        tallest > ui::logs::LINE * 1.5,
        "a long warning wraps: {tallest}"
    );
    let work = ui::logs::work::take();
    assert!(work.built < 2_000, "only what's on screen: {work:?}");
}

#[test]
fn show_in_log_jumps_to_the_first_line_and_back_restores_filters() {
    let mut rt = logs_runtime(20_000);
    let last = *rt.state.logs.listed().last().unwrap();
    let line = rt.state.logs.loaded.as_ref().unwrap().groups[last].line;
    assert!(!visible_lines(&rt).contains(&line), "starts elsewhere");
    rt.update(|s, _| {
        s.logs.filter_by("INFO", None);
        s.apply(&Action::LogsPage {
            page: crate::logs::Page::Errors,
        })
        .unwrap();
    });
    rt.frame(3.0 / 60.0);
    rt.wheel(
        rect(&rt, "logs-groups")[0] + 50.0,
        rect(&rt, "logs-groups")[1] + 50.0,
        -100_000.0,
    );
    rt.frame(4.0 / 60.0);
    rt.frame(5.0 / 60.0);
    let group = rect(&rt, &format!("logs-group-{last}"));
    rt.pointer_down(group[0] + 40.0, group[1] + group[3] / 2.0);
    rt.pointer_up(group[0] + 40.0, group[1] + group[3] / 2.0);
    for t in 6..9 {
        rt.frame(t as f64 / 60.0);
    }
    assert_eq!(rt.state.logs.group, Some(last));
    assert_eq!(rt.state.logs.filter.text, "INFO");
    assert!(rt.find("logs-lines").is_none());
    rt.click("logs-problem-show");
    for t in 9..13 {
        rt.frame(t as f64 / 60.0);
    }
    assert_eq!(rt.state.logs.line, Some(line));
    assert!(
        rt.state.logs.filter.text.is_empty(),
        "a hiding filter is cleared"
    );
    assert!(
        visible_lines(&rt).contains(&line),
        "line {line} in view: {:?}",
        visible_lines(&rt)
    );
    assert!(
        rt.find("logs-detail-text").is_some(),
        "the detail strip shows the line whole"
    );

    // Clicking a line in view selects it without moving the list.
    let shown = visible_lines(&rt);
    let other = shown[shown.len() / 2 + 3];
    let r = rect(&rt, &format!("log-{other}"));
    rt.pointer_down(r[0] + 200.0, r[1] + r[3] / 2.0);
    rt.pointer_up(r[0] + 200.0, r[1] + r[3] / 2.0);
    rt.frame(13.0 / 60.0);
    rt.frame(14.0 / 60.0);
    assert_eq!(rt.state.logs.line, Some(other));
    assert_eq!(visible_lines(&rt), shown, "the list stays put");

    rt.click("logs-back");
    rt.frame(15.0 / 60.0);
    assert!(rt.find("logs-problem-show").is_some());
    assert_eq!(rt.state.logs.group, Some(last));
    assert_eq!(rt.state.logs.filter.text, "INFO");
}

/// Wheels `frames` times by `dy` over the log, returning each frame's time (ms, sorted) and the
/// most rows any one frame built or keyed.
fn scroll_through(
    rt: &mut Runtime<App>,
    frames: usize,
    dy: f32,
    t: &mut f64,
) -> (Vec<f64>, u64, u64) {
    let view = rect(rt, "logs-lines");
    let (x, y) = (view[0] + view[2] / 2.0, view[1] + view[3] / 2.0);
    let (mut times, mut built, mut keyed) = (Vec::with_capacity(frames), 0, 0);
    for _ in 0..frames {
        rt.wheel(x, y, dy);
        let started = std::time::Instant::now();
        rt.frame(*t / 60.0);
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        let w = ui::logs::work::take();
        built = built.max(w.built);
        keyed = keyed.max(w.keyed);
        *t += 1.0;
    }
    times.sort_by(f64::total_cmp);
    (times, built, keyed)
}

#[test]
fn scrolling_the_workshop_grid_loads_the_final_page() {
    let mut app = App::demo();
    app.workshop.page = 6;
    app.apply(&Action::Screen {
        screen: crate::layout::Screen::Workshop,
    })
    .unwrap();
    let mut rt = Runtime::new(app, ui::view, (540.0, 330.0), Env::new(true, 1.0));
    rt.frame(0.0);
    assert_eq!(rt.state.workshop.rows.len(), 6);
    let [x, y, w, h] = rect(&rt, "workshop-grid");
    rt.wheel(x + w / 2.0, y + h / 2.0, -700.0);
    for n in 1..30 {
        rt.frame(n as f64 / 60.0);
    }
    assert_eq!(rt.state.workshop.rows.len(), 6);
    rt.wheel(x + w / 2.0, y + h / 2.0, -2_000.0);
    for n in 30..60 {
        rt.frame(n as f64 / 60.0);
    }
    assert_eq!(rt.state.workshop.rows.len(), 7);
    assert!(!rt.state.workshop.more);
}

fn at(times: &[f64], p: f64) -> f64 {
    times[((times.len() - 1) as f64 * p).round() as usize]
}

/// The point of the panel. Work is counted, not timed (debug timings are noisy): scrolling a
/// 200,000-line log builds no more rows a frame than a 20,000-line one and never re-keys the
/// list; it reaches the last line; typing a filter searches off the window's thread, the newest
/// edit wins, and landing it costs the rows it shows, not the log.
#[test]
fn a_200k_line_log_scrolls_end_to_end_and_filters_without_work_proportional_to_it() {
    let mut t = 10.0;
    let mut small = logs_runtime(20_000);
    let (small_times, small_built, small_keyed) = scroll_through(&mut small, 30, -2_000.0, &mut t);
    let mut big = logs_runtime(200_000);
    let (big_times, big_built, big_keyed) = scroll_through(&mut big, 30, -2_000.0, &mut t);
    eprintln!(
        "same scroll, 20k vs 200k lines: p50 {:.1} vs {:.1} ms, at most {small_built} vs {big_built} rows built a frame",
        at(&small_times, 0.5),
        at(&big_times, 0.5)
    );
    assert_eq!((small_keyed, big_keyed), (0, 0), "scrolling never re-keys");
    assert!(
        big_built <= small_built + 8,
        "{big_built} vs {small_built} rows a frame"
    );

    // The whole log, in long strides: still bounded work a frame, and it gets to the end.
    let lines = big.state.logs.rows();
    let (times, built, keyed) = scroll_through(&mut big, 30, -160_000.0, &mut t);
    let reached = visible_lines(&big).last().copied().unwrap_or(0);
    eprintln!(
        "200k end to end: {} frames, p50 {:.1} ms, p95 {:.1} ms, at most {built} rows built a frame, reached line {} of {lines}",
        times.len(),
        at(&times, 0.5),
        at(&times, 0.95),
        reached + 1
    );
    assert_eq!(keyed, 0);
    assert!(
        built <= 200,
        "a frame builds a window's worth of rows at most: {built}"
    );
    assert_eq!(reached + 1, lines, "scrolled to the end");

    // Typing a filter, with a window to wake: each keystroke only starts a search.
    let woke = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let w = woke.clone();
    big.update(move |s, _| {
        s.waker = Some(std::sync::Arc::new(move || {
            w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }))
    });
    let input = rect(&big, "logs-filter");
    big.pointer_down(input[0] + 40.0, input[1] + input[3] / 2.0);
    big.pointer_up(input[0] + 40.0, input[1] + input[3] / 2.0);
    big.frame(t / 60.0);
    t += 1.0;
    ui::logs::work::take();
    let mut keystroke = Vec::new();
    let needle = "steel1";
    for (i, c) in needle.chars().enumerate() {
        big.key(rune::KeyEvent {
            key: rune::Key::Text(c.to_string()),
            mods: Default::default(),
        });
        let started = std::time::Instant::now();
        big.frame(t / 60.0);
        keystroke.push(started.elapsed().as_secs_f64() * 1000.0);
        t += 1.0;
        // Discard any intermediate search that finished before the last character so we count
        // only the newest edit landing.
        if i + 1 < needle.len() {
            ui::logs::work::take();
        }
    }
    assert_eq!(big.state.logs.filter.text, needle);
    let mut landed = ui::logs::work::take();
    let started = std::time::Instant::now();
    while big.state.logs.is_filtering() {
        assert!(started.elapsed().as_secs() < 30, "the filter lands");
        std::thread::yield_now();
        big.frame(t / 60.0);
        let w = ui::logs::work::take();
        landed.keyed += w.keyed;
        landed.built += w.built;
        t += 1.0;
    }
    big.frame(t / 60.0);
    let w = ui::logs::work::take();
    landed.keyed += w.keyed;
    landed.built += w.built;
    let expected = big
        .state
        .logs
        .loaded
        .as_ref()
        .unwrap()
        .matching("steel1")
        .len();
    eprintln!(
        "typing \"steel1\": keystroke frames {:?} ms; landed {expected} matching lines, {} keyed",
        keystroke
            .iter()
            .map(|ms| ms.round() as u64)
            .collect::<Vec<_>>(),
        landed.keyed
    );
    assert!(
        woke.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "searched on a thread"
    );
    assert_eq!(big.state.logs.rows(), expected, "the newest edit won");
    // Rune walks the blocks' keys a few times as the rows land; a block holds 32 lines.
    let blocks = expected.div_ceil(32) as u64;
    assert!(
        landed.keyed <= 8 * blocks + 64,
        "landing costs the {expected} lines shown ({blocks} blocks), not the log: {}",
        landed.keyed
    );
    let shown = visible_lines(&big);
    assert!(!shown.is_empty());
    assert!(
        shown.iter().all(|&l| big.state.logs.is_shown(l)),
        "only matching lines are on screen: {shown:?}"
    );

    // Clearing the filter brings back every line: the one change that does cost the whole
    // log, a key per 32 lines.
    big.update(|s, _| {
        s.logs.filter_by("", None);
    });
    let started = std::time::Instant::now();
    big.frame(t / 60.0);
    let cleared = started.elapsed().as_secs_f64() * 1000.0;
    let work = ui::logs::work::take();
    eprintln!(
        "clearing the filter: {cleared:.0} ms, {} block keys for {lines} lines",
        work.keyed
    );
    assert_eq!(big.state.logs.rows(), lines);
    assert!(
        work.keyed <= 8 * lines.div_ceil(32) as u64,
        "{}",
        work.keyed
    );
}

/// The picture viewer as a person uses it: a click on the Workshop item's preview, Right, a
/// thumbnail, a swipe across the picture, the wheel, then Escape.
#[test]
fn the_workshops_preview_opens_large_and_steps_by_key_thumbnail_swipe_and_wheel() {
    use crate::app::Action;
    use rune::{Key, KeyEvent};
    let mut a = App::demo();
    a.images.stay_in_place();
    a.gallery.images.stay_in_place();
    for action in [
        Action::WorkshopKeyKeep {
            key: Some(crate::workshop::Secret("made-up".into())),
        },
        Action::WorkshopSelect {
            id: Some("2009463077".into()),
        },
    ] {
        a.apply(&action).unwrap();
    }
    let mut rt = runtime(a);
    let at = |rt: &Runtime<App>| rt.state.gallery.open.as_ref().map(|o| o.at);
    let mut t = 2.0;
    let mut tick = |rt: &mut Runtime<App>| {
        rt.frame(t / 60.0);
        t += 1.0;
        rt.settle_all();
    };
    rt.click("workshop-hero");
    tick(&mut rt);
    assert_eq!(at(&rt), Some(0), "the preview, large");
    assert!(rt.find("gallery-picture").is_some());
    rt.key(KeyEvent {
        key: Key::Right,
        mods: Default::default(),
    });
    tick(&mut rt);
    assert_eq!(at(&rt), Some(1));
    rt.click("gallery-thumb-3");
    tick(&mut rt);
    assert_eq!(at(&rt), Some(3));

    let stage = rect(&rt, "gallery-stage");
    let (x, y) = (stage[0] + stage[2] / 2.0, stage[1] + stage[3] / 2.0);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 40.0, y);
    tick(&mut rt);
    rt.pointer_move(x + 160.0, y + 5.0);
    tick(&mut rt);
    rt.pointer_up(x + 160.0, y + 5.0);
    tick(&mut rt);
    assert_eq!(
        at(&rt),
        Some(2),
        "a swipe to the right shows the one before"
    );
    rt.pointer_move(x, y);
    tick(&mut rt);
    rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(x, y).notch(true));
    tick(&mut rt);
    assert_eq!(at(&rt), Some(3), "a notch down shows the one after");
    // A trackpad's small deltas add up before a step.
    rt.wheel_event(rune::WheelEvent::new(0.0, 40.0).at(x, y).precise(true));
    tick(&mut rt);
    assert_eq!(at(&rt), Some(3));
    rt.wheel_event(rune::WheelEvent::new(0.0, 40.0).at(x, y).precise(true));
    tick(&mut rt);
    assert_eq!(at(&rt), Some(2), "a trackpad swipe up shows the one before");

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Default::default(),
    });
    tick(&mut rt);
    assert!(!rt.state.gallery.is_open(), "Escape closes it");
}

/// Presses on `from`, moves to `to` in a few steps and lets go: a gesture an element's own
/// `on_drag` handles, which, unlike `drag`, carries no payload.
fn pull(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) {
    let mut t = 10.0;
    rt.pointer_down(from.0, from.1);
    for step in 1..=4 {
        let f = step as f32 / 4.0;
        rt.pointer_move(from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
        rt.frame(t / 60.0);
        t += 1.0;
    }
    rt.pointer_up(to.0, to.1);
    rt.frame(t / 60.0);
    rt.frame((t + 1.0) / 60.0);
}

#[test]
fn texture_slider_and_pan_respond_to_pointer_drags_and_the_wheel() {
    use crate::app::Action;
    let mut app = App::demo();
    app.apply(&Action::Screen {
        screen: layout::Screen::Textures,
    })
    .unwrap();
    let mut rt = runtime(app);
    let view = |rt: &Runtime<App>| rt.state.textures.view;

    // The wheel zooms any look's picture around the pointer: here near its top-left.
    let [x, y, w, h] = rect(&rt, "textures-picture-later");
    let (wx, wy) = (x + w * 0.3, y + h * 0.3);
    rt.pointer_move(wx, wy);
    rt.frame(2.0 / 60.0);
    rt.wheel_event(rune::WheelEvent::new(0.0, 240.0).at(wx, wy).notch(true));
    rt.frame(3.0 / 60.0);
    rt.frame(4.0 / 60.0);
    assert!(view(&rt).zoom > 1.5, "{:?}", view(&rt));
    let [px, py] = view(&rt).pan();
    assert!(
        px > 0.0 && py > 0.0,
        "the spot under the pointer stays: {:?}",
        view(&rt)
    );
    rt.click("textures-reset-view");
    assert_eq!(view(&rt), crate::textures::TextureView::default());

    // Unzoomed, a drag across the slider's picture moves the line to the pointer.
    rt.click("textures-look-wipe");
    rt.frame(5.0 / 60.0);
    let [x, y, w, h] = rect(&rt, "textures-wipe-picture");
    let middle = y + h / 2.0;
    pull(&mut rt, (x + w * 0.5, middle), (x + w * 0.2, middle));
    assert!(view(&rt).split < 0.35, "{:?}", view(&rt));
    let [x, y, w, _] = rect(&rt, "textures-split");
    pull(&mut rt, (x + w * 0.3, y + 6.0), (x + w * 0.9, y + 6.0));
    assert!(
        view(&rt).split > 0.75,
        "the divider slider: {:?}",
        view(&rt)
    );

    // Zoomed, a drag away from the line pans the picture instead, and one on it moves it.
    rt.state.apply(&Action::TexturesSplit { at: 0.5 }).unwrap();
    rt.state
        .apply(&Action::TexturesZoom {
            scale: 2.0,
            around: None,
        })
        .unwrap();
    let mut rt = runtime(rt.state);
    let [x, y, w, h] = rect(&rt, "textures-wipe-picture");
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    pull(
        &mut rt,
        (cx + w * 0.2, cy),
        (cx + w * 0.2 + 40.0, cy + 25.0),
    );
    assert_eq!(view(&rt).split, 0.5);
    let [px, py] = view(&rt).pan();
    assert!(px > 0.0 && py > 0.0, "{:?}", view(&rt));
    pull(&mut rt, (cx, cy), (cx - w * 0.3, cy));
    assert!(view(&rt).split < 0.4, "{:?}", view(&rt));
    rt.click("textures-reset-view");
    assert_eq!(view(&rt), crate::textures::TextureView::default());
}

#[test]
fn picking_a_language_in_settings_relabels_the_window_at_once() {
    let mut a = app();
    a.apply(&crate::app::Action::SettingsOpen).unwrap();
    let mut rt = runtime(a);
    let label = |rt: &Runtime<App>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.label)
    };
    assert_eq!(label(&rt, "settings-open").as_deref(), Some("Settings"));
    let german = rect(&rt, "settings-language-de");
    let (x, y) = (german[0] + german[2] / 2.0, german[1] + german[3] / 2.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for t in 2..5 {
        rt.frame(t as f64 / 60.0);
    }
    assert_eq!(rt.state.settings.prefs.language.as_deref(), Some("de"));
    assert_eq!(
        label(&rt, "settings-open").as_deref(),
        Some("Einstellungen")
    );
    // Other screens speak it too once they show.
    rt.update(|s, _| {
        s.apply(&crate::app::Action::SettingsClose).unwrap();
    });
    for t in 5..8 {
        rt.frame(t as f64 / 60.0);
    }
    assert_eq!(
        label(&rt, "list-active").as_deref(),
        Some("Ladereihenfolge")
    );
    crate::language::install(None);
}

/// The filter's terms as a person meets them: typed with a space after, they become pills; a
/// pill's × takes just it out; Backspace in the empty box takes the last one; the New tab shows
/// only the new mods and All shows every one again.
#[test]
fn filter_terms_become_pills_and_the_new_tab_filters_the_new_mods() {
    use rune::{Key, KeyEvent};
    let mut rt = runtime(App::demo());
    let mut t = 2.0;
    let mut tick = |rt: &mut Runtime<App>| {
        rt.frame(t / 60.0);
        t += 1.0;
        rt.settle_all();
    };
    assert!(
        rt.find("inactive-tabs").is_some(),
        "new mods bring the tabs"
    );
    rt.click("filter");
    tick(&mut rt);
    rt.paste("is:workshop ");
    tick(&mut rt);
    rt.paste("has:code ");
    tick(&mut rt);
    rt.paste("fluffy");
    tick(&mut rt);
    assert_eq!(rt.state.filter_pills, ["is:workshop", "has:code"]);
    assert_eq!(rt.state.filter.text, "fluffy");
    let pills = rect(&rt, "filter-pills");
    let header = rect(&rt, "panel-inactive-header");
    assert!(pills[1] >= header[1] + header[3], "under the header");
    rect(&rt, "filter-pill-1");

    rt.click("filter-pill-0");
    tick(&mut rt);
    assert_eq!(rt.state.filter_pills, ["has:code"]);
    assert_eq!(rt.state.filter.text, "fluffy");

    rt.click("filter");
    tick(&mut rt);
    for _ in 0.."fluffy".len() + 1 {
        rt.key(KeyEvent {
            key: Key::Backspace,
            mods: Default::default(),
        });
        tick(&mut rt);
    }
    assert_eq!(rt.state.filter.text, "");
    assert!(rt.state.filter_pills.is_empty(), "Backspace took the pill");
    assert!(rt.find("filter-pills").is_none());

    let new = crate::inactive::new_inactive(&rt.state).len();
    rt.click("inactive-tab-new");
    tick(&mut rt);
    assert!(crate::inactive::showing_new(&rt.state));
    assert_eq!(rt.state.mods.matched(Side::Inactive), new);
    assert!(
        rt.find("filter-pills").is_none(),
        "the tab says is:new already"
    );
    assert!(rt.find("inactive-new-activate").is_some());
    rt.click("inactive-tab-all");
    tick(&mut rt);
    assert!(!crate::inactive::showing_new(&rt.state));
    assert_eq!(rt.state.mods.filter(), "");
}

/// A window like the real one, with pop-up menus drawn in it.
fn popup_runtime() -> Runtime<App> {
    let mut rt = rune::App::new(rune::AppSpec::new("test", SIZE, app, ui::view))
        .on_popup_menu(|s, request, _| s.row_popup = Some(request))
        .in_window_popup_menus(true)
        .headless_runtime(SIZE, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt
}

fn visible_mods(rt: &Runtime<App>, side: &str) -> Vec<u32> {
    let list = rect(rt, &format!("list-{side}"));
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.rect[1] >= list[1] && e.rect[1] < list[1] + list[3])
        .filter_map(|e| e.key.as_deref()?.strip_prefix("mod-")?.parse().ok())
        .collect()
}

#[test]
fn a_mod_dragged_to_the_load_orders_edge_scrolls_it() {
    let mut rt = runtime(app());
    let uid = rt.state.mods.list(Side::Inactive)[2];
    let row = rect(&rt, &format!("mod-{uid}"));
    let list = rect(&rt, "list-active");
    let before = visible_mods(&rt, "active");
    let deepest_before = before
        .iter()
        .filter_map(|u| rt.state.mods.place(*u))
        .map(|(_, at)| at)
        .max();
    let from = (row[0] + 40.0, row[1] + row[3] / 2.0);
    rt.pointer_down(from.0, from.1);
    rt.pointer_move(from.0 + 30.0, from.1 + 4.0);
    rt.frame(2.0 / 60.0);
    assert!(rt.is_app_dragging());
    // Held 10 points above the bottom edge, inside the band.
    let (x, y) = (list[0] + list[2] / 2.0, list[1] + list[3] - 10.0);
    for n in 0..90 {
        rt.pointer_move(x + (n % 2) as f32, y);
        rt.frame(f64::from(n + 3) / 60.0);
    }
    let after = visible_mods(&rt, "active");
    let deepest_after = after
        .iter()
        .filter_map(|u| rt.state.mods.place(*u))
        .map(|(_, at)| at)
        .max();
    assert!(
        deepest_after > deepest_before,
        "the load order scrolled down while the drag was held at its edge"
    );
    rt.pointer_up(from.0, from.1);
    rt.frame(100.0 / 60.0);
}

#[test]
fn a_mod_held_in_the_middle_of_the_list_does_not_scroll_it() {
    let mut rt = runtime(app());
    let uid = rt.state.mods.list(Side::Inactive)[2];
    let row = rect(&rt, &format!("mod-{uid}"));
    let list = rect(&rt, "list-active");
    let before = visible_mods(&rt, "active");
    let from = (row[0] + 40.0, row[1] + row[3] / 2.0);
    rt.pointer_down(from.0, from.1);
    rt.pointer_move(from.0 + 30.0, from.1 + 4.0);
    rt.frame(2.0 / 60.0);
    let (x, y) = (list[0] + list[2] / 2.0, list[1] + list[3] / 2.0);
    for n in 0..60 {
        rt.pointer_move(x + (n % 2) as f32, y);
        rt.frame(f64::from(n + 3) / 60.0);
    }
    assert_eq!(visible_mods(&rt, "active"), before);
    rt.pointer_up(from.0, from.1);
    rt.frame(100.0 / 60.0);
}

/// Frame times that only go forward, whatever a test did before.
fn later() -> f64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CLOCK: AtomicU64 = AtomicU64::new(1000);
    CLOCK.fetch_add(1, Ordering::Relaxed) as f64 / 60.0
}

fn press(rt: &mut Runtime<App>, key: rune::Key, mods: rune::Mods) {
    rt.on_key = Some(ui::on_key);
    rt.key(rune::KeyEvent { key, mods });
    rt.frame(later());
}

#[test]
fn f1_and_question_mark_open_the_keyboard_page_and_escape_closes_it() {
    let mut rt = runtime(app());
    press(&mut rt, rune::Key::Function(1), rune::Mods::default());
    assert!(rt.state.mod_menu.keys_open);
    assert!(rt.find("keys-close").is_some());
    press(&mut rt, rune::Key::Escape, rune::Mods::default());
    assert!(!rt.state.mod_menu.keys_open);
    press(&mut rt, rune::Key::Text("?".into()), rune::Mods::default());
    assert!(rt.state.mod_menu.keys_open);
    rt.click("keys-close");
    rt.frame(1.0);
    assert!(!rt.state.mod_menu.keys_open);
}

#[test]
fn ctrl_i_inverts_the_selection_of_the_list_it_is_in() {
    let mut rt = runtime(app());
    let shown = crate::selection::shown(&rt.state, Side::Active);
    let first = shown[0];
    rt.update(|s, _| s.selected = Some(first));
    let cmd = rune::Mods {
        ctrl: true,
        ..Default::default()
    };
    press(&mut rt, rune::Key::Command('i'), cmd);
    let chosen = crate::selection::chosen(&rt.state);
    assert_eq!(chosen.len(), shown.len() - 1);
    assert!(!chosen.contains(&first) || chosen[0] != first || chosen.len() > 1);
}

#[test]
fn t_and_n_open_the_note_editor_and_the_menu_key_opens_the_mods_menu() {
    let mut rt = popup_runtime();
    let uid = rt.state.mods.list(Side::Active)[3];
    rt.update(|s, _| s.selected = Some(uid));
    rt.frame(later());
    press(&mut rt, rune::Key::Text("t".into()), rune::Mods::default());
    assert_eq!(rt.state.notes.editing, Some(uid));
    rt.update(|s, _| s.notes.editing = None);
    press(&mut rt, rune::Key::Text("n".into()), rune::Mods::default());
    assert_eq!(rt.state.notes.editing, Some(uid));
    rt.update(|s, _| s.notes.editing = None);
    rt.frame(later());
    press(&mut rt, rune::Key::ContextMenu, rune::Mods::default());
    assert!(rt.state.row_popup.is_some(), "the Menu key opened the menu");
    rt.click("mod-context-item-copy-name");
    rt.frame(later());
    assert!(rt.state.row_popup.is_none());
    assert!(
        rt.state.notice.contains("Copied the name"),
        "{}",
        rt.state.notice
    );
    // Shift+F10 does the same.
    press(
        &mut rt,
        rune::Key::Function(10),
        rune::Mods {
            shift: true,
            ..Default::default()
        },
    );
    assert!(rt.state.row_popup.is_some());
}

#[test]
fn a_tag_heading_folds_on_a_click_and_its_menu_takes_the_tag_off() {
    let mut rt = popup_runtime();
    let under = rt.state.mods.list(Side::Active)[4];
    rt.update(|s, _| {
        s.apply(&crate::app::Action::ModGroup {
            mods: vec![format!("#{under}")],
            tag: "Late game".into(),
        })
        .unwrap();
    });
    rt.frame(later());
    let (side, first, tag) = rt
        .state
        .mods
        .rows(Side::Active)
        .iter()
        .find_map(|r| match r {
            crate::model::Row::Sub { first, .. } => {
                Some((Side::Active, *first, rt.state.mods.get(*first)?.sub.clone()))
            }
            _ => None,
        })
        .expect("grouping a mod puts it under a tag heading");
    let key = format!("{}-tag-{first}", side.key());
    assert!(rt.find(&key).is_some(), "the heading is drawn");
    rt.click(&key);
    rt.frame(later());
    assert!(
        !rt.state
            .mods
            .rows(side)
            .contains(&crate::model::Row::Mod(first)),
        "pressing the heading folds its mods"
    );
    let (x, y) = rt.find(&key).unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(later());
    assert!(rt.state.row_popup.is_some());
    rt.click("mod-context-item-tag-off");
    rt.frame(later());
    assert!(
        rt.state.mods.get(first).unwrap().sub.is_empty(),
        "{tag} is off"
    );
    assert!(rt.find(&key).is_none());
}

#[test]
fn ctrl_arrows_on_a_column_heading_move_the_column() {
    let mut rt = runtime(app());
    rt.click("active-column-author");
    rt.frame(later());
    let cmd = rune::Mods {
        ctrl: true,
        ..Default::default()
    };
    press(&mut rt, rune::Key::Right, cmd);
    let order = rt.state.settings.prefs.shown_columns();
    assert_eq!(order[0], crate::prefs::ModColumn::Version, "{order:?}");
    let author = rect(&rt, "active-column-author");
    let version = rect(&rt, "active-column-version");
    assert!(version[0] < author[0], "the heading moved");
}

#[test]
fn a_column_is_sized_by_its_edge_and_double_clicking_gives_its_width_back() {
    use crate::prefs::ModColumn;
    let mut rt = runtime(app());
    let before = rect(&rt, "active-column-version-box");
    let grip = rect(&rt, "active-column-version-edge");
    let from = (grip[0] + grip[2] / 2.0, grip[1] + grip[3] / 2.0);
    pull(&mut rt, from, (from.0 - 40.0, from.1));
    rt.frame(later());
    let after = rect(&rt, "active-column-version-box");
    assert!(
        (after[2] - before[2] - 40.0).abs() <= 1.0,
        "{before:?} {after:?}"
    );
    assert!(rt.state.mods.active_by().is_none(), "sizing doesn't sort");
    let kept = rt.state.settings.prefs.column_widths[&ModColumn::Version];
    assert!((f32::from(kept) - after[2]).abs() <= 1.0);
    let grip = rect(&rt, "active-column-version-edge");
    let (x, y) = (grip[0] + grip[2] / 2.0, grip[1] + grip[3] / 2.0);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    rt.frame(later());
    assert!(rt.state.settings.prefs.column_widths.is_empty());
    assert!((rect(&rt, "active-column-version-box")[2] - before[2]).abs() <= 1.0);
}

#[test]
fn headings_sort_the_view_when_pressed_and_move_their_column_when_dragged() {
    use crate::prefs::ModColumn;
    use rimstack_core::mods::list::SortKey;
    let mut rt = runtime(app());
    let order = rt.state.mods.list(Side::Active).to_vec();
    rt.click("active-column-version");
    rt.frame(later());
    assert_eq!(rt.state.mods.active_by(), Some((SortKey::Version, false)));
    assert_eq!(rt.state.mods.list(Side::Active), order);
    rt.click("active-order-reset");
    rt.frame(later());
    assert_eq!(rt.state.mods.active_by(), None);
    assert!(rt.find("active-sorted").is_none());

    let from = rt.find("active-column-version").unwrap();
    let to = rt.find("active-column-author").unwrap();
    drag(&mut rt, from, to);
    rt.frame(later());
    let shown = rt.state.settings.prefs.shown_columns();
    assert_eq!(shown[..2], [ModColumn::Version, ModColumn::Author]);
    assert_eq!(rt.state.mods.active_by(), None, "a drag isn't a press");
    assert!(rect(&rt, "active-column-version")[0] < rect(&rt, "active-column-author")[0]);
}

#[test]
fn the_columns_menu_adds_a_column_that_a_narrow_list_leaves_out_unclipped() {
    let mut rt = runtime(app());
    rt.click("active-columns-menu-trigger");
    rt.frame(later());
    rt.click("menu-column-size");
    rt.frame(later());
    let header = rect(&rt, "active-columns");
    for column in crate::columns::shown(&rt.state, Side::Active).shown {
        let cell = rect(&rt, &format!("active-column-{}-box", column.0.key()));
        assert!(
            cell[0] + cell[2] <= header[0] + header[2] + 0.5,
            "{column:?} {cell:?} {header:?}"
        );
    }
    assert!(
        rt.state
            .settings
            .prefs
            .shows_column(crate::prefs::ModColumn::Size)
    );
}

#[test]
fn inactive_group_order_keeps_headings() {
    use crate::model::Row;
    use rimstack_core::mods::list::SortKey;
    let mut rt = runtime(app());
    rt.state
        .apply(&crate::app::Action::InactiveOrder { by: "group".into() })
        .unwrap();
    rt.frame(later());
    assert_eq!(rt.state.mods.inactive_by(), Some((SortKey::Group, false)));
    assert!(
        rt.state
            .mods
            .rows(crate::model::Side::Inactive)
            .iter()
            .any(|r| matches!(r, Row::Header { .. }))
    );
    // Group has no direction, and picking it again keeps it.
    let group = Some((SortKey::Group, false));
    assert_eq!(crate::inactive::parse("group down").unwrap(), group);
    assert_eq!(
        crate::inactive::parse(&crate::inactive::then(group, Some(SortKey::Group))).unwrap(),
        group
    );
    // The Order menu is built from these keys.
    assert!(crate::inactive::KEYS.contains(&SortKey::Group));
}

#[test]
fn inactive_headings_share_columns_and_sort_only_inactive_mods() {
    use rimstack_core::mods::list::SortKey;
    let mut rt = runtime(app());
    rt.click("inactive-column-name");
    rt.frame(later());
    assert_eq!(rt.state.mods.inactive_by(), Some((SortKey::Name, false)));
    assert_eq!(rt.state.mods.active_by(), None);

    let version = "inactive-column-version";
    assert!(rt.find(version).is_some());
    let version_cell = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.key.as_deref().is_some_and(|key| {
                key.starts_with("mod-")
                    && key.ends_with("-version")
                    && e.rect[0] >= rect(&rt, "inactive-columns")[0]
                    && e.rect[0]
                        < rect(&rt, "inactive-columns")[0] + rect(&rt, "inactive-columns")[2]
            })
        })
        .unwrap();
    assert!((version_cell.rect[0] - rect(&rt, "inactive-column-version-box")[0]).abs() <= 0.5);

    rt.click("inactive-columns-menu-trigger");
    rt.frame(later());
    rt.click("menu-column-version");
    rt.frame(later());
    for key in [version, "active-column-version"] {
        assert!(rt.find(key).is_none(), "{key} still visible");
    }
}

#[test]
fn the_load_order_overflow_opens_at_900_by_600() {
    let mut rt = Runtime::new(app(), ui::view, (900.0, 600.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(later());
    let panel = rect(&rt, "panel-active-header");
    let more = rect(&rt, "active-more-trigger");
    assert!(
        more[0] + more[2] <= panel[0] + panel[2],
        "{panel:?} {more:?}"
    );
    rt.click("active-more-trigger");
    rt.frame(later());
    assert!(rt.find("menu-customize").is_some());
}

#[test]
fn every_updates_section_is_laid_out_in_full_and_the_screen_scrolls_to_them() {
    let mut app = App::demo();
    crate::mod_updates::remote::scene_cards(&mut app);
    let mut rt = Runtime::new(app, crate::ui::view, (900.0, 600.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    let list = rect(&rt, "downloads-updates-list");
    let last = rect(&rt, "downloads-unlisted");
    assert!(
        list[3] > 300.0,
        "no fixed box around the sections: {list:?}"
    );
    assert!(last[1] + last[3] <= list[1] + list[3] + 1.0);
    let view = rect(&rt, "downloads-updates-scroll");
    assert!(view[1] + view[3] > 540.0, "down to the bottom: {view:?}");
    assert!(
        rt.find("downloads-top").is_none(),
        "adding is a section of its own"
    );
}

#[test]
fn a_replacements_row_has_one_button_and_the_rest_in_its_menu() {
    fn many() -> App {
        let mut app = App::demo();
        app.apply(&Action::CommunityFetch).unwrap();
        app.apply(&Action::Screen {
            screen: crate::layout::Screen::Downloads,
        })
        .unwrap();
        app.apply(&Action::DownloadsSection {
            section: crate::downloads::Section::Replacements,
        })
        .unwrap();
        crate::community::made_up_many(&mut app);
        app
    }
    let size = (900.0, 600.0);
    let mut rt = rune::App::new(rune::AppSpec::new("test", size, many, ui::view))
        .on_popup_menu(|s, request, _| s.row_popup = Some(request))
        .in_window_popup_menus(true)
        .headless_runtime(size, Env::new(true, 1.0));
    let frames = |rt: &mut Runtime<App>| {
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
    };
    frames(&mut rt);
    let old = rt
        .state
        .mods
        .list(Side::Active)
        .iter()
        .copied()
        .find(|&u| crate::community::replacement(&rt.state, u).is_some())
        .unwrap();
    let list = rect(&rt, "downloads-replacements-list");
    assert!(list[1] + list[3] > 540.0, "down to the bottom: {list:?}");
    for gone in ["ignore", "page", "unsubscribe"] {
        let key = format!("downloads-replacement-{old}-{gone}");
        assert!(rt.find(&key).is_none(), "{key}");
    }
    assert!(
        rt.find(&format!("downloads-replacement-{old}-add"))
            .is_some()
    );
    rt.click(&format!("downloads-replacement-{old}-more"));
    frames(&mut rt);
    rt.click("mod-context-item-ignore");
    frames(&mut rt);
    assert!(crate::community::replacement(&rt.state, old).is_none());
}

#[test]
fn the_less_used_actions_of_a_mod_are_in_details_menu_even_when_narrow() {
    let mut app = App::demo();
    let uid = app
        .mods
        .list(Side::Active)
        .iter()
        .copied()
        .find(|&u| {
            crate::unsubscribe::available(&app, u)
                && app.info(u).is_some_and(|i| i.workshop.is_some())
        })
        .unwrap();
    app.apply(&crate::app::Action::Select {
        name: format!("#{uid}"),
    })
    .unwrap();
    let mut rt = Runtime::new(app, crate::ui::view, (720.0, 900.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    // The arrows and the menu stay together, even when a long label sends them down.
    let [up, more] = ["details-up", "details-more-trigger"].map(|key| rect(&rt, key));
    assert!((up[1] - more[1]).abs() < 4.0, "{up:?} {more:?}");
    assert!(more[0] + more[2] <= 720.0);
    assert!(rt.find("details-folder").is_none());
    rt.click("details-more-trigger");
    rt.frame(2.0 / 60.0);
    rt.settle_all();
    for key in ["details-folder", "details-workshop", "details-unsubscribe"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    rt.click("details-note-edit");
    rt.frame(3.0 / 60.0);
    assert_eq!(rt.state.notes.editing, Some(uid));
    assert!(rt.state.menu.is_none());
}

#[test]
fn the_settings_sidebar_picks_a_section_and_the_search_goes_over_them_all() {
    let mut a = app();
    a.apply(&crate::app::Action::SettingsOpen).unwrap();
    let mut rt = runtime(a);
    let shows = |rt: &Runtime<App>, key: &str| rt.find(key).is_some();
    assert!(shows(&rt, "settings-sidebar") && shows(&rt, "settings-find"));
    assert!(!shows(&rt, "settings-verify"));
    rt.click("settings-page-troubleshooting");
    assert!(shows(&rt, "settings-verify") && shows(&rt, "settings-logs-kept"));
    rt.update(|s, _| {
        s.apply(&crate::app::Action::SettingsFind {
            text: "contrast".into(),
        })
        .unwrap();
    });
    rt.frame(1.0);
    assert!(shows(&rt, "settings-contrast"));
    assert!(!shows(&rt, "settings-verify"));
    rt.update(|s, _| {
        s.apply(&crate::app::Action::SettingsFind {
            text: "zzzz".into(),
        })
        .unwrap();
    });
    rt.frame(2.0);
    assert!(shows(&rt, "settings-none"));
}

#[test]
fn the_first_run_and_settings_pick_a_layout_style_by_card() {
    let mut rt = runtime(app());
    rt.state
        .apply(&crate::app::Action::FirstRunShow { step: Some(3) })
        .unwrap();
    rt.frame(3.0 / 60.0);
    rt.click("layout-rimsort");
    rt.frame(3.0 / 60.0);
    assert_eq!(rt.state.layout, Preset::RimSort.layout());
    assert!(Preset::RimSort.matches_options(&rt.state.settings.prefs));
    rt.state.apply(&crate::app::Action::FirstRunStart).unwrap();
    rt.state
        .apply(&crate::app::Action::SettingsPage {
            page: crate::settings_screen::Page::Appearance,
        })
        .unwrap();
    rt.state
        .apply(&crate::app::Action::Screen {
            screen: layout::Screen::Settings,
        })
        .unwrap();
    rt.frame(3.0 / 60.0);
    rt.click("layout-rimpy");
    rt.frame(3.0 / 60.0);
    assert_eq!(rt.state.layout, Preset::RimPy.layout());
    assert!(Preset::RimPy.matches_options(&rt.state.settings.prefs));

    rt.state.apply(&Action::Customize).unwrap();
    rt.frame(later());
    rt.click("preset-mirrored");
    rt.frame(later());
    assert_eq!(rt.state.layout, Preset::Mirrored.layout());
    assert!(Preset::Mirrored.matches_options(&rt.state.settings.prefs));
    rt.click("customize-cancel");
    rt.frame(later());
    assert_eq!(rt.state.layout, Preset::RimPy.layout());
    assert!(Preset::RimPy.matches_options(&rt.state.settings.prefs));
}

/// Types in the Mods filter as a person would, then clicks its ×.
#[test]
fn the_mods_filters_clear_button_empties_the_box_and_the_filter() {
    use rune::{Key, KeyEvent};
    let mut rt = runtime(app());
    rt.click("filter");
    rt.key(KeyEvent {
        key: Key::Text("zzz".into()),
        mods: Default::default(),
    });
    rt.frame(2.0 / 60.0);
    assert_eq!(rt.state.filter.text, "zzz");
    assert_eq!(rt.state.mods.matched(Side::Inactive), 0);
    rt.click("filter/action");
    assert_eq!(rt.state.filter.text, "");
    assert_eq!(rt.state.mods.filter(), "");

    // Terms already lifted into pills stay: they have their own ×.
    rt.update(|s, _| {
        s.apply(&crate::app::Action::Filter {
            text: "is:new zzz".into(),
        })
        .unwrap();
    });
    rt.frame(3.0 / 60.0);
    rt.click("filter/action");
    assert_eq!(rt.state.filter.text, "");
    assert_eq!(rt.state.filter_pills, ["is:new"]);
}

/// Every other box that draws a × empties on a click of it.
#[test]
fn every_search_boxs_clear_button_empties_it() {
    use crate::app::Action;
    use crate::layout::Screen;
    let screen = |screen| Action::Screen { screen };
    let text = || "steel".to_string();
    let search = || Action::FindStart {
        text: Some("Steel".into()),
    };
    type Read = fn(&App) -> &str;
    let cases: Vec<(&str, Vec<Action>, Read)> = vec![
        (
            "settings-find",
            vec![Action::SettingsOpen, Action::SettingsFind { text: text() }],
            |s| &s.options.find.text,
        ),
        (
            "logs-filter",
            vec![
                Action::LogsGenerate { lines: 50 },
                screen(Screen::Logs),
                Action::LogsPage {
                    page: crate::logs::Page::Raw,
                },
                Action::LogsFilter { text: text() },
            ],
            |s| &s.logs.filter.text,
        ),
        (
            "logs-group-filter",
            vec![
                Action::LogsGenerate { lines: 500 },
                screen(Screen::Logs),
                Action::LogsPage {
                    page: crate::logs::Page::Errors,
                },
                Action::LogsFilterErrors { text: text() },
            ],
            |s| &s.logs.group_filter.text,
        ),
        (
            "find-query",
            vec![screen(Screen::Find), Action::FindQuery { text: text() }],
            |s| &s.find.query.text,
        ),
        (
            "find-filter",
            vec![
                screen(Screen::Find),
                search(),
                Action::FindFilter { text: text() },
            ],
            |s| &s.find.filter.text,
        ),
        (
            "find-preview-query",
            vec![
                screen(Screen::Find),
                search(),
                Action::FindStep { by: 1 },
                Action::FindPreviewQuery { text: text() },
            ],
            |s| &s.find.preview_query.text,
        ),
        (
            "saves-filter",
            vec![screen(Screen::Saves), Action::SavesFilter { text: text() }],
            |s| &s.saves.filter.text,
        ),
        (
            "textures-filter",
            vec![
                screen(Screen::Textures),
                Action::TexturesFilter { text: text() },
            ],
            |s| &s.textures.filter.text,
        ),
        (
            "workshop-query",
            vec![
                screen(Screen::Workshop),
                Action::WorkshopQuery { text: text() },
            ],
            |s| &s.workshop.query.text,
        ),
    ];
    for (key, actions, read) in cases {
        let mut a = app();
        for action in &actions {
            a.apply(action).unwrap_or_else(|e| panic!("{key}: {e}"));
        }
        let mut rt = runtime(a);
        assert!(!read(&rt.state).is_empty(), "{key} starts with text");
        rt.click(&format!("{key}/action"));
        assert_eq!(read(&rt.state), "", "{key}");
    }
}

/// The detail pane under the log list holds the whole selected line as text a person can mark
/// with the pointer, to copy it with Ctrl+C.
#[test]
fn the_selected_log_line_can_be_marked_with_the_pointer() {
    let mut rt = logs_runtime(200);
    rt.click("log-1");
    rt.frame(3.0 / 60.0);
    rt.frame(4.0 / 60.0);
    let r = rect(&rt, "logs-detail-text");
    let y = r[1] + 6.0;
    rt.pointer_down(r[0] + 2.0, y);
    rt.pointer_move(r[0] + r[2] - 2.0, y);
    rt.frame(5.0 / 60.0);
    rt.pointer_move(r[0] + r[2] - 1.0, y);
    rt.frame(6.0 / 60.0);
    rt.pointer_up(r[0] + r[2] - 1.0, y);
    rt.frame(7.0 / 60.0);
    let marked = rt.selected_text().unwrap_or_default();
    assert!(!marked.is_empty(), "dragging over the line marks its text");
}

/// An action names a mod `#<uid>`; the status bar shows the mod's name.
#[test]
fn a_message_that_names_a_mod_by_uid_shows_its_name() {
    let a = app();
    let (uid, name) = {
        let u = a.mods.list(crate::model::Side::Active)[0];
        (u, a.mods.get(u).unwrap().name.clone())
    };
    assert_eq!(
        a.with_mod_names(&format!("Moved #{uid} up")),
        format!("Moved {name} up")
    );
    assert_eq!(
        a.with_mod_names("Error #99999999 here, C#"),
        "Error #99999999 here, C#"
    );
}

#[test]
fn the_export_dialog_opens_from_mod_settings_and_ticks_files() {
    let mut app = App::demo();
    app.apply(&Action::ModSettingsScan).unwrap();
    let mut rt = runtime(app);
    rt.frame(2.0 / 60.0);
    assert!(rt.find("modpack-export-dialog").is_none());
    rt.click("mod-settings-export");
    rt.frame(3.0 / 60.0);
    rt.frame(4.0 / 60.0);
    for key in [
        "modpack-export-dialog",
        "modpack-export-files",
        "modpack-export-cancel",
        "modpack-export-go",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    // Files of mods that are off start unticked; the first that's on is ticked.
    let files = &rt.state.modpack.export.as_ref().unwrap().files;
    let at = files.iter().position(|f| f.on).unwrap();
    assert!(files.iter().any(|f| !f.on));
    let first = files[at].file.clone();
    let on = move |rt: &Runtime<App>| rt.state.modpack.export.as_ref().unwrap().files[at].on;
    assert!(on(&rt));
    rt.click(&format!("modpack-export-file-{first}"));
    rt.frame(5.0 / 60.0);
    assert!(!on(&rt));
    rt.click("modpack-export-cancel");
    rt.frame(6.0 / 60.0);
    rt.frame(7.0 / 60.0);
    assert!(rt.state.modpack.export.is_none());
    assert!(rt.find("modpack-export-dialog").is_none());
}

#[test]
fn the_import_preview_lists_what_is_missing_and_what_would_change() {
    let mut app = App::demo();
    app.modpack.import = Some(crate::modpack::flow::sample(&app));
    let mut rt = runtime(app);
    rt.frame(2.0 / 60.0);
    rt.frame(3.0 / 60.0);
    for key in [
        "modpack-import-dialog",
        "modpack-import-summary",
        "modpack-import-warning",
        "modpack-import-missing",
        "modpack-import-missing-list",
        "modpack-import-missing-madeup.longbows",
        "modpack-import-missing-madeup.castles",
        "modpack-import-missing-madeup.hand",
        "modpack-import-missing-madeup.siege",
        "modpack-import-get-missing",
        "modpack-import-copy-links",
        "modpack-import-files",
        "modpack-import-file-Mod_SteelWorks_Settings.xml",
        "modpack-import-file-Mod_TidyColony_Settings.xml",
        "modpack-import-cancel",
        "modpack-import-go",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    let same = |rt: &Runtime<App>| rt.state.modpack.import.as_ref().unwrap().files[2].on;
    assert!(!same(&rt));
    rt.click("modpack-import-file-Mod_TidyColony_Settings.xml");
    rt.frame(4.0 / 60.0);
    assert!(same(&rt));
    rt.click("modpack-import-missing-madeup.longbows");
    rt.frame(5.0 / 60.0);
    assert!(!rt.state.modpack.import.as_ref().unwrap().missing[0].on);
    rt.click("modpack-import-get-missing");
    rt.frame(6.0 / 60.0);
    assert_eq!(rt.state.downloads.entries.len(), 1);
    assert!(rt.find("modpack-import-queued").is_some());
    assert!(rt.find("modpack-import-go").is_some());
    rt.click("modpack-import-cancel");
    rt.frame(7.0 / 60.0);
    rt.frame(8.0 / 60.0);
    assert!(rt.state.modpack.import.is_none());
    assert!(rt.find("modpack-import-dialog").is_none());
}

/// An app whose game just ended after running its first `n` active mods, banner showing.
fn after_a_game(n: usize) -> App {
    let mut app = app();
    app.apply(&Action::ReportsAsk { on: true }).unwrap();
    let ids: Vec<String> = app.mods.list(Side::Active)[..n]
        .iter()
        .map(|&u| crate::model::rule_key(app.mods.get(u).unwrap()))
        .collect();
    app.sessions.prompt = Some(crate::session::Session {
        time: 10,
        ids,
        ended: crate::launches::now() - 3_600,
        game: "1.6".into(),
        ..Default::default()
    });
    app
}

#[test]
fn yes_on_the_banner_opens_the_survey_and_a_click_answers_a_row() {
    let mut app = after_a_game(6);
    // The assistant bubble would sit over the panel corner buttons in this small window.
    app.settings.prefs.assistant.bubble = false;
    let mut rt = runtime(app);
    rt.click("session-prompt-yes");
    rt.frame(2.0 / 60.0);
    rt.settle_all();
    rt.frame(3.0 / 60.0);
    assert!(rt.state.layout.contains(&Panel::Survey));
    let first = crate::session::rows(&rt.state)[0].uid;
    let key = format!("survey-row-{first}-didnt");
    rect(&rt, &key);
    rt.click(&key);
    rt.frame(4.0 / 60.0);
    assert_eq!(
        rt.state
            .sessions
            .draft
            .answer(&crate::session::rows(&rt.state)[0].key),
        crate::session::Answer::Didnt
    );
    rt.click(&format!("survey-row-{first}-unknown"));
    rt.frame(5.0 / 60.0);
    assert_eq!(rt.state.sessions.draft.answered(), 0);
    rt.click("survey-cancel");
    rt.frame(6.0 / 60.0);
    assert!(!rt.state.layout.contains(&Panel::Survey));
}

/// The Hub with made-up news, in a window tall enough to lay out every row.
fn hub_runtime() -> Runtime<App> {
    let mut a = app();
    crate::hub::made_up_feed(&mut a, crate::launches::now());
    a.apply(&Action::Screen {
        screen: layout::Screen::Hub,
    })
    .unwrap();
    let mut rt = Runtime::new(a, ui::view, (1440.0, 1600.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt
}

fn row_key(rt: &Runtime<App>, id: &str) -> String {
    assert!(rt.state.hub.items.iter().any(|i| i.id == id), "{id} kept");
    format!("hub-row-{}", ui::hub::hash(id))
}

fn hub_unread(rt: &Runtime<App>, id: &str) -> bool {
    let hub = &rt.state.hub;
    hub.is_unread(hub.items.iter().find(|i| i.id == id).unwrap())
}

#[test]
fn hub_show_more_opens_the_whole_note_and_reads_it() {
    let mut rt = hub_runtime();
    let row = row_key(&rt, "steam:1:1");
    let before = rect(&rt, &row);
    assert!(hub_unread(&rt, "steam:1:1"));
    rt.click(&format!("{row}-more"));
    rt.frame(2.0 / 60.0);
    rt.frame(3.0 / 60.0);
    rt.settle_all();
    assert!(rt.state.hub.view.open.contains("steam:1:1"));
    assert!(!hub_unread(&rt, "steam:1:1"));
    let after = rect(&rt, &row);
    assert!(after[3] > before[3], "{before:?} then {after:?}");
    // The whole note is inside its row: nothing spills into the next one.
    let body = rect(&rt, &format!("{row}-body"));
    assert!(body[1] + body[3] <= after[1] + after[3] + 0.5);
    rt.click(&format!("{row}-more"));
    rt.frame(3.0 / 60.0);
    assert!(rt.state.hub.view.open.is_empty());
}

#[test]
fn hub_mark_all_read_marks_only_what_the_filters_show() {
    let mut rt = hub_runtime();
    assert_eq!(rt.state.hub.unread(), 3);
    rt.click("hub-filter-source-steam");
    rt.frame(2.0 / 60.0);
    assert_eq!(rt.state.hub.view.sources, vec![crate::hub::Source::Steam]);
    rt.click("hub-mark-all");
    rt.frame(3.0 / 60.0);
    // The Steam note is read; the commit one, which the filter hid, is not, and neither is the
    // inactive mod's, which the scope hid.
    assert!(!hub_unread(&rt, "steam:1:1"));
    assert!(hub_unread(&rt, "git:made:1"));
    assert!(hub_unread(&rt, "about:made:2"));
    assert_eq!(rt.state.hub.unread(), 2);
}

#[test]
fn hub_filter_pills_change_scope_kinds_and_unread() {
    let mut rt = hub_runtime();
    let inactive = row_key(&rt, "about:made:2");
    assert!(
        rt.find(&inactive).is_none(),
        "an inactive mod's news is out of the active list"
    );
    rt.click("hub-filter-scope-installed");
    rt.frame(2.0 / 60.0);
    assert_eq!(rt.state.hub.view.scope, crate::hub::view::Scope::Installed);
    assert!(rt.find(&inactive).is_some());
    rt.click("hub-filter-source-about");
    rt.frame(3.0 / 60.0);
    assert!(rt.find(&row_key(&rt, "steam:1:1")).is_none());
    rt.click("hub-filter-source-all");
    rt.click("hub-filter-since-7");
    rt.frame(4.0 / 60.0);
    assert!(rt.find(&row_key(&rt, "steam:2:2")).is_none(), "40 days old");
    rt.click("hub-filter-since-all");
    rt.click("hub-filter-unread");
    rt.frame(5.0 / 60.0);
    assert!(rt.state.hub.view.unread_only);
    assert!(rt.find(&row_key(&rt, "release:made:1")).is_none(), "read");
    assert!(rt.find(&row_key(&rt, "git:made:1")).is_some());
}

#[test]
fn hub_rail_counts_the_active_list_only_and_every_row_has_its_keys() {
    let mut rt = hub_runtime();
    // Two unread in the load order and one in an inactive mod, which doesn't nag.
    assert_eq!(rt.state.hub.unread(), 3);
    assert_eq!(crate::hub::view::feed(&rt.state).rail, 2);
    assert!(rt.find("tab-hub-mark").is_some(), "the pill is on the rail");
    rt.click("hub-filter-scope-installed");
    rt.frame(2.0 / 60.0);
    let feed = crate::hub::view::feed(&rt.state);
    assert_eq!((feed.rail, feed.unread), (2, 3));
    for line in &feed.lines {
        if let crate::hub::view::Line::Item(i) = line {
            let row = row_key(&rt, &rt.state.hub.items[*i].id);
            for part in ["", "-source", "-title", "-when", "-dot", "-menu"] {
                assert!(rt.find(&format!("{row}{part}")).is_some(), "{row}{part}");
            }
        }
    }
    // Reading everything clears the pill.
    rt.click("hub-mark-all");
    rt.frame(3.0 / 60.0);
    assert!(rt.find("tab-hub-mark").is_none());
}

#[test]
fn hub_open_marks_read_and_asks_the_opener() {
    let mut rt = hub_runtime();
    rt.state
        .apply(&Action::HubOpen {
            id: "steam:1:1".into(),
        })
        .unwrap();
    assert!(!hub_unread(&rt, "steam:1:1"));
    assert!(matches!(
        rt.state.opening.last(),
        Some(crate::info::Opening::Page(p)) if p.starts_with("https://")
    ));
    let no_page = rt.state.apply(&Action::HubOpen {
        id: "about:made:1".into(),
    });
    assert!(no_page.is_err());
}

#[test]
fn ctrl_0_goes_to_the_tenth_tab_and_hub_stays_second() {
    let tabs = crate::layout::Screen::TABS;
    assert_eq!(tabs[1], layout::Screen::Hub);
    let mut rt = runtime(app());
    let cmd = rune::Mods {
        ctrl: true,
        ..Default::default()
    };
    press(&mut rt, rune::Key::Command('0'), cmd);
    assert_eq!(rt.state.screen, tabs[9]);
    press(&mut rt, rune::Key::Command('2'), cmd);
    assert_eq!(rt.state.screen, layout::Screen::Hub);
}

#[test]
fn a_hub_row_keeps_its_height_with_or_without_a_preview() {
    // Made-up mods have no preview, so every row draws its glyph; the glyph box is the
    // picture's size, so a loaded picture can't change a row's height.
    let rt = hub_runtime();
    let feed = crate::hub::view::feed(&rt.state);
    for line in &feed.lines {
        if let crate::hub::view::Line::Item(i) = line {
            let key = row_key(&rt, &rt.state.hub.items[*i].id);
            let icon = rect(&rt, &format!("{key}-icon"));
            assert_eq!((icon[2], icon[3]), (36.0, 24.0), "{key}");
        }
    }
}

fn hub_feed_app() -> App {
    let mut a = app();
    crate::hub::made_up_feed(&mut a, crate::launches::now());
    a.apply(&Action::Screen {
        screen: layout::Screen::Hub,
    })
    .unwrap();
    a
}

/// The Hub in a window whose pop-up menus are drawn in it, as the real one's are.
fn hub_popup_runtime(size: (f32, f32)) -> Runtime<App> {
    let mut rt = rune::App::new(rune::AppSpec::new("test", size, hub_feed_app, ui::view))
        .on_popup_menu(|s, request, _| s.row_popup = Some(request))
        .in_window_popup_menus(true)
        .headless_runtime(size, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt
}

#[test]
fn a_hub_rows_menu_reads_opens_and_mutes_and_fits_the_window_at_900() {
    let mut rt = hub_popup_runtime((900.0, 760.0));

    // The ⋯ is the row's last control, at the window's right edge: its menu opens inside.
    let row = row_key(&rt, "steam:1:1");
    let dots = rect(&rt, &format!("{row}-menu"));
    assert!(dots[0] + dots[2] <= 900.0, "{dots:?}");
    rt.click(&format!("{row}-menu"));
    rt.frame(2.0 / 60.0);
    rt.frame(3.0 / 60.0);
    for id in ["hub-read", "hub-open", "hub-mute"] {
        let at = rect(&rt, &format!("mod-context-item-{id}"));
        assert!(
            at[0] >= 0.0 && at[1] >= 0.0 && at[0] + at[2] <= 900.0 && at[1] + at[3] <= 760.0,
            "{id} {at:?} is clipped by the window"
        );
    }

    // Mark read from the menu.
    assert!(hub_unread(&rt, "steam:1:1"));
    rt.click("mod-context-item-hub-read");
    rt.frame(4.0 / 60.0);
    assert!(!hub_unread(&rt, "steam:1:1"));
    assert!(rt.find("mod-context-item-hub-read").is_none(), "it closed");

    // Mute this mod hides the row.
    rt.click(&format!("{row}-menu"));
    rt.frame(5.0 / 60.0);
    rt.frame(6.0 / 60.0);
    rt.click("mod-context-item-hub-mute");
    rt.frame(7.0 / 60.0);
    rt.frame(8.0 / 60.0);
    assert!(rt.find(&row).is_none(), "its news is hidden");
    assert!(!rt.state.hub.seen.muted.is_empty());
}

#[test]
fn a_hub_rows_menu_near_the_bottom_of_a_short_window_stays_inside_it() {
    let mut rt = hub_popup_runtime((900.0, 520.0));
    // The lowest row on show, whichever it is.
    let feed = crate::hub::view::feed(&rt.state);
    let lowest = feed
        .lines
        .iter()
        .filter_map(|l| match l {
            crate::hub::view::Line::Item(i) => Some(rt.state.hub.items[*i].id.clone()),
            _ => None,
        })
        .filter_map(|id| {
            let key = format!("hub-row-{}-menu", ui::hub::hash(&id));
            rt.find(&key).map(|_| key)
        })
        .filter(|key| {
            let at = rect(&rt, key);
            at[1] + at[3] <= 480.0
        })
        .max_by(|a, b| rect(&rt, a)[1].total_cmp(&rect(&rt, b)[1]))
        .unwrap();
    rt.click(&lowest);
    rt.frame(2.0 / 60.0);
    rt.frame(3.0 / 60.0);
    let at = rect(&rt, "mod-context-item-hub-mute");
    assert!(
        at[1] >= 0.0 && at[1] + at[3] <= 520.0 && at[0] + at[2] <= 900.0,
        "{at:?} is clipped by the window"
    );
}

const LINK: &str = "https://steamcommunity.com/sharedfiles/filedetails/?id=2000001";

fn about_runtime() -> Runtime<App> {
    let mut a = app();
    a.selected = Some(15);
    runtime(a)
}

#[test]
fn a_link_in_a_description_opens_through_the_open_link_action() {
    let mut rt = about_runtime();
    rt.click(LINK);
    rt.frame(2.0 / 60.0);
    // Headless runs record pages instead of opening them; the action said it did.
    assert_eq!(
        rt.state.shell.history.front().unwrap().text,
        "Opened the page"
    );
    assert!(rt.state.opening.is_empty());
}

#[test]
fn selecting_the_description_and_copying_gives_its_text() {
    let mut rt = about_runtime();
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|_, tx| tx.select_all_text("details-about-text"));
    rt.frame(2.0 / 60.0);
    rt.key(rune::KeyEvent {
        key: rune::Key::Command('c'),
        mods: rune::Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.frame(3.0 / 60.0);
    let copied = clipboard.text().map(|t| t.to_string()).unwrap_or_default();
    assert!(copied.contains("Features"), "{copied:?}");
    assert!(copied.contains(LINK), "{copied:?}");
}

/// A pointer drag on a control with `on_drag`: press, move in steps, release.
fn slide(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) {
    let mut t = 2.0;
    rt.pointer_down(from.0, from.1);
    rt.frame(t / 60.0);
    for step in 1..=4 {
        t += 1.0;
        let f = step as f32 / 4.0;
        rt.pointer_move(from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
        rt.frame(t / 60.0);
    }
    rt.pointer_up(to.0, to.1);
    rt.frame((t + 1.0) / 60.0);
}

/// A made-up colony with real small pictures, a project open over it, in the window.
fn timelapse_runtime(name: &str, size: (f32, f32)) -> Runtime<App> {
    let mut a = app();
    a.mod_settings.own = Some(
        std::env::temp_dir().join(format!("rimhub-ui-timelapse-{name}-{}", std::process::id())),
    );
    assert!(crate::timelapse::editor::made_up_project(&mut a, 12));
    let mut rt = Runtime::new(a, ui::view, size, Env::new(true, 1.0));
    rt.on_key = Some(ui::on_key);
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt
}

#[test]
fn the_preview_leaves_the_transport_and_scrub_bar_on_screen_in_any_window() {
    for size in [
        (2000.0, 1050.0),
        (1280.0, 640.0),
        (900.0, 560.0),
        (700.0, 900.0),
    ] {
        for source in [false, true] {
            let mut rt = timelapse_runtime("fits", size);
            if source {
                let edit = crate::timelapse::editor::Edit {
                    size: Some(crate::timelapse::project::Size::Source),
                    ..Default::default()
                };
                rt.state.apply(&Action::TimelapseEdit { edit }).unwrap();
                rt.frame(1.0 / 60.0);
                rt.settle_all();
                rt.frame(1.0 / 60.0);
            }
            let at = format!("{size:?} source={source}");
            let [px, py, pw, ph] = rect(&rt, "timelapse-preview");
            let [_, sy, _, sh] = rect(&rt, "timelapse-scrub");
            let [_, _, _, ty_h] = rect(&rt, "timelapse-play");
            assert!(
                px >= 0.0 && px + pw <= size.0,
                "{at}: preview inside the width"
            );
            assert!(py + ph <= sy, "{at}: preview above the scrub bar");
            // The status bar takes the foot of the window.
            assert!(
                sy + sh <= size.1 - 24.0,
                "{at}: scrub bar on screen ({sy}+{sh})"
            );
            assert!(ty_h > 0.0);
        }
    }
}

#[test]
fn dragging_the_scrub_bar_moves_the_playhead_and_the_keys_play_and_step() {
    let mut rt = timelapse_runtime("scrub", SIZE);
    let total = rt.state.timelapse.editor.as_ref().unwrap().sel.play.len();
    let [x, y, w, h] = rect(&rt, "timelapse-scrub");
    slide(&mut rt, (x + 4.0, y + h / 2.0), (x + w / 2.0, y + h / 2.0));
    let at = rt.state.timelapse.editor.as_ref().unwrap().play.at;
    let middle = (total - 1) / 2;
    assert!(at.abs_diff(middle) <= 2, "{at} near {middle} of {total}");
    // The arrows step, Home and End jump, Space plays and pauses.
    let now = |rt: &Runtime<App>| rt.state.timelapse.editor.as_ref().unwrap().play.at;
    press(&mut rt, rune::Key::Home, rune::Mods::default());
    assert_eq!(now(&rt), 0);
    press(&mut rt, rune::Key::Right, rune::Mods::default());
    assert_eq!(now(&rt), 1);
    press(&mut rt, rune::Key::Left, rune::Mods::default());
    assert_eq!(now(&rt), 0);
    press(&mut rt, rune::Key::End, rune::Mods::default());
    assert_eq!(now(&rt), total - 1);
    press(&mut rt, rune::Key::Text(" ".into()), rune::Mods::default());
    assert!(rt.state.timelapse.editor.as_ref().unwrap().play.playing);
    press(&mut rt, rune::Key::Text(" ".into()), rune::Mods::default());
    assert!(!rt.state.timelapse.editor.as_ref().unwrap().play.playing);
    // The buttons are keyed and do the same.
    rt.click("timelapse-play");
    rt.frame(0.5);
    assert!(rt.state.timelapse.editor.as_ref().unwrap().play.playing);
}

#[test]
fn dragging_the_picture_pans_the_crop_and_the_range_bar_moves_its_nearer_end() {
    let mut rt = timelapse_runtime("crop", SIZE);
    rt.state
        .apply(&Action::TimelapseEdit {
            edit: crate::timelapse::editor::Edit {
                zoom: Some(2.0),
                ..Default::default()
            },
        })
        .unwrap();
    rt.frame(0.5);
    let before = rt.state.timelapse.editor.as_ref().unwrap().project.view;
    let [x, y, w, h] = rect(&rt, "timelapse-preview");
    slide(
        &mut rt,
        (x + w / 2.0, y + h / 2.0),
        (x + w / 2.0 + 60.0, y + h / 2.0),
    );
    let after = rt.state.timelapse.editor.as_ref().unwrap().project.view;
    assert!(
        after.x < before.x,
        "dragging right moves the view left: {before:?} {after:?}"
    );
    // The range bar: a press and drag near the right end moves the end back.
    let [x, y, w, h] = rect(&rt, "timelapse-range");
    slide(
        &mut rt,
        (x + w - 6.0, y + h / 2.0),
        (x + w * 0.6, y + h / 2.0),
    );
    let p = &rt.state.timelapse.editor.as_ref().unwrap().project;
    assert!(
        p.to.is_some() && p.from.is_none(),
        "{:?} {:?}",
        p.from,
        p.to
    );
    assert!(rt.state.timelapse.editor.as_ref().unwrap().sel.play.len() < 35);
}

fn tour_runtime() -> Runtime<App> {
    let mut a = app();
    a.apply(&Action::TourStart).unwrap();
    let mut rt = runtime(a);
    // The anchors report where they were drawn on a frame, and the callout follows on the next.
    for n in 2..6 {
        rt.frame(n as f64 / 60.0);
    }
    rt
}

#[test]
fn the_tour_points_at_the_rail_and_next_and_skip_work_by_click() {
    let mut rt = tour_runtime();
    assert_eq!(rt.state.tour.target().map(|(k, _)| k), Some("rail"));
    rt.find("tour-highlight")
        .expect("a cut-out around the rail");
    rt.click("tour-next");
    rt.frame(8.0 / 60.0);
    assert_eq!(rt.state.tour.step, Some(1));
    rt.click("tour-back");
    rt.frame(9.0 / 60.0);
    assert_eq!(rt.state.tour.step, Some(0));
    rt.click("tour-skip");
    rt.frame(10.0 / 60.0);
    assert!(!rt.state.tour.is_on());
    assert!(rt.state.settings.prefs.tour_seen);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("tour-dialog"))
    );
}

#[test]
fn the_tour_steps_with_arrow_keys_and_escape_skips() {
    let mut rt = tour_runtime();
    let key = |rt: &mut Runtime<App>, key, n: f64| {
        rt.key(rune::KeyEvent {
            key,
            mods: Default::default(),
        });
        rt.frame(n / 60.0);
    };
    key(&mut rt, rune::Key::Right, 8.0);
    assert_eq!(rt.state.tour.step, Some(1));
    key(&mut rt, rune::Key::Left, 9.0);
    assert_eq!(rt.state.tour.step, Some(0));
    key(&mut rt, rune::Key::Escape, 10.0);
    assert!(!rt.state.tour.is_on());
    assert!(rt.state.settings.prefs.tour_seen);
}

#[test]
fn the_last_step_says_done() {
    let mut rt = tour_runtime();
    let last = crate::tour::STEPS.len() - 1;
    rt.update(|s, _| {
        s.apply(&Action::TourStep { to: last }).unwrap();
    });
    rt.frame(8.0 / 60.0);
    rt.frame(9.0 / 60.0);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("tour-next")),
        "the last step has Done, not Next"
    );
    rt.click("tour-done");
    rt.frame(10.0 / 60.0);
    assert!(!rt.state.tour.is_on());
}

#[test]
fn shortcuts_stay_out_of_the_tour_and_a_gone_anchor_is_not_lit() {
    let mut rt = tour_runtime();
    rt.key(rune::KeyEvent {
        key: rune::Key::Command('k'),
        mods: rune::Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.frame(8.0 / 60.0);
    assert!(!rt.state.palette.open, "Ctrl+K waits for the tour");
    // The rail goes away with a change to tabs: its rect must not stay lit.
    assert_eq!(rt.state.tour.target().map(|(k, _)| k), Some("rail"));
    rt.update(|s, _| {
        s.apply(&Action::Navigation {
            nav: crate::prefs::Nav::Tabs,
        })
        .unwrap();
    });
    rt.frame(9.0 / 60.0);
    rt.frame(10.0 / 60.0);
    assert_ne!(rt.state.tour.target().map(|(k, _)| k), Some("rail"));
}

#[test]
fn workshop_filters_align_and_screen_back_returns_to_the_browser() {
    let mut rt = runtime(App::demo());
    rt.click("tab-workshop");
    rt.frame(0.1);
    rt.settle_all();
    rt.frame(0.2);
    let a = rect(&rt, "workshop-hide-installed");
    let b = rect(&rt, "workshop-hide-unowned");
    assert!((a[0] - b[0]).abs() < 1.0 && a[1] + a[3] <= b[1]);
    let before = rt.state.settings.prefs.workshop_hide_installed;
    rt.click("workshop-hide-installed-label");
    rt.frame(0.3);
    assert_ne!(rt.state.settings.prefs.workshop_hide_installed, before);
    rt.click("workshop-downloads");
    rt.frame(0.4);
    assert_eq!(rt.state.screen, layout::Screen::Downloads);
    rt.click("screen-back");
    rt.frame(0.5);
    assert_eq!(rt.state.screen, layout::Screen::Workshop);
}

#[test]
fn lists_keep_import_and_history_separate_from_saved_lists() {
    let mut a = App::demo();
    a.show(layout::Screen::Lists);
    a.lists.name = rune::TextEdit::new("Existing");
    a.apply(&Action::ListsSection {
        section: crate::lists::Section::Transfer,
    })
    .unwrap();
    let rt = runtime(a);
    assert!(rect(&rt, "lists-import-name")[2] > 0.0);
    assert!(rt.state.lists.import_name.text.is_empty());
    assert_eq!(rt.state.lists.name.text, "Existing");
}

#[test]
fn hub_opens_the_selected_workshop_item_in_one_click() {
    let mut rt = hub_runtime();
    let id = rt.state.workshop.discoveries[0].id.clone();
    let [x, _, width, _] = rect(&rt, "hub-discover");
    assert!(
        x >= 720.0 && x + width <= 1441.0 && width >= 320.0,
        "{x} {width}"
    );
    rt.click("hub-discovery-0");
    rt.frame(2.0 / 60.0);
    assert_eq!(rt.state.screen, layout::Screen::Workshop);
    assert_eq!(rt.state.workshop.selected, Some(id));
}

/// A game RimHub started a minute ago is running, "Ask after games" is on, a made-up server takes
/// reports, and the first `n` active mods have package IDs a report can carry. On the Saves tab,
/// a single-panel tab, as in the layout the bug was reported with.
fn game_under_way(n: usize) -> (App, Vec<u32>, std::sync::Arc<crate::reports::Fake>) {
    let mut app = app();
    app.settings.prefs.assistant.bubble = false;
    let fake = std::sync::Arc::new(crate::reports::Fake::default());
    app.reports.use_sender(fake.clone());
    app.apply(&Action::ReportsUrl {
        url: "http://reports.test".into(),
    })
    .unwrap();
    app.apply(&Action::ReportsAsk { on: true }).unwrap();
    app.apply(&Action::Screen {
        screen: layout::Screen::Saves,
    })
    .unwrap();
    let uids: Vec<u32> = app.mods.list(Side::Active)[..n].to_vec();
    let chosen = uids.clone();
    app.mods.learn(|uid, m| {
        let Some(at) = chosen.iter().position(|&u| u == uid) else {
            return false;
        };
        m.id = format!("madeup.mod{at}");
        true
    });
    let ids = uids
        .iter()
        .map(|&u| crate::model::rule_key(app.mods.get(u).unwrap()))
        .collect();
    app.live.running = true;
    let now = crate::launches::now();
    app.sessions.observe_at(
        true,
        Some(crate::session::Session {
            time: now - 60,
            ids,
            ..Default::default()
        }),
        true,
        now,
        "",
    );
    (app, uids, fake)
}

fn step(rt: &mut Runtime<App>) {
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
}

/// Whether `key` is laid out and not on its way out.
fn shown(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements()
        .into_iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

/// Answer about mods, three answers, review, Send: the click path of the report.
fn answer_and_send(rt: &mut Runtime<App>, uids: &[u32]) {
    rt.click("play-answer");
    step(rt);
    for &u in &uids[..3] {
        rt.click(&format!("survey-row-{u}-worked"));
        step(rt);
    }
    rt.click("survey-review");
    step(rt);
    assert!(rt.state.reports.reviewing.is_some(), "{}", rt.state.notice);
    rt.click("review-send");
    step(rt);
}

#[test]
fn after_send_the_survey_stays_at_the_questions_and_answer_about_mods_works_again() {
    let (app, uids, fake) = game_under_way(20);
    let mut rt = runtime(app);
    answer_and_send(&mut rt, &uids);
    assert_eq!(fake.posted.lock().unwrap().len(), 1);
    // No page about the send: the questions again, and the indicator says it went.
    assert!(shown(&rt, "panel-survey"), "the survey stays in view");
    assert!(shown(&rt, "survey-review") && !shown(&rt, "review-send"));
    let sent = rt.state.reports.sends.last().cloned().expect("a send");
    assert_eq!(sent.state, crate::reports::Delivery::Sent);
    assert_eq!(sent.lines.len(), 3);
    assert!(shown(&rt, "answers-indicator"));
    assert!(
        !shown(&rt, "assistant-bubble"),
        "it would cover the survey's buttons"
    );

    // The three sent answers are marked and at the end, Review has nothing new to send, and a
    // changed one can be sent.
    let rows = crate::session::rows(&rt.state);
    let sent: Vec<u32> = rows
        .iter()
        .filter(|r| r.note == crate::session::Note::Sent)
        .map(|r| r.uid)
        .collect();
    assert_eq!(sent.len(), 3);
    assert!(rows[rows.len() - 3..].iter().all(|r| sent.contains(&r.uid)));
    assert!(!rows[..rows.len() - 3].iter().any(|r| sent.contains(&r.uid)));
    assert_eq!(rt.state.sessions.to_send(), 0);
    assert!(shown(&rt, "survey-sent-note"));
    // Found by searching, as a long list would need.
    let name = rt.state.mods.get(uids[1]).unwrap().name.clone();
    rt.state
        .apply(&Action::SurveySearch { text: name })
        .unwrap();
    step(&mut rt);
    rt.click(&format!("survey-row-{}-didnt", uids[1]));
    step(&mut rt);
    assert_eq!(rt.state.sessions.to_send(), 1);
    rt.click("survey-review");
    step(&mut rt);
    rt.click("review-send");
    step(&mut rt);
    let posted = fake.posted.lock().unwrap().clone();
    assert_eq!(posted.len(), 2);
    let second: serde_json::Value = serde_json::from_str(&posted[1].1).unwrap();
    assert_eq!(
        second["answers"].as_array().unwrap().len(),
        1,
        "only the change"
    );
    assert_eq!(second["answers"][0]["worked"], false);

    // Closed, then Answer about mods: the survey again, at the questions, answers kept.
    rt.click("survey-cancel");
    step(&mut rt);
    assert!(!shown(&rt, "panel-survey"));
    assert!(rt.state.sessions.survey.is_none());
    for _ in 0..2 {
        rt.click("play-answer");
        step(&mut rt);
        assert!(shown(&rt, "panel-survey"), "{}", rt.state.notice);
        assert!(shown(&rt, "survey-review"));
        assert_eq!(rt.state.sessions.draft.answered(), 3);
        assert_eq!(rt.state.sessions.sent_count(), 3);
        // Pressed while the survey is open on another tab, it comes to this one only.
        rt.state
            .apply(&Action::Screen {
                screen: layout::Screen::Mods,
            })
            .unwrap();
        step(&mut rt);
    }
    assert!(rt.state.layout.contains(&Panel::Survey));
    assert!(
        rt.state
            .stashed
            .values()
            .all(|l| !l.contains(&Panel::Survey)),
        "one survey, on the tab showing"
    );
}

#[test]
fn in_the_window_the_indicator_says_sending_then_sent() {
    let (mut app, uids, _) = game_under_way(20);
    app.waker = Some(std::sync::Arc::new(|| {}));
    let mut rt = runtime(app);
    answer_and_send(&mut rt, &uids);
    assert!(shown(&rt, "survey-review"), "still at the questions");
    assert_eq!(indicator_says(&rt), "Sending…");
    let mut landed = false;
    for _ in 0..400 {
        rt.state.poll();
        if rt.state.reports.sends.last().map(|r| &r.state) == Some(&crate::reports::Delivery::Sent)
        {
            landed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(landed, "{:?}", rt.state.reports.sends);
    step(&mut rt);
    assert_eq!(indicator_says(&rt), "Sent 3 answers");
    assert!(shown(&rt, "panel-survey") && shown(&rt, "survey-review"));
}

/// What the top bar's indicator says, from its accessible label.
fn indicator_says(rt: &Runtime<App>) -> String {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("answers-indicator"))
        .and_then(|e| e.label.clone())
        .unwrap_or_default()
}

/// The answers page as a player uses it: mark, review, Send. The page stays on the list, and
/// the indicator's queue lists what is left and what went; every way out of it does something.
#[test]
fn the_send_queue_opens_from_the_indicator_and_every_way_out_works() {
    let mut app = app();
    app.reports.store.key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into();
    app.apply(&Action::ReportsUrl {
        url: "https://reports.example".into(),
    })
    .unwrap();
    let uids: Vec<u32> = app
        .mods
        .list(Side::Active)
        .iter()
        .copied()
        .filter(|&u| {
            app.mods
                .get(u)
                .is_some_and(|m| !crate::model::is_official(m))
        })
        .take(5)
        .collect();
    // Package IDs and versions a report can carry, as the answers scenes give them.
    app.mods.learn(|uid, m| {
        let Some(at) = uids.iter().position(|&u| u == uid) else {
            return false;
        };
        m.id = format!("madeup.queue{at}");
        m.version = "1.2.3".into();
        true
    });
    let mut rt = runtime(app);
    rt.on_key = Some(ui::on_key);
    rt.state.apply(&Action::AnswersOpen).unwrap();
    step(&mut rt);
    for &u in &uids[..3] {
        rt.click(&format!("answers-row-{u}-worked"));
        step(&mut rt);
    }
    assert_eq!(indicator_says(&rt), "3 answers to send");

    // Review, then Back: the list again.
    rt.click("answers-review");
    step(&mut rt);
    assert!(shown(&rt, "review-send"));
    rt.click("review-back");
    step(&mut rt);
    assert!(shown(&rt, "answers-rows") && !shown(&rt, "review-send"));

    // Review, then Send: still the list, the three marked sent, no page about the send.
    rt.click("answers-review");
    step(&mut rt);
    rt.click("review-send");
    step(&mut rt);
    assert!(shown(&rt, "answers-rows"), "{}", rt.state.notice);
    assert!(!shown(&rt, "review-send"));
    for &u in &uids[..3] {
        assert!(matches!(
            crate::reports::mark_state(&rt.state, u),
            Some(crate::reports::MarkState::Sent { .. })
        ));
    }
    assert_eq!(indicator_says(&rt), "Sent 3 answers");

    // Two more marks, then the queue from the indicator.
    for &u in &uids[3..5] {
        rt.click(&format!("answers-row-{u}-worked"));
        step(&mut rt);
    }
    assert_eq!(indicator_says(&rt), "2 answers to send");
    let open = |rt: &mut Runtime<App>| {
        rt.click("answers-indicator");
        step(rt);
        assert!(rt.state.reports.queue_open);
        assert!(shown(rt, "answers-queue-review"));
    };
    open(&mut rt);
    for key in [
        format!("answers-queue-row-{}", uids[3]),
        format!("answers-queue-row-{}", uids[4]),
        "answers-queue-send-1".into(),
        "answers-queue-clear".into(),
        "answers-queue-page".into(),
    ] {
        assert!(shown(&rt, &key), "{key}");
    }
    // The indicator again closes it.
    rt.click("answers-indicator");
    step(&mut rt);
    assert!(!rt.state.reports.queue_open && !shown(&rt, "answers-queue-review"));
    // Escape closes it.
    open(&mut rt);
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: Default::default(),
    });
    step(&mut rt);
    assert!(!rt.state.reports.queue_open && !shown(&rt, "answers-queue-review"));
    // A press outside closes it.
    open(&mut rt);
    rt.pointer_down(500.0, 600.0);
    rt.pointer_up(500.0, 600.0);
    step(&mut rt);
    assert!(!rt.state.reports.queue_open && !shown(&rt, "answers-queue-review"));
    // Its own close button closes it.
    open(&mut rt);
    rt.click("close");
    step(&mut rt);
    assert!(!rt.state.reports.queue_open && !shown(&rt, "answers-queue-review"));

    // Remove takes the answer out of what is to send.
    open(&mut rt);
    rt.click(&format!("answers-queue-remove-{}", uids[4]));
    step(&mut rt);
    assert_eq!(crate::reports::pending_count(&rt.state), 1);
    assert!(!shown(&rt, &format!("answers-queue-row-{}", uids[4])));
    assert!(shown(&rt, &format!("answers-queue-row-{}", uids[3])));

    // Clear takes the finished send away; the queue stays open on what is left.
    rt.click("answers-queue-clear");
    step(&mut rt);
    assert!(rt.state.reports.sends.is_empty());
    assert!(!shown(&rt, "answers-queue-send-1") && !shown(&rt, "answers-queue-clear"));

    // All mod answers goes to the page and closes the queue.
    rt.state
        .apply(&Action::Screen {
            screen: layout::Screen::Mods,
        })
        .unwrap();
    step(&mut rt);
    open(&mut rt);
    rt.click("answers-queue-page");
    step(&mut rt);
    assert_eq!(rt.state.screen, layout::Screen::Answers);
    assert!(!rt.state.reports.queue_open && shown(&rt, "answers-rows"));

    // Review and send opens the review of what is left, from anywhere.
    rt.state
        .apply(&Action::Screen {
            screen: layout::Screen::Mods,
        })
        .unwrap();
    step(&mut rt);
    open(&mut rt);
    rt.click("answers-queue-review");
    step(&mut rt);
    assert_eq!(rt.state.screen, layout::Screen::Answers);
    assert!(shown(&rt, "review-send") && !rt.state.reports.queue_open);
    assert_eq!(rt.state.reports.reviewing.as_ref().unwrap().lines.len(), 1);
    rt.click("review-send");
    step(&mut rt);
    assert_eq!(indicator_says(&rt), "Sent 1 answer");

    // Once that is cleared too, nothing is left to show: the indicator goes.
    open(&mut rt);
    rt.click("answers-queue-clear");
    step(&mut rt);
    assert!(!shown(&rt, "answers-indicator"));
    assert!(!shown(&rt, "answers-queue-review"));
}

#[test]
fn answers_sent_before_a_restart_show_as_sent_in_the_same_game_and_after_it() {
    let (app, uids, _) = game_under_way(20);
    let mut rt = runtime(app);
    answer_and_send(&mut rt, &uids);
    let store = rt.state.reports.store.clone();
    let session = rt.state.sessions.under_way().cloned().unwrap();
    // RimHub restarts while the game runs: only reports.json remembers.
    let (mut again, _, _) = game_under_way(20);
    again.reports.store = store;
    again.sessions = Default::default();
    let ids = session.ids.clone();
    again.sessions.observe_at(
        true,
        Some(crate::session::Session {
            time: session.time,
            ids,
            ..Default::default()
        }),
        true,
        session.time,
        "",
    );
    let mut rt = runtime(again);
    rt.click("play-answer");
    step(&mut rt);
    let check = |s: &App| {
        assert_eq!(s.sessions.sent_count(), 3);
        assert_eq!(s.sessions.draft.answered(), 3);
        assert_eq!(s.sessions.to_send(), 0);
        let rows = crate::session::rows(s);
        assert!(
            rows[rows.len() - 3..]
                .iter()
                .all(|r| r.note == crate::session::Note::Sent)
        );
    };
    check(&rt.state);
    assert!(shown(&rt, "survey-sent-note"));
    assert!(
        rt.state.apply(&Action::SurveyPreview).is_err(),
        "nothing new to send"
    );
    // The game ends after one more restart: the after-game survey knows them too.
    let store = rt.state.reports.store.clone();
    let (mut after, _, _) = game_under_way(20);
    after.reports.store = store;
    after.sessions = Default::default();
    after
        .sessions
        .observe_at(true, Some(session.clone()), true, session.time, "");
    let game = after.mods.current_game();
    after.live.running = false;
    after
        .sessions
        .observe_at(false, None, true, crate::launches::now(), &game);
    after.apply(&Action::SurveyOpen).unwrap();
    check(&after);
}

#[test]
fn the_answers_list_goes_back_to_the_top_when_it_lists_something_else() {
    use crate::answers::{Filter, Sort};
    let mut app = App::demo();
    app.apply(&Action::AnswersOpen).unwrap();
    let mut rt = runtime(app);
    let mut t = 1.0;
    rt.poll = Some(|s: &mut App, _, tx| crate::ui::answers::reset_scroll(s, tx));
    let first = crate::answers::shown(&rt.state).rows[0].uid;
    let first_key = format!("answers-row-{first}");
    for by in [Sort::Name, Sort::LoadOrder] {
        let [x, y, w, h] = rect(&rt, "answers-list");
        rt.wheel(x + w / 2.0, y + h / 2.0, -3_000.0);
        frames(&mut rt, &mut t);
        assert!(!shown(&rt, &first_key), "scrolled away from the top");
        rt.state.apply(&Action::AnswersSort { by }).unwrap();
        frames(&mut rt, &mut t);
    }
    assert!(shown(&rt, &first_key), "back at the top");
    let [x, y, w, h] = rect(&rt, "answers-list");
    rt.wheel(x + w / 2.0, y + h / 2.0, -3_000.0);
    frames(&mut rt, &mut t);
    rt.state
        .apply(&Action::AnswersFilter { show: Filter::All })
        .unwrap();
    frames(&mut rt, &mut t);
    assert!(shown(&rt, &first_key), "back at the top");
}

/// Half a second of frames: long enough for a wheel's smooth scroll to arrive.
fn frames(rt: &mut Runtime<App>, t: &mut f64) {
    for _ in 0..30 {
        *t += 1.0 / 60.0;
        rt.frame(*t);
    }
}

#[test]
fn startup_shows_status_until_the_scan_returns() {
    let mut shell = App::with(Mods::new(vec![], vec![]), "");
    let (_sender, receiver) = std::sync::mpsc::channel();
    shell.startup = Some(crate::agent::Startup::Reading(receiver));
    assert!(!crate::agent::poll_scan(&mut shell));
    let rt = runtime(shell);
    assert!(rect(&rt, "startup-loading")[2] > 0.0);
}

fn command(c: char) -> (rune::Key, rune::Mods) {
    let mods = rune::Mods {
        ctrl: true,
        cmd: cfg!(target_os = "macos"),
        ..Default::default()
    };
    (rune::Key::Command(c), mods)
}

/// Ctrl+F puts the caret in the box of the screen on show, not only on Mods.
#[test]
fn ctrl_f_reaches_the_search_box_of_every_screen_that_has_one() {
    use crate::layout::Screen;
    type Read = fn(&App) -> &str;
    let cases: [(Screen, Read); 7] = [
        (Screen::Lists, |s| &s.filter.text),
        (Screen::Workshop, |s| &s.workshop.query.text),
        (Screen::Find, |s| &s.find.query.text),
        (Screen::ModSettings, |s| &s.mod_settings.search.text),
        (Screen::Settings, |s| &s.options.find.text),
        (Screen::Answers, |s| &s.reports.search.text),
        (Screen::Logs, |s| &s.logs.group_filter.text),
    ];
    for (screen, read) in cases {
        let mut rt = match screen {
            Screen::Logs => logs_runtime(200),
            _ => runtime(app()),
        };
        rt.update(|s, _| {
            s.apply(&match screen {
                Screen::Settings => Action::SettingsOpen,
                Screen::Answers => Action::AnswersOpen,
                Screen::Logs => Action::LogsPage {
                    page: crate::logs::Page::Overview,
                },
                _ => Action::Screen { screen },
            })
            .unwrap();
        });
        rt.frame(later());
        assert_eq!(rt.state.screen, screen);
        let (key, mods) = command('f');
        press(&mut rt, key, mods);
        rt.frame(later());
        press(&mut rt, rune::Key::Text("q".into()), Default::default());
        assert_eq!(read(&rt.state), "q", "{screen:?}");
    }
}

/// A save's or a list's mods are put in the load order away from Mods: Ctrl+S and Ctrl+Z work there.
#[test]
fn the_load_order_is_saved_from_any_screen_and_undone_where_undo_is_offered() {
    use crate::layout::Screen;
    let mut rt = runtime(app());
    let uid = rt.state.mods.list(Side::Active)[1];
    rt.update(|s, _| {
        s.mods.deactivate_many(&[uid]);
    });
    let changes = rt.state.mods.changes();
    assert!(changes > 0);
    let go = |rt: &mut Runtime<App>, screen| {
        rt.update(|s, _| {
            s.apply(&Action::Screen { screen }).unwrap();
        });
        rt.frame(later());
    };
    // Made-up mods refuse the save, which is how a test sees it was asked for.
    for screen in [Screen::Saves, Screen::Workshop, Screen::Textures] {
        go(&mut rt, screen);
        let (key, mods) = command('s');
        press(&mut rt, key, mods);
        assert!(rt.state.notice.contains("made-up mods"), "{screen:?}");
    }
    // Textures says nothing of the load order's undo, so the key leaves it alone.
    let (key, mods) = command('z');
    press(&mut rt, key.clone(), mods);
    assert_eq!(rt.state.mods.changes(), changes);
    go(&mut rt, Screen::Saves);
    press(&mut rt, key, mods);
    assert_eq!(rt.state.mods.changes(), 0);
    let (key, mods) = command('y');
    press(&mut rt, key, mods);
    assert_eq!(rt.state.mods.changes(), changes);
}

/// Save and Play wait while `ModsConfig.xml` differs, so the question is a banner on every
/// screen, and only one is asked when the game emptied the list.
#[test]
fn an_outside_change_is_asked_about_in_a_banner() {
    use crate::layout::Screen;
    let mut rt = runtime(app());
    assert!(rt.find("outside-offer").is_none());
    rt.state.live.outside = Some(vec!["example.outside".into()]);
    for screen in [Screen::Mods, Screen::Saves] {
        rt.update(|s, _| {
            s.apply(&Action::Screen { screen }).unwrap();
        });
        rt.frame(later());
        rt.settle_all();
        rt.frame(later());
        let banner = rect(&rt, "outside-offer");
        assert!(banner[3] >= 28.0 && banner[1] < 120.0, "{banner:?}");
        assert!(rt.find("outside-use").is_some() && rt.find("outside-keep").is_some());
    }
    rt.state.live.reset = Some(vec!["example.last".into()]);
    rt.update(|_, _| {});
    rt.frame(later());
    rt.settle_all();
    rt.frame(later());
    assert!(rt.find("game-reset").is_some());
    assert!(rt.find("outside-offer").is_none());
}

/// Saves are read only when a screen needs them: before that the status bar claims no count.
#[test]
fn the_status_bar_counts_saves_only_once_read() {
    let mut rt = runtime(app());
    assert!(rt.find("status-saves").is_none());
    rt.update(|s, _| {
        s.apply(&Action::Screen {
            screen: crate::layout::Screen::Saves,
        })
        .unwrap();
    });
    rt.frame(later());
    assert!(rt.find("status-saves").is_some());
}

/// At the size RimHub opens at, the filter says what it is and its key, not just a magnifier.
#[test]
fn the_filter_shows_its_hint_at_the_default_layout() {
    let rt = runtime(app());
    assert!(!crate::columns::narrow_header(&rt.state, Side::Inactive));
    assert!(rect(&rt, "filter")[2] >= 180.0);
}
