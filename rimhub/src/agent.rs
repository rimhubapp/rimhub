//! What makes the app easy for an agent to drive and check, on top of Rune's own `--snap`,
//! `--tree` and `--script`:
//!
//! - `--describe` prints the app's state as JSON (panels, the layout tree, counts, problems, the
//!   selected mod) and every action it accepts, then exits without opening a window.
//! - `--actions '<json>'` (or `--actions @file.json`) applies actions by name before the first
//!   frame, so `--actions ... --snap out.png` renders the result of an intent.
//! - `--layout file.json` starts from a layout written by hand or by `--describe`.
//! - `--installed` reads the real mods with `rimstack-core`; `--made-up` uses 2,300 made-up ones.
//!   Release windows default to the installed game; debug builds and headless runs to made-up.
//! - `--fresh` neither reads nor keeps the user's saved layout (headless runs never do).
//! - `--first-run` opens on the first run's steps even when the setup was done.

use serde_json::{Value, json};

use crate::app::{Action, App};
use crate::layout::{self, Panel, Preset};
use crate::model::Side;

/// Rune's flags that mean "no person is watching": such runs leave the saved layout alone.
const HEADLESS: [&str; 6] = [
    "--snap",
    "--tree",
    "--script",
    "--video",
    "--strip",
    "--describe",
];

type Scan = Result<(crate::game::Game, std::time::Duration), String>;

pub enum Startup {
    Waiting,
    Reading(std::sync::mpsc::Receiver<Scan>),
}

pub fn start_scan(app: &mut App, wake: rune::Waker) {
    crate::startup_mark("scan started");
    let overrides = app.settings.prefs.folders.overrides();
    let (send, receive) = std::sync::mpsc::channel();
    app.startup = Some(Startup::Reading(receive));
    app.waker = Some(wake.clone());
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let result = std::panic::catch_unwind(|| match crate::kept_mods::default_file() {
            Some(kept) => crate::game::Game::open_with(&overrides, &kept),
            None => crate::game::Game::read_with(&overrides),
        })
        .unwrap_or_else(|_| Err("Mod scan failed".into()))
        .map(|game| (game, start.elapsed()));
        crate::startup_mark("scan finished");
        if send.send(result).is_ok() {
            wake();
        }
    });
}

pub fn poll_scan(app: &mut App) -> bool {
    let Some(Startup::Reading(receiver)) = &app.startup else {
        return false;
    };
    let result = match receiver.try_recv() {
        Ok(result) => result,
        Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        Err(_) => Err("Mod scan stopped".into()),
    };
    let wake = app.waker.take().expect("scan started with a window");
    *app = initialize(Some((std::mem::take(&mut app.settings), result)));
    crate::setup_window(app, wake);
    true
}

pub fn startup() -> App {
    initialize(None)
}

fn initialize(loaded: Option<(crate::prefs::Settings, Scan)>) -> App {
    let args = rune::extra_args();
    let all: Vec<String> = std::env::args().collect();
    let has = |flag: &str| args.iter().any(|a| a == flag) || all.iter().any(|a| a == flag);
    let value = |flag: &str| {
        let find = |list: &[String]| {
            list.iter()
                .position(|a| a == flag)
                .and_then(|i| list.get(i + 1).cloned())
        };
        find(args).or_else(|| find(&all))
    };
    let headless = rune::is_headless() || HEADLESS.iter().any(|f| has(f));
    // A released build opened from the Start menu is for playing, so it reads the installed
    // game. Debug builds and headless runs stay on the made-up mods unless asked.
    // The player's own window reads their settings first: the game folders they chose in the
    // first run decide where the game is found.
    let player = !headless && !has("--fresh") && value("--layout").is_none();
    let (settings, scan) = match loaded {
        Some((settings, scan)) => (Some(settings), Some(scan)),
        None => (player.then(crate::prefs::Settings::load), None),
    };
    let installed =
        has("--installed") || (!has("--made-up") && !headless && !cfg!(debug_assertions));
    let mut app = if installed {
        let result = if let Some(scan) = scan {
            scan.map(|(game, elapsed)| App::from_game(game, elapsed))
        } else if player && !has("--actions") {
            // Keep scripted runs synchronous. Only a real window has a poll loop.
            let mut shell = App::with(crate::model::Mods::new(vec![], vec![]), "");
            shell.restore_settings(settings.unwrap());
            shell.layout_path = layout::default_path();
            shell.startup = Some(Startup::Waiting);
            return shell;
        } else {
            let folders = settings
                .as_ref()
                .map(|s| s.prefs.folders.clone())
                .unwrap_or_default();
            App::installed_with(&folders.overrides())
        };
        result.unwrap_or_else(|why| {
            eprintln!("rimhub: couldn't read the installed mods ({why}); showing made-up ones");
            // A windowed release has no console, so the status bar says why.
            let mut app = App::demo();
            app.source = rimstack_core::say!("Made-up mods: {}", why);
            app.unread = Some(why);
            app
        })
    } else {
        App::demo()
    };
    app.wants_game = installed;
    if headless {
        app.images.stay_in_place();
        app.textures.preview_images.stay_in_place();
        app.gallery.images.stay_in_place();
    }
    if let Some(path) = value("--layout") {
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|j| crate::setups::decode(&j))
        {
            // A layout file or a shared setup code, without touching the user's saved one.
            Ok(setup) => app.restore_workspace(setup.workspace),
            Err(why) => eprintln!("rimhub: --layout {path}: {why}"),
        }
    } else if let Some(settings) = settings {
        app.restore_settings(settings);
        app.play.show_kept(&app.settings.prefs.launch_arguments);
        app.layout_path = layout::default_path();
        if let Some(mut saved) = app.layout_path.as_deref().and_then(layout::load_workspace) {
            if let Some(filters) = saved.hub.take() {
                app.hub.view.restore(filters);
            }
            // Older log questions left the setup panel docked permanently.
            if let Some(logs) = saved.screens.get_mut(&crate::layout::Screen::Logs)
                && logs.contains(&crate::layout::Panel::Logs)
            {
                logs.remove(&crate::layout::Panel::Assistant);
            }
            app.restore_workspace(saved);
        }
        if let Some(page) = app.settings.prefs.startup_page {
            app.show(page);
            app.screen_history.clear();
        }
    }
    attach_player_files(&mut app, headless);
    // Settings kept before the first run existed, with the game found: set up already.
    crate::first_run::settle_old_settings(&mut app);
    // The first run's steps: once, in the player's window, until Start; `--first-run` asks.
    if (player && !app.settings.prefs.setup_done) || has("--first-run") {
        crate::first_run::begin(&mut app, 0, installed);
    }
    if let Some(given) = value("--actions") {
        let json = match given.strip_prefix('@') {
            Some(path) => std::fs::read_to_string(path).unwrap_or_else(|e| {
                eprintln!("rimhub: --actions {path}: {e}");
                "[]".into()
            }),
            None => given,
        };
        match serde_json::from_str::<Vec<Action>>(&json) {
            Ok(actions) => {
                for (n, action) in actions.iter().enumerate() {
                    if let Err(why) = app.apply(action) {
                        eprintln!("rimhub: action {n} ({action:?}): {why}");
                    }
                }
            }
            Err(why) => eprintln!("rimhub: --actions isn't a list of actions: {why}"),
        }
    }
    if !headless {
        crate::update_actions::attach(&mut app);
    }
    app
}

/// What a run keeps beside the player's game (lists, downloads, community data, their own rules):
/// on disk only for an installed game in a window. Also run when the first run finds a game.
pub fn attach_player_files(app: &mut App, headless: bool) {
    // Lists are the player's: kept on disk only for their installed mods in a real window.
    if app.game.is_some() && !headless {
        let (own, rimstack) = crate::lists::default_dirs();
        app.lists = crate::lists::Lists::at(own, rimstack);
    }
    // So is the history of earlier load orders and changes; what made-up mods kept goes.
    let history = (app.game.is_some() && !headless)
        .then(crate::history::default_file)
        .flatten();
    app.history.attach(history);
    // The news feed too: on disk only for an installed game in a window.
    let hub = (app.game.is_some() && !headless)
        .then(crate::hub::default_dir)
        .flatten();
    app.hub.attach(hub);
    crate::downloads::attach(app, headless);
    crate::mod_updates::attach(app, headless);
    crate::hub::steam::attach(app, headless);
    crate::hub::releases::attach(app, headless);
    crate::hub::news::attach(app, headless);
    crate::rentry::attach(app, headless);
    crate::timelapse::ffmpeg::attach(app, headless);
    crate::steamcmd::attach(app, headless);
    crate::community::attach(app, headless);
    crate::reports::attach(app, headless);
    crate::workshop::attach(app, headless);
    crate::assistant::chat::attach(app, headless);
    // Your rules are the player's too: read and kept only for the installed game in a window.
    if app.game.is_some() && !headless {
        let (own, rimstack) = crate::yours::default_files();
        if let Some(own) = own {
            app.yours = crate::yours::Yours::load(own, rimstack.as_deref());
            app.yours.write_in_background();
            // Checked once, as the rules file is read: Settings offers the import only then.
            app.yours.rimsort = crate::yours::rimsort_file()
                .filter(|f| f.is_file())
                .map(crate::yours::RimSortRules::File);
        }
        // RimSort's tags too, found once as the rules are; its files are only read.
        app.rimsort_tags.reset(crate::rimsort_tags::find());
        // Notes and the set-aside record too; the made-up ones never reach a real game's.
        app.notes = Default::default();
        app.hidden = Default::default();
        let (own, rimstack) = crate::notes::default_files();
        if let Some(own) = own {
            app.notes = crate::notes::Notes::load(own, rimstack.as_deref());
            app.notes.write_in_background();
        }
        let (own, rimstack) = crate::hidden::default_files();
        if let Some(own) = own {
            app.hidden = crate::hidden::SetAside::at(own, rimstack.as_deref());
        }
        crate::notes::attach(app);
    }
    // Launches and kept logs too: recorded and read only for the installed game in a window.
    app.logs.store = (app.game.is_some() && !headless)
        .then(crate::launches::Store::default_dir)
        .flatten();
    // A mod hunt under way is the player's too: kept, and picked up, only in a real window.
    crate::hunt::attach(app, headless);
    // So are recent searches.
    crate::find::attach(app, headless);
    // The Inactive list's order and its new mods.
    crate::inactive::attach(app, headless);
    // What the load order's columns remember and measure.
    crate::columns::attach(app, headless);
    // The game's Config folder: listed and read only for the installed game in a window.
    crate::mod_settings::attach(app, headless);
    // The Stats record (exclusions and what each save said): a real window only.
    crate::stats::attach(app, headless);
}

pub fn wants_describe() -> bool {
    std::env::args().any(|a| a == "--describe")
}

pub fn describe(app: &App) -> Value {
    let selected = app.selected.and_then(|u| app.mods.get(u)).map(|m| {
        json!({ "name": m.name, "uid": app.selected, "package_id": m.id, "author": m.author, "category": m.category.label(),
                "side": app.mods.place(app.selected.unwrap_or_default()).map(|(s, _)| s) })
    });
    let panels: Vec<Value> = Panel::ALL
        .into_iter()
        .map(|p| {
            json!({
                "panel": p, "title": p.title(), "about": p.blurb(),
                "open": app.layout.contains(&p), "maximized": app.layout.is_maximized(&p),
                "keys": { "pane": format!("panel-{}", p.key()), "title_bar": format!("panel-{}-grip", p.key()),
                          "close": format!("panel-{}-close", p.key()), "maximize": format!("panel-{}-maximize", p.key()),
                          "tray": format!("tray-{}", p.key()) },
            })
        })
        .collect();
    let first = |side| {
        app.mods
            .list(side)
            .first()
            .and_then(|&u| app.mods.get(u))
            .map(|m| m.name.clone())
            .unwrap_or_default()
    };
    let (active, inactive) = (first(Side::Active), first(Side::Inactive));
    // Built apart from the main object so serde_json's macro stays under the recursion limit.
    let kept: Vec<Value> = app
        .lists
        .kept
        .iter()
        .map(|l| json!({ "name": l.name, "mods": l.ids.len(), "from": l.from }))
        .collect();
    let matches: Vec<Value> = crate::palette::matches(app, &app.palette.query.text)
        .iter()
        .take(10)
        .map(|e| json!({ "label": e.label, "group": e.group }))
        .collect();
    // Issues first: they rebuild the dependency graph, which can't happen while it's borrowed.
    let (errors, advisories) = app.issues();
    let in_the_way = app.in_the_way();
    let deps_graph = app.deps();
    let issue_counts = json!({
        "missing": errors.iter().filter(|p| p.kind == "missing").count(),
        "inactive_req": errors.iter().filter(|p| p.kind == "inactive_req").count(),
        "incompatible": errors.iter().filter(|p| p.kind == "incompatible").count(),
        "order": errors.iter().filter(|p| matches!(p.kind, "order" | "dep_order" | "your_order")).count(),
        "version": advisories.len(),
    });
    let selected_relations = app.selected.map(|uid| {
        let d = deps_graph.of(uid);
        let name = |u: u32| app.mods.get(u).map(|m| m.name.clone()).unwrap_or_default();
        json!({
            "requires": d.requires.iter().map(|r| r.name.clone()).collect::<Vec<_>>(),
            "required_by_active": d.required_by_active.iter().map(|&(u, _)| name(u)).collect::<Vec<_>>(),
            "incompatible": d.incompatible_active.iter().chain(&d.incompatible_inactive).copied().map(name).collect::<Vec<_>>(),
            "broken_rules": d.rules.iter().filter(|r| r.broken).map(|r| r.other_name.clone()).collect::<Vec<_>>(),
        })
    });
    let prompt = app.dep_prompt.as_ref().map(|p| p.describe(&app.mods));
    let palette =
        json!({ "open": app.palette.open, "query": app.palette.query.text, "matches": matches });
    // Several mods at once, and the Recycle Bin: kept apart so the macro stays under its limit.
    let selecting = json!([
            {"do": "select_mods", "mods": [inactive, "#2"], "how": "only"},
            {"do": "select_mods", "mods": ["#3"], "how": "toggle"},
            {"do": "select_mods", "mods": ["#9"], "how": "range"},
            {"do": "select_mods", "mods": ["#4"], "how": "add"},
            {"do": "select_all", "side": "inactive"},
            {"do": "select_clear"},
            {"do": "activate_mods", "mods": [inactive, "#2"]},
            {"do": "deactivate_mods", "mods": [active, "#19"]},
            {"do": "move_mods_before", "mods": ["#2", "#3"], "before": active},
            {"do": "list_add", "name": "Medieval run", "mods": [inactive, "#2"]},
            {"do": "recycle_ask", "mods": [inactive, "#2"]},
            {"do": "recycle_confirm", "dont_ask_again": false}, {"do": "recycle_cancel"},
            {"do": "ask_first", "what": "recycle", "on": true},
    ]);
    let mut actions = json!([
                {"do":"screen_back"}, {"do":"lists_section","section":"saved"},
                {"do":"lists_section","section":"transfer"}, {"do":"lists_section","section":"history"},
                    {"do": "use_outside_order"},
                    {"do": "keep_my_order"},
                    {"do": "select", "name": active},
                    {"do": "activate_with_requirements", "name": inactive},
                    {"do": "deactivate_with_dependents", "name": active},
                    {"do": "deactivate_force", "name": active},
                    {"do": "activate_all_needed"},
                    {"do": "move_after", "name": active, "after": active},
                    {"do": "fix_mod_issues", "name": active},
                    {"do": "find_dependency", "package_id": "brrainz.harmony"},
                    {"do": "select_related", "by": 1},
                    {"do": "play_force"},
                    {"do": "dismiss_prompt"},
                    {"do": "deps_dependents_toggle"},
                    {"do": "screen", "screen": "downloads"},
                    {"do": "open_folder", "name": active},
                    {"do": "downloads_paste", "text": "https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077 https://github.com/owner/SomeMod"},
                    {"do": "downloads_start"},
                    {"do": "downloads_retry", "id": 1},
                    {"do": "downloads_cancel", "id": 1},
                    {"do": "downloads_clear_finished"},
                    {"do": "open_workshop", "name": active},
                    {"do": "activate", "name": inactive},
                    {"do": "deactivate", "name": active},
                    {"do": "toggle", "name": active},
                    {"do": "move_before", "name": active, "before": active},
                    {"do": "nudge", "name": active, "by": 1},
                    {"do": "filter", "text": "vanilla"},
                    {"do": "undo"}, {"do": "redo"},
                    {"do": "assistant_approve", "id": 1}, {"do": "assistant_approve_only", "id": 1}, {"do": "assistant_dismiss", "id": 1}, {"do": "assistant_view", "id": 1},
                    {"do": "assistant_float", "open": true}, {"do": "assistant_float_size", "width": 380, "height": 520}, {"do": "assistant_bubble", "show": true}, {"do": "assistant_bubble_corner", "corner": "top_left"},
                    {"do": "assistant_review_mode", "mode": "after_session"}, {"do": "assistant_review_mode", "mode": "during_play"}, {"do": "assistant_review_mode", "mode": "off"},
                    {"do": "assistant_reviews_per_day", "count": 5}, {"do": "assistant_review_now"},
    {"do":"assistant_remove","index":0},{"do":"assistant_detach","index":0},{"do":"assistant_history","index":0},{"do":"assistant_forget_history"},{"do":"assistant_launch"},
                    {"do": "preset", "preset": Preset::Workbench},
                    {"do": "open", "panel": Panel::Swipe},
                    {"do": "close", "panel": Panel::Overview},
                    {"do": "dock", "panel": Panel::Details, "target": Panel::Inactive, "edge": "Bottom"},
                    {"do": "dock", "panel": Panel::Overview, "target": null, "edge": "Top"},
                    {"do": "maximize", "panel": Panel::Active},
                    {"do": "restore"},
                    {"do": "customize"}, {"do": "customize_done"}, {"do": "customize_cancel"},
                    {"do": "setup_export", "name": "My workbench", "include_theme": true},
                    {"do": "setup_import", "text": "RIMHUB-SETUP-1:…", "include_theme": true},
                    {"do": "setup_undo"},
                    {"do": "play"},
                    {"do": "startup_page", "page":"hub"},
                    {"do": "navigation", "nav": "rail"},
                    {"do": "mod_rows", "density": "comfortable"},
                    {"do": "patch_hints", "on": true},
                    {"do": "workshop_destination", "steam": false},
                    {"do": "inspect", "view": "issues"},
                    {"do": "details_tab", "tab": "order"},
                    {"do": "issue_step", "by": 1},
                    {"do": "ignore_advisories", "on": true},
                    {"do": "collapse_all", "side": "inactive", "collapsed": true},
                    {"do": "logs_show_in_mods"}, {"do": "logs_copy_trace"},
                    {"do": "swipe_skip"}, {"do": "swipe_add"}, {"do": "swipe_restart"},
                    {"do":"list_snapshot"}, {"do": "list_save", "name": "Medieval run"},
                    {"do": "list_load", "name": "Medieval run"},
                    {"do": "list_rename", "name": "Medieval run", "to": "Tribal run"},
                    {"do": "list_delete", "name": "Tribal run"},
                    {"do": "earlier_restore", "id": 1}, {"do": "history_take_back", "id": 2},
                    {"do": "hub_read", "id": "about:example.tools:0000000000000001", "read": true},
                    {"do":"hub_workshop","visible":true,"first":false},{"do": "hub_read_all"}, {"do": "hub_scope", "scope": "installed"},
                    {"do": "hub_scope", "scope": {"mod": {"name": "Example Tools"}}},
                    {"do": "hub_sources", "only": ["about", "steam"]}, {"do": "hub_unread_only", "on": true},
                    {"do": "hub_since", "since": {"days": 7}}, {"do": "hub_since", "since": "last_launch"},
                    {"do": "hub_more", "id": "about:example.tools:0000000000000001", "open": true},
                    {"do": "hub_open", "id": "news:made-up"}, {"do": "hub_mute", "name": "Example Tools", "muted": true}, {"do": "hub_muted_list", "open": true}, {"do": "hub_suggestions", "open": true},
                    {"do": "hub_forget"}, {"do": "hub_git_releases", "on": true},
                    {"do": "hub_git_releases_workshop", "on": true}, {"do": "hub_news", "on": true}, {"do": "hub_copy", "id": "news:made-up"}, {"do": "hub_refresh"}, {"do": "hub_refresh", "name": active},
                    {"do": "hub_update", "id": "steam:9182736401:1731000000"},
                    {"do": "list_export", "name": "Medieval run"}, {"do": "list_export"},
                    {"do": "list_import", "name": "From a friend", "text": "Harmony [brrainz.harmony][No url specified]"},
                    {"do": "list_open_file", "path": "C:/path/to/ModsConfig.xml"},
                    {"do": "list_save_file", "path": "C:/path/to/MyLoadOrder.xml"},
                    {"do": "list_add_to_order", "name": "Medieval run"},
                    {"do": "list_queue_missing"}, {"do": "list_pending_dismiss"},
                    {"do": "list_compare", "name": "Medieval run"}, {"do": "list_compare", "name": "Medieval run", "with": "Vanilla plus"},
                    {"do": "list_compare_show_all", "on": true}, {"do": "list_compare_close"},
                    {"do": "list_reference", "name": "Medieval run"}, {"do": "list_reference"},
                    {"do": "inactive_order", "by": "updated down"}, {"do": "inactive_order", "by": "name"}, {"do": "inactive_order", "by": ""},
                    {"do": "filter", "text": "is:new !is:workshop author:ann"},
                    {"do": "new_seen"},
                    {"do": "palette_open", "query": "swipe"}, {"do": "palette_close"},
                    {"do": "palette_run", "query": "focus layout"},
                    {"do": "palette_run", "query": active, "at": 1},
                    {"do": "language_set", "locale": "fr"},
                    {"do": "settings_open"}, {"do": "settings_close"},
                    {"do": "update_auto", "on": true}, {"do": "update_check"},
                    {"do": "update_install"}, {"do": "update_dismiss"},
                    {"do": "theme_set", "theme": "rimhub-light"},
                    {"do": "text_size", "scale": 1.1}, {"do": "ui_scale", "scale": 1.15},
                    {"do": "reduce_motion", "on": true},
                    {"do": "sidebar_compact", "on": true},
                    {"do": "logs_generate", "lines": 200000},
                    {"do": "logs_open", "path": "C:/path/to/Player.log"},
                    {"do": "logs_open", "path": null},
                    {"do": "logs_filter", "text": "exception"},
                    {"do": "logs_page", "page":"overview"},
                    {"do":"logs_history"},
                    {"do":"logs_pin","on":true},
                    {"do":"logs_source"},
                    {"do": "logs_select_group", "at": 0},
                    {"do": "logs_select_line", "line": 1},
                    {"do": "logs_view", "view": "mods"}, {"do": "logs_view", "view": "errors"},
                    {"do": "logs_only_mod", "name": active}, {"do": "logs_only_mod", "name": null},
                    {"do": "logs_every_mod"}, {"do": "logs_go_to_mod", "name": active},
                    {"do": "first_run_show", "step": 0}, {"do": "first_run_step", "step": 1},
                    {"do": "first_run_folder", "folder": "config", "path": "D:/Games/RimWorld config"},
                    {"do": "first_run_folder", "folder": "game", "path": null},
                    {"do": "first_run_start"},
                    {"do": "tour_start"}, {"do": "tour_step", "to": 3}, {"do": "tour_skip"}, {"do": "tour_done"},
                    {"do": "hunt_start"},
                    {"do": "hunt_answer", "works": false},
                    {"do": "hunt_answer", "works": true},
                    {"do": "inspect", "view": "hunt"},
                    {"do": "hunt_drop_found"},
                    {"do": "hunt_cancel"},
                    {"do": "hunt_open_backups"},
                    {"do": "screen", "screen": "saves"},
                    {"do":"versions_opt_in","on":true},{"do":"version_snapshot","name":"Example Tools"},
        {"do":"version_restore","name":"Example Tools","id":"123"},{"do":"version_restore_confirm","name":"Example Tools","id":"123"},{"do":"version_restore_cancel"},{"do":"version_restore_undo","name":"Example Tools","id":"123"},{"do":"version_delete","name":"Example Tools","id":"123"},
        {"do":"resume_save","file":"Example"},{"do": "saves_read"},{"do":"saves_gallery","open":true},
                    {"do": "saves_select", "name": "Ashfall Outpost"},
                    {"do": "saves_filter", "text": "valley"},
                    {"do": "saves_folder", "folder": ""},
                    {"do": "saves_show_all", "on": true}, {"do": "saves_overview"},
                    {"do": "saves_use_list", "name": "Ashfall Outpost"}, {"do": "saves_use_list"},
                    {"do": "saves_keep_list", "name": "Ashfall run", "save": "Ashfall Outpost"},
                    {"do": "saves_open_folder"},
                    {"do": "saves_open_versions", "name": "Ashfall Outpost"},
                    {"do": "find_query", "text": "Steel"},
                    {"do": "find_start", "text": "Steel"}, {"do": "find_start"},
                    {"do": "find_cancel"},
                    {"do": "find_where", "place": "installed"},
                    {"do": "find_switch", "switch": "regex", "on": true},
                    {"do": "find_switch", "switch": "languages"},
                    {"do": "find_types", "text": "xml, cs"},
                    {"do": "find_preview_query", "text": "work"},
                    {"do": "find_filter", "text": "workbench"},
                    {"do": "find_pick", "name": active}, {"do": "find_pick", "name": null},
                    {"do": "find_select", "row": 1},
                    {"do": "find_step", "by": 1},
                    {"do": "find_fold", "row": 0},
                    {"do": "find_open_result"}, {"do": "find_open_folder"},
                    {"do": "find_show_in_mods"},
                    {"do": "find_copy_line"}, {"do": "find_copy_path"},
                    {"do": "find_recent", "at": 0},
                    {"do": "find_show_mods"},
                    {"do": "find_side", "on": true},
                    {"do": "community_fetch"},
                    {"do": "database_toggle", "database": "rules", "on": false},
                    {"do": "database_toggle", "database": "works_on", "on": true},
                    {"do": "user_rule_add", "first": active, "then": inactive},
                    {"do": "user_rule_remove", "first": active, "then": inactive},
                    {"do": "user_rule_pick", "how": "after"},
                    {"do": "user_rule_pick", "how": "before"},
                    {"do": "user_rule_pick", "how": null},
                    {"do": "note_set", "name": active, "text": "Turn its raids off before a long run", "tags": "raids, check"},
                    {"do": "note_edit", "name": active}, {"do": "note_cancel"},
                    {"do": "hide_file", "name": active, "file": "Textures/Things/Wall.png"},
                    {"do": "unhide_file", "name": active, "file": "Textures/Things/Wall.png"},
                    {"do": "unhide_all", "name": active},
                    {"do": "copy_use", "name": inactive},
                    {"do": "copy_remove_ask", "name": inactive},
                    {"do": "copy_remove_confirm"}, {"do": "copy_remove_cancel"},
                    {"do": "user_rule_fix", "name": active},
                    {"do": "user_rules_import"},
                    {"do": "rimsort_tags_import"}, {"do": "rimsort_tags_undo"},
                    {"do": "database_toggle", "database": "replacements", "on": true},
                    {"do": "database_toggle", "database": "names", "on": false},
                    {"do": "database_toggle", "database": "reports", "on": true},
                    {"do": "replacement_open", "name": active},
                    {"do": "replacement_ignore", "name": active},
                    {"do": "replacement_ignore", "name": null},
                    {"do": "workshop_query", "text": "storage"},
                    {"do":"workshop_bookmark"},{"do":"workshop_recall","at":0},{"do":"workshop_forget","at":0},{"do": "workshop_search", "text": "storage"}, {"do": "workshop_search"},
                    {"do": "workshop_search", "text": "w:2009463077"}, {"do": "workshop_search", "text": "a:smith t:1.6"},
                    {"do": "workshop_sort", "sort": "subscribed"},
                    {"do": "workshop_tag", "tag": "1.6", "include": true}, {"do": "workshop_tag", "tag": "Translation", "include": false},
                    {"do": "workshop_dlc", "app": "1149640", "include": false},
                    {"do": "workshop_clear", "chip": "tag:1.6"}, {"do": "workshop_clear"},
                    {"do": "workshop_switch", "switch": "hide_unowned", "on": true},
                    {"do": "workshop_switch", "switch": "show_incompatible"},
                    {"do": "workshop_switch", "switch": "collections", "on": true},
                    {"do": "workshop_switch", "switch": "mature", "on": false},
                    {"do": "workshop_more"},
                    {"do": "workshop_select", "id": "3100000002"}, {"do": "workshop_select", "id": null},
                    {"do": "workshop_related", "which": "requires"}, {"do": "workshop_related", "which": "needed_by", "id": "2009463077"},
                    {"do": "workshop_related", "which": "same_author"}, {"do": "workshop_related", "which": "collection", "id": "3000000001"},
                    {"do": "workshop_back"},
                    {"do": "workshop_add", "id": "3100000002", "with_requirements": true}, {"do": "workshop_add"},
                    {"do": "workshop_save_list", "id": "3000000001"}, {"do": "workshop_save_list"},
                    {"do": "workshop_open_page", "id": "3100000002"}, {"do": "workshop_open_page", "change_notes": true},
                    {"do": "workshop_watch"},
                    {"do": "workshop_filters", "open": true},
                    {"do": "workshop_database_download"},
                    {"do": "workshop_key_keep", "key": "<your Steam Web API key>"}, {"do": "workshop_key_keep"},
                    {"do": "workshop_key_forget"},
                    {"do": "textures_read"}, {"do": "textures_stop"},
                    {"do": "textures_part", "part": "conflicts"}, {"do": "textures_part", "part": "replaces"},
                    {"do": "textures_part", "part": "dds"},
                    {"do": "textures_filter", "text": "steel"},
                    {"do": "textures_pair", "first": active, "then": inactive},
                    {"do": "textures_select", "texture": "things/item/resource/steel"},
                    {"do": "textures_replace_pick", "texture": "things/item/resource/steel", "name": active},
                    {"do": "textures_replace_fold", "name": active, "folder": "things"},
                    {"do": "textures_boost", "on": true},
                    {"do": "textures_step", "by": 1},
                    {"do": "textures_look", "look": "difference"},
                    {"do": "textures_look", "look": "wipe"},
                    {"do": "textures_split", "at": 0.35},
                    {"do": "textures_zoom", "scale": 2.0, "around": [0.25, 0.5]},
                    {"do": "textures_pan", "x": 0.1, "y": -0.15},
                    {"do": "textures_reset_view"},
                    {"do": "textures_keep", "from": "earlier"},
                    {"do": "textures_keep", "from": "later", "all": true},
                    {"do": "textures_all_mods", "on": true},
                    {"do": "textures_pick", "name": active}, {"do": "textures_pick", "name": null},
                    {"do": "textures_convert", "name": active}, {"do": "textures_convert"},
                    {"do": "textures_rebuild"},
                    {"do": "textures_remove", "name": active},
                    {"do": "textures_skip", "name": active, "on": true},
                    {"do": "textures_audit"}, {"do": "textures_find_spare"},
                    {"do": "textures_fold", "group": 0}, {"do": "textures_close_found"},
                    {"do": "textures_ask", "ask": "delete_spare"},
                    {"do": "textures_confirm"}, {"do": "textures_cancel_ask"},
                    {"do": "gallery_open", "source": "workshop", "index": 0},
                    {"do": "gallery_open", "source": "mod"}, {"do": "gallery_open", "source": "mod", "name": active, "index": 1},
                    {"do": "gallery_step", "by": 1}, {"do": "gallery_step", "by": -1},
                    {"do": "gallery_go", "index": 2},
                    {"do": "gallery_workshop"},
                    {"do": "gallery_close"},
            ]);
    // A list of their own: one `json!` this long passes the compiler's recursion limit.
    if let (Some(all), Value::Array(more)) = (
        actions.as_array_mut(),
        json!([
                {"do": "workshop_switch", "switch": "hide_installed", "on": true},
                {"do": "workshop_description", "expanded": true},
                {"do": "settings_page", "page": "troubleshooting"},
                {"do": "settings_find", "text": "font"},
                {"do": "settings_reset", "page": "appearance"},
                {"do": "launch_way_reset"},
                {"do": "version_warnings", "mode": "this_version"},
                {"do": "high_contrast", "on": true},
                {"do": "font_picker", "open": true},
                {"do": "font_set", "family": "Georgia"},
                {"do": "filtered_out", "dimmed": false},
                {"do": "logs_kept", "count": 25},
                {"do": "settings_folder_open", "place": "data"},
                {"do": "game_verify"},
                {"do": "mod_settings_aside_ask"}, {"do": "mod_settings_aside"}, {"do": "mod_settings_aside_cancel"},
                {"do": "original_list_use"},
                {"do": "update_channel", "beta": true},
                {"do": "update_every", "hours": 6},
                {"do": "reports_ask", "on": true},
                {"do": "survey_open"},
                {"do": "survey_now"},
                {"do": "survey_dismiss", "never": false},
                {"do": "survey_cancel"},
                {"do": "survey_answer", "mod": "Better Pawns", "answer": "worked"},
                {"do": "survey_show_all"}, {"do": "survey_search", "text": "pawns"},
                {"do": "reports_note"}, {"do": "reports_url", "url": "https://reports.example"},
                {"do": "survey_preview"}, {"do": "survey_back"}, {"do": "survey_send"},
                {"do": "reports_forget_install", "delete_first": true},
                {"do": "reports_install_hash", "copy": false},
                {"do": "answers_open"},
                {"do": "answers_queue", "open": true}, {"do": "answers_queue_clear"},
                {"do": "mod_answer", "mods": [active], "answer": "worked"},
                {"do": "mod_answer", "mods": [active], "answer": "didnt"},
                {"do": "mod_answer", "mods": [active], "answer": "unknown"},
                {"do": "answers_search", "text": "pawns"},
                {"do": "answers_filter", "show": "answered"},
                {"do": "answers_sort", "by": "my_answer"}
        ]),
    ) {
        all.extend(more);
    }
    if let (Some(all), Value::Array(more)) = (actions.as_array_mut(), selecting) {
        all.extend(more);
    }
    // In a list of their own: one `json!` this long reaches the macro's recursion limit.
    let more = json!([
            {"do": "unsubscribe", "mods": [inactive, active]},
            {"do": "unsubscribe_confirm"}, {"do": "unsubscribe_cancel"},
            {"do": "confirm_dont_ask", "on": true},
            {"do": "confirm_yes"}, {"do": "confirm_no"},
            {"do": "ask_before", "what": "unsubscribe", "on": true},
            {"do": "downloads_section", "section": "replacements"},
            {"do": "changed_open"}, {"do": "changed_filter", "only": "active"},
            {"do": "changed_page", "page": 1},
            {"do": "changed_show", "uid": 0}, {"do": "changed_open_notes", "uid": 0},
            {"do": "changed_fetch_notes"},
            {"do": "mod_updates_check"}, {"do": "mod_updates_auto", "on": true},
            {"do": "mod_updates_every", "minutes": 30},
            {"do": "mod_update", "name": active}, {"do": "mod_update_all"},
            {"do": "mod_update_group", "group": "steam"}, {"do": "mod_updates_track"},
            {"do": "mod_updates_fold", "section": "git"}, {"do": "mod_updates_start_steam"},
            {"do": "mod_updates_show", "name": active},
            {"do": "downloads_subscribe", "id": "1234567890"},
            {"do": "warn_again", "name": active},
            {"do": "mod_texture_conflicts", "name": active},
            {"do": "copy_to_local", "name": active}, {"do": "copy_to_local_confirm", "name": active},
            {"do": "copy_to_local_cancel"},
            {"do": "mod_column", "column": "author", "on": false},
            {"do": "mod_colour", "name": active, "colour": "textures"},
            {"do": "mod_group_ask", "mods": [active]},
            {"do": "mod_group", "mods": [active], "tag": "Late game"},
            {"do": "mod_group_cancel"},
            {"do": "mod_untag", "mods": [active], "tag": "Late game"},
            {"do": "mod_version_ignore", "mods": [active], "on": true},
            {"do": "latest_fetch", "name": active},
            {"do": "details_filing", "open": true},
            {"do": "mod_copy", "name": active, "what": "folder"},
            {"do": "mod_menu", "name": active},
            {"do": "tag_menu", "side": "active", "name": active},
            {"do": "tag_fold", "side": "active", "name": active},
            {"do": "tag_take_off", "side": "active", "name": active},
            {"do": "open_link", "url": "https://example.com/page"},
            {"do": "mod_open_page", "name": active},
            {"do": "mod_workshop_page", "name": active, "steam": true},
            {"do": "mod_copy", "name": active, "what": "package_id"},
            {"do": "mod_git_page", "name": active}, {"do": "mod_git_update", "name": active},
            {"do": "select_invert", "side": "active"},
            {"do": "shortcuts_open"}, {"do": "shortcuts_close"},
            {"do": "mod_column_move", "column": "author", "by": 1},
            {"do": "mod_column", "column": "size", "on": true}, {"do": "mod_column_width", "column": "size", "width": 80},
            {"do": "mod_column_width", "column": "size", "width": null}, {"do": "mod_columns_reset"},
            {"do": "active_order", "by": "group"}, {"do": "active_order", "by": "load down"}, {"do": "active_order", "by": "size down"}, {"do": "active_order", "by": ""},
            {"do": "filter_remove", "word": "!is:workshop"},
            {"do": "new_show", "on": true}, {"do": "new_show", "on": false}, {"do": "new_activate"},
    ]);
    if let (Some(all), serde_json::Value::Array(more)) = (actions.as_array_mut(), more) {
        all.extend(more);
    }
    // Play's popup and the launch settings, and what the game's emptied list offers.
    let playing = json!([
            {"do": "saves_open_backups"}, {"do": "find_preview_step", "by": 1},
            {"do": "find_preview_wrap", "on": true},
            {"do": "swipe_photo", "by": 1},
            {"do": "add_requirements", "name": inactive}, {"do": "replacement_add", "name": active},
            {"do": "replacement_show", "name": active}, {"do": "steam_cmd_ask"}, {"do": "steam_cmd_cancel"},
            {"do": "steam_cmd_install"}, {"do": "steam_cmd_help"},
            {"do": "list_new", "expansions": true}, {"do": "rentry_ask"}, {"do": "rentry_cancel"},
            {"do": "rentry_publish"}, {"do": "rentry_copy", "code": false}, {"do": "rentry_dismiss"},
            {"do": "notices_open"}, {"do": "notices_close"}, {"do": "notices_clear"},
            {"do": "report_problem"}, {"do": "last_start_open"},
            {"do": "show_filtered", "text": "is:error"}, {"do": "mods_reread"}, {"do": "save_back_up"},
            {"do": "sort"}, {"do": "sort_preview"}, {"do": "sort_apply"}, {"do": "sort_cancel"},
            {"do": "play_close"}, {"do": "play_save"}, {"do": "play_sort"}, {"do": "play_problems"},
            {"do": "launch_directly", "on": false},
            {"do": "launch_arguments", "text": "-popupwindow"},
            {"do": "game_reset_use_last"}, {"do": "game_reset_use_file"},
    ]);
    // Layout styles: the preset's panels and its matching options, in one action.
    if let Some(all) = actions.as_array_mut() {
        all.extend([true, false].map(|simple| json!({"do":"workspace_mode","simple":simple})));
        all.extend(Preset::ALL.map(|p| json!({"do": "layout_style", "preset": p})));
    }
    if let (Some(all), serde_json::Value::Array(more)) = (actions.as_array_mut(), playing) {
        all.extend(more);
    }
    // The Logs screen's launches and its problem pane.
    let logs = json!([
            {"do": "logs_select_line", "line": 4, "how": "range"},
            {"do": "logs_select_range", "from": 3, "to": 7},
            {"do": "logs_select_line", "line": 2, "how": "toggle"},
            {"do": "logs_copy_selection"}, {"do": "logs_clear_selection"},
            {"do": "mod_updates_open"},
            {"do": "logs_pick", "log": "last"}, {"do": "logs_pick", "log": "previous"},
            {"do": "logs_pick", "log": {"recorded": 0}},
            {"do": "logs_wrap_trace", "on": true},
            {"do": "logs_wrap_lines", "on": true},
            {"do": "logs_filter_errors", "text": "texture"},
            {"do": "logs_toggle_run", "at": 0},
            {"do": "logs_select_mod", "at": 0},
            {"do": "logs_since_list", "on": true},
            {"do": "logs_list_fold", "on": true},
            {"do": "logs_use_list"}, {"do": "logs_use_list", "launch": 0},
            {"do": "logs_reread"}, {"do": "logs_open_file"}, {"do": "logs_copy_path"},
            {"do": "logs_copy_line", "line": 1}, {"do": "logs_line_menu", "line": 1},
    ]);
    if let (Some(all), serde_json::Value::Array(logs)) = (actions.as_array_mut(), logs) {
        all.extend(logs);
    }
    let settings_files = json!([
            {"do": "timelapse_scan"}, {"do": "timelapse_get"},
            {"do": "timelapse_preset", "preset": "detailed"},
            {"do": "timelapse_field", "key": "quality", "value": "90"},
            {"do": "timelapse_frames_folder", "path": "D:\\Timelapse\\frames"},
            {"do": "timelapse_open_frames_folder"},
            {"do": "timelapse_apply"},
            {"do": "timelapse_keep_reloaded", "on": true},
            {"do": "timelapse_include_manual", "on": true},
            {"do": "timelapse_new", "colony": "Greenhaven"}, {"do": "timelapse_open", "project": "Greenhaven, whole run"},
            {"do": "timelapse_rename_start"}, {"do": "timelapse_rename_save"}, {"do": "timelapse_rename_cancel"},
            {"do": "timelapse_close"},
            {"do": "timelapse_project", "op": "rename", "project": "Greenhaven, whole run", "name": "My run"},
            {"do": "timelapse_render_preset", "preset": "quick_look"},
            {"do": "timelapse_edit", "fps": 30, "nth": 2, "size": "p720", "fit": "cover", "zoom": 1.5, "pan": [0.5, 0.5], "date": true, "style": "plaque"},
            {"do": "timelapse_edit", "from": {"year": 5501, "quadrum": 1, "day": 1, "hour": 8}, "whole_run": false},
            {"do": "timelapse_leave_out", "frame": "<file name>", "out": true},
            {"do": "timelapse_seek", "frame": 0}, {"do": "timelapse_step", "by": 1},
            {"do": "timelapse_focus", "file": "<file name>"},
            {"do": "timelapse_play", "on": true}, {"do": "timelapse_loop", "on": true},
            {"do": "timelapse_prepare"}, {"do": "timelapse_prepare_cancel"},
            {"do": "timelapse_ffmpeg_find"}, {"do": "timelapse_ffmpeg_path", "path": "D:\\Tools\\ffmpeg.exe"},
            {"do": "timelapse_ffmpeg_get"}, {"do": "timelapse_ffmpeg_cancel"}, {"do": "timelapse_ffmpeg_remove"},
            {"do": "timelapse_out", "path": "D:/Videos"}, {"do": "timelapse_export"}, {"do": "timelapse_export_cancel"},
            {"do": "timelapse_made_open"}, {"do": "timelapse_made_show"},
            {"do": "mod_settings_scan"},
            {"do": "mod_settings_filter", "show": "not_installed"},
            {"do": "mod_settings_show", "file": "Mod_<folder>_<Class>.xml"},
            {"do": "mod_settings_open_folder"},
            {"do": "mod_settings_copy_path", "file": "Mod_<folder>_<Class>.xml"},
            {"do": "mod_settings_set_aside_ask", "file": "Mod_<folder>_<Class>.xml"},
            {"do": "mod_settings_set_aside", "file": "Mod_<folder>_<Class>.xml"},
            {"do": "mod_settings_search", "text": "cooking"},
            {"do": "mod_settings_open", "file": "Mod_<folder>_<Class>.xml"},
            {"do": "mod_settings_edit", "file": "Mod_<folder>_<Class>.xml", "path": "SettingsBlock/ModSettings/maxPawnsPerRaid", "value": "12"},
            {"do": "mod_settings_field", "file": "Mod_<folder>_<Class>.xml", "path": "SettingsBlock/ModSettings/maxPawnsPerRaid"},
            {"do": "mod_settings_reset_field", "path": "SettingsBlock/ModSettings/maxPawnsPerRaid"},
            {"do": "mod_settings_add_item", "path": "SettingsBlock/ModSettings/allowedKinds"},
            {"do": "mod_settings_remove_item", "path": "SettingsBlock/ModSettings/allowedKinds/li[1]"},
            {"do": "mod_settings_only_changed", "on": true},
            {"do": "mod_settings_raw_toggle"},
            {"do": "mod_settings_discard"},
            {"do": "mod_settings_save"},
            {"do":"profile_capture","name":"Medieval run"},{"do":"profile_store"},{"do":"profile_review","name":"Medieval run"},{"do": "modpack_export_ask"},
    {"do":"modpack_draft_edit","field":"name","value":"Colony"},{"do":"modpack_draft_save"},{"do":"modpack_draft_open","name":"Colony"},{"do":"modpack_draft_refresh"},
            {"do": "modpack_export_toggle", "file": "Mod_<folder>_<Class>.xml"},
            {"do": "modpack_export_mod", "name": "Some Mod"},
            {"do": "modpack_export_mods", "all": false},
            {"do": "modpack_export_cancel"},
            {"do": "modpack_export_to", "path": "C:/Users/me/Documents/my-pack.rhml"},
            {"do": "modpack_import_from", "path": "C:/Users/me/Documents/my-pack.rhml"},
            {"do": "modpack_import_toggle", "file": "Mod_<folder>_<Class>.xml"},
            {"do": "modpack_missing_toggle", "index": 0},
            {"do": "modpack_get_missing"},
            {"do": "modpack_copy_links"},
            {"do": "modpack_import_cancel"},
            {"do": "modpack_import_confirm"},
            {"do": "details_tab", "tab": "settings"},
            {"do": "stats_read"},
            {"do": "stats_stop"},
            {"do": "stats_select", "world": "Colony name"},
            {"do": "stats_exclude_world", "world": "Colony name", "excluded": true},
            {"do": "stats_exclude_save", "file": "Autosave-1.rws", "excluded": true},
            {"do": "stats_show_excluded", "show": true},
            {"do": "stats_show_all_saves", "show": true},
            {"do": "stats_all_mods", "all": true},
            {"do": "stats_show_mod", "name": "A mod's shown name"},
        ]);
    if let (Some(all), Value::Array(more)) = (actions.as_array_mut(), settings_files) {
        all.extend(more);
    }
    json!({
        "app": crate::brand::NAME,
        "source": crate::language::put(&app.source),
        "counts": {
            "active": app.mods.list(Side::Active).len(), "inactive": app.mods.list(Side::Inactive).len(),
            "shown_active": app.mods.matched(Side::Active), "shown_inactive": app.mods.matched(Side::Inactive),
            "unsaved_changes": app.mods.changes(),
            "problems": app.mods.problems().len(),
        },
        "issue_counts": issue_counts,
        "selected_relations": selected_relations,
        "prompt": prompt,
        "filter": app.mods.filter(),
        "filter_pills": app.filter_pills,
        "customizing": app.is_customizing(),
        "inspector": format!("{:?}", app.view()),
        "appearance": app.settings.prefs,
        "language": crate::language::effective(app.settings.prefs.language.as_deref()).locale,
        "languages": crate::language::LANGUAGES.iter().map(|l| json!({"locale": l.locale, "name": l.name})).collect::<Vec<_>>(),
        "themes": app.settings.choices().iter().map(|t| json!({"theme": t.name, "label": t.label})).collect::<Vec<_>>(),
        "selected": selected,
        "selection": crate::selection::describe(app),
        "recycle": crate::copy_removal::describe(app),
        "panels": panels,
        "screen": app.screen,
        "screens": layout::Screen::ALL,
        "closed": layout::closed_on(&app.layout, app.screen),
        "workspace": serde_json::to_value(app.workspace()).unwrap_or(Value::Null),
        "layout": serde_json::to_value(&app.layout).unwrap_or(Value::Null),
        "problems": app.mods.problems().into_iter().take(20).collect::<Vec<_>>(),
        "hunt": app.hunt.as_ref().map(|h| json!({
            "round": h.round(), "asking": h.asking(), "rounds_left": h.rounds_left(),
            "suspects": h.suspects().len(), "switched_off": h.off().len(),
            "found": h.found().and_then(|u| app.mods.get(u)).map(|m| m.name.clone()),
            "stuck": !h.asking() && h.found().is_none(),
            "save_copied": h.backup,
            "kept_in": app.hunt_keeper.file,
        })),
        "swipe_next": app.swipe_next().and_then(|u| app.mods.get(u)).map(|m| m.name.clone()),
        "notice": app.notice,
        "lists": kept,
        "lists_missing": app.lists.missing,
        "settings_screen": crate::settings_screen::describe(app),
        "history": crate::history::describe(app),
        "hub": crate::hub::describe(app),
        "exported": app.lists.exported,
        "palette": palette,
        "downloads": crate::downloads::describe(app),
        "mod_updates": crate::mod_updates::remote::describe(app),
        "logs": app.logs.loaded.as_ref().map(|l| json!({
            "name": l.name, "lines": l.lines(), "shown": app.logs.rows(), "errors": l.errors,
            "different_errors": l.distinct(), "version": l.version, "picked": app.logs.picked,
            "launches": app.logs.history.picks().into_iter().map(|p| json!({
                "pick": p, "time": app.logs.history.time(p), "errors": app.logs.history.errors(p),
            })).collect::<Vec<_>>(),
            "wrap_trace": app.logs.wrap_trace, "wrap_lines": app.logs.wrap_lines, "group_filter": app.logs.group_filter.text,
            "since_clean": crate::logs::since(app).as_deref(), "warnings": l.warnings, "filter": app.logs.filter.text, "selected_line": app.logs.line.map(|n| n + 1),
            "selected_line_count": app.logs.selection_count(),
            "groups": l.groups.iter().take(20).map(|g| json!({"count": g.count, "line": g.line + 1, "head": g.head, "mods": g.mods})).collect::<Vec<_>>(),
            "view": app.logs.view, "only": app.logs.only, "listed": app.logs.listed().len(),
            "by_mod": l.culprits.iter().take(20).map(|c| json!({"mod": c.name, "kinds": c.kinds, "times": c.times})).collect::<Vec<_>>(),
        })),
        "first_run": crate::first_run::describe(app),
        "tour": crate::tour::describe(app),
        "saves": crate::saves::describe(app),
        "stats": crate::stats::describe(app),
        "mod_settings": crate::mod_settings::describe(app),
        "timelapse": crate::timelapse::describe(app),
        "mods_config": { "outside_order": app.live.outside.is_some(), "unavailable": app.live.unavailable },
        "play": {
            "before_play_open": app.play.open,
            "in_the_way": { "errors": in_the_way.errors, "sort": in_the_way.sort, "unsaved": in_the_way.unsaved },
            "saving_then_play": app.play.saving_then_play(),
            "game_running": app.live.running,
            "game_reset": app.live.reset.as_ref().map(|ids| ids.len()),
            "through": if crate::play::launches_directly(app) { "directly" } else { "steam" },
            "launch_arguments": app.settings.prefs.launch_arguments,
        },
        "find": crate::find::describe(app),
        "workshop": crate::workshop::describe(app),
        "textures": crate::textures::describe(app),
        "gallery": crate::gallery::describe(app),
        "actions": actions,
        "community": crate::community::describe(app),
        "sessions": crate::session::describe(app),
        "reports": crate::reports::describe(app),
        "answers": crate::answers::describe(app),
        "your_rules": crate::yours::describe(app),
        "rimsort_tags": crate::rimsort_tags::describe(app),
        "notes": crate::notes::describe(app),
        "inactive": crate::inactive::describe(app),
        "load_order_view": crate::columns::describe(app),
        "lists_reference": crate::reference::describe(app),
        "set_aside": crate::hidden::describe(app),
        "copies": crate::copies::describe(app),
        "edges": ["Left", "Right", "Top", "Bottom", "Center"],
        "element_keys": {
            "filter": "filter", "undo": "undo", "redo": "redo", "status": "notice", "outside_order": ["outside-use", "outside-keep"],
            "presets": Preset::ALL.map(|p| format!("preset-{}", p.key())),
            "layout_styles": Preset::ALL.map(|p| format!("layout-{}", p.key())),
            "lists": ["list-inactive", "list-active"], "rows": "mod-<uid>", "headings": "<side>-h-<category>",
            "details": ["details-name", "details-hero", "details-badges", "details-toggle", "details-up",
                "details-down", "details-more-trigger", "details-folder", "details-workshop", "details-unsubscribe", "details-need-<n>", "details-description"],
            "thumbnails": "mod-<uid>-thumb",
            "swipe": ["swipe-skip", "swipe-add", "swipe-restart"],
            "survey": ["survey-search", "survey-show-all", "survey-review", "survey-cancel",
                "survey-row-<uid>", "survey-row-<uid>-worked", "survey-row-<uid>-didnt", "survey-row-<uid>-unknown"],
            "answers": ["answers-indicator", "answers-search", "answers-show-answered", "answers-review",
                "answers-row-<uid>", "answers-row-<uid>-worked", "answers-row-<uid>-didnt", "answers-row-<uid>-unknown",
                "details-mark-worked", "details-mark-didnt", "details-mark-remove", "settings-answers-open"],
            "lists_panel": ["lists-name", "lists-save", "lists-rename", "lists-copy-order", "lists-item-<name>",
                      "lists-load-<name>", "lists-copy-<name>", "lists-delete-<name>", "lists-paste",
                      "lists-paste-clipboard", "lists-import", "lists-missing"],
            "palette": ["palette-open", "palette-input", "palette-item-<n>", "palette-count"],
            "settings": ["settings-open", "theme-<theme>", "settings-text-size", "settings-ui-scale", "settings-motion"],
            "hunt": ["hunt-round", "hunt-progress", "hunt-save", "hunt-play", "hunt-broken", "hunt-works",
                     "hunt-cancel", "hunt-without", "hunt-show-found", "hunt-suspect-<uid>", "active-hunt",
                     "menu-hunt-start", "menu-hunt-cancel"],
            "find": ["find-query", "find-search", "find-stop", "find-status", "find-where-<place>", "find-switch-<switch>",
                "find-types", "find-filter", "find-rows", "find-row-<row>", "find-mods", "find-mod-all", "find-mod-<at>",
                "find-preview", "find-preview-query", "find-type-<extension>", "find-show-in-mods", "find-open", "find-open-folder", "find-copy-line"],
            "logs": ["logs-filter", "logs-lines", "logs-groups", "logs-detail", "logs-open", "logs-sample", "log-<line, 0-based>", "logs-group-<at>",
                     "logs-view", "logs-culprits", "logs-culprit-<n>", "logs-only", "logs-only-go", "logs-only-clear",
                     "logs-launches", "logs-launch-last", "logs-launch-previous", "logs-launch-<n>", "logs-title",
                     "logs-summary", "logs-record", "logs-record-back", "logs-problem", "logs-problem-title",
                     "logs-problem-count", "logs-problem-show", "logs-problem-mods", "logs-go-mod-<n>",
                     "logs-problem-logged", "logs-problem-trace", "logs-wrap-trace", "logs-copy-trace",
                     "logs-since", "logs-since-expand", "logs-since-list", "logs-since-use", "logs-record-use", "logs-reread",
                     "logs-open-file", "logs-copy-path", "logs-wrap-lines", "logs-copy-selection", "logs-group-filter", "logs-more-<at>", "mod-context-item-copy-line"],
            "session_banner": ["session-prompt", "session-prompt-said", "session-prompt-yes", "session-prompt-later", "session-prompt-never"],
            "tour": ["tour-dialog", "tour-title", "tour-body", "tour-dots", "tour-dot-<n>", "tour-back", "tour-next", "tour-done", "tour-skip", "tour-highlight"],
            "first_run": ["first-run", "first-step-<n>", "first-title", "first-content", "first-back", "first-skip", "first-next",
                          "first-start", "first-found-<folder>", "first-folder-<folder>", "first-folder-<folder>-auto",
                          "first-db-<database>", "first-ask-after-games", "first-sort-community", "first-themes", "first-layouts", "layout-<preset>", "first-text-size", "first-ui-scale", "first-nav", "first-rimsort-tags-import"],
            "mod_settings": ["mod-settings-summary", "mod-settings-folder", "mod-settings-read", "mod-settings-filter-<all|off|not-installed>",
                             "mod-settings-list", "mod-settings-file-<file>", "mod-settings-copy-<file>", "mod-settings-aside-<file>", "confirm-mod-settings-aside", "details-tab-settings",
                             "details-settings", "details-settings-file-<file>", "details-settings-folder", "details-settings-copy",
                             "details-settings-xml", "details-settings-problem"],
            "stats": ["stats", "stats-summary", "stats-hours", "stats-worlds-count", "stats-saves-count", "stats-read", "stats-stop",
                      "stats-show-excluded", "stats-list", "stats-world-<n>", "stats-world-<n>-exclude", "stats-detail", "stats-save-<n>-exclude",
                      "stats-top-mods", "stats-unused", "stats-unused-<uid>", "stats-unused-<uid>-show", "stats-more", "stats-empty", "stats-empty-read",
                      "stats-reading", "stats-unreadable"],
            "timelapse": ["timelapse-get-pr", "timelapse-pr", "timelapse-show-pr", "timelapse-mention-2026", "timelapse-setup", "timelapse-preset-<smooth-daily|detailed|high-quality|light-on-disk>",
                          "timelapse-field-<interval|time-of-day|format|quality|height|smooth>", "timelapse-field-<key>-less", "timelapse-field-<key>-more", "timelapse-frames-folder",
                          "timelapse-choose-folder", "timelapse-estimate", "timelapse-apply", "timelapse-take-back", "timelapse-edit-all", "timelapse-in-game",
                          "timelapse-colonies", "timelapse-colony-<id>", "timelapse-colony-<id>-notes", "timelapse-keep-reloaded", "timelapse-include-manual", "timelapse-no-pictures",
                          "timelapse-encoder-card", "timelapse-ffmpeg", "timelapse-ffmpeg-says", "timelapse-ffmpeg-get", "timelapse-ffmpeg-find", "timelapse-ffmpeg-remove", "timelapse-ffmpeg-cancel", "timelapse-ffmpeg-progress",
                          "timelapse-export-card", "timelapse-export-format-<mp4|webm|gif>", "timelapse-export-folder", "timelapse-export-choose-folder", "timelapse-export-default-folder",
                          "timelapse-export-go", "timelapse-export-progress", "timelapse-export-says", "timelapse-export-cancel", "timelapse-export-done", "timelapse-export-open", "timelapse-export-show", "timelapse-export-error", "timelapse-export-stopped"],
            "saves": ["saves-summary", "saves-filter", "saves-read", "saves-open-folder", "saves-folder-all", "saves-folder-<folder>",
                      "saves-list", "saves-item-<at>", "saves-compare", "saves-verdict", "saves-use-list", "saves-differences",
                      "saves-show-all", "saves-show-fewer", "saves-facts", "saves-versions", "saves-open-versions",
                      "saves-list-name", "saves-keep-list"],
            "community": ["settings-community", "settings-community-fetch", "settings-db-rules", "settings-db-works-on", "settings-db-replacements", "settings-db-names", "settings-ask-after-games", "settings-community-problem", "settings-yours-import", "settings-rimsort-tags-import", "settings-rimsort-tags-undo"],
            "load_order": ["active-order-trigger", "active-columns-menu-trigger", "menu-active-order-<load-order|group|load|name|author|version|package|updated|downloaded|activated|size>", "menu-column-<author|version|load|updated|downloaded|activated|size|dependencies>", "menu-columns-reset", "active-column-place", "active-column-name", "active-column-<column>", "active-column-<column>-edge", "active-sorted", "active-order-reset"],
            "inactive": ["inactive-columns-menu-trigger", "inactive-column-name", "inactive-column-<column>", "inactive-column-<column>-edge", "inactive-tabs", "inactive-tab-all", "inactive-tab-new", "inactive-new-activate", "inactive-new-seen", "panel-<p>-strip", "filter-pills", "filter-pill-<n>", "filter-pills-clear", "inactive-reference", "menu-order-<category|name|author|version|package|updated|downloaded|size>",
                         "menu-word-<word, : as ->", "menu-word-reference", "menu-categories", "menu-new-seen", "menu-filter-clear",
                         "mod-<uid>-new", "mod-<uid>-reference"],
            "lists_reference": ["lists-reference", "menu-reference-none", "menu-reference-<n>", "lists-compare-<name>",
                                "lists-comparison", "lists-compare-with", "menu-compare-load-order", "menu-compare-<n>",
                                "lists-compare-summary", "lists-compare-close", "lists-compare-show-all", "lists-compare-show-fewer"],
            "notes": ["details-note", "details-note-edit", "details-note-text", "details-note-tags", "details-note-keep", "details-note-cancel", "mod-<uid>-marks"],
            "set_aside": ["details-aside", "details-aside-<n>", "details-aside-<n>-back", "details-aside-all"],
            "copies": ["details-copies-line", "details-copies", "details-copy-<uid>", "details-copy-<uid>-use", "details-copy-<uid>-remove", "details-copy-remove-confirm", "details-copy-remove-cancel", "details-lookalikes", "details-lookalike-<uid>"],
            "replacements": ["issues-replacements", "issues-replacement-<uid>", "issues-replacement-<uid>-get", "issues-replacement-<uid>-ignore",
                             "details-replaced", "details-replaced-get", "details-replaced-open", "details-replaced-ignore"],
            "workshop": ["workshop-query", "workshop-search", "workshop-filters-toggle", "workshop-downloads", "workshop-related", "workshop-back",
                         "workshop-side", "workshop-facet-<tag|dlc>-<id>", "workshop-keep-<tag|dlc>-<id>", "workshop-hide-<tag|dlc>-<id>",
                         "workshop-hide-unowned", "workshop-show-incompatible", "workshop-mature", "workshop-key", "workshop-key-keep",
                         "workshop-key-forget", "workshop-key-note", "workshop-database-download", "workshop-database-again",
                         "workshop-results", "workshop-found", "workshop-sort", "menu-workshop-sort-<sort>", "workshop-chips",
                         "workshop-chip-<chip>", "workshop-clear-filters", "workshop-collections", "workshop-grid", "workshop-card-<id>",
                         "workshop-card-add-<id>", "workshop-more", "workshop-newest", "workshop-retry", "workshop-details",
                         "workshop-details-close", "workshop-hero", "workshop-title", "workshop-add", "workshop-add-all", "workshop-page",
                         "workshop-notes", "workshop-requires", "workshop-needed-by", "workshop-same-author", "workshop-in-collection",
                         "workshop-shots", "workshop-requires-list", "workshop-need-<id>", "workshop-need-add-<id>", "workshop-description",
                         "workshop-facts", "workshop-dlc"],
            "gallery": ["gallery", "gallery-title", "gallery-count", "gallery-close", "gallery-prev", "gallery-next",
                        "gallery-stage", "gallery-picture", "gallery-loading", "gallery-failed", "gallery-retry",
                        "gallery-thumbs", "gallery-thumb-<n>", "gallery-workshop", "workshop-hero (opens it)",
                        "workshop-shot-<n> (opens it)", "details-hero (opens it)"],
            "selection": ["selection-inactive", "selection-active", "selection-count", "selection-hidden", "selection-activate",
                          "selection-deactivate", "selection-add-list", "menu-selection-list-<n>", "selection-recycle",
                          "selection-clear", "recycle-progress", "confirm-recycle", "confirm-recycle-items",
                          "confirm-recycle-dont-ask", "confirm-recycle-ok", "confirm-recycle-cancel", "settings-ask-recycle"],
            "your_rules": ["details-yours", "details-yours-after", "details-yours-before", "details-yours-cancel", "details-yours-<n>", "details-yours-<n>-remove", "details-yours-<n>-fix", "issues-item-<n>-fix (your_order: move)"],
        },
        "assistant_tools": crate::assistant::tools::describe(),
        "assistant": { "proposals": app.assistant.describe(), "chat": app.chat.describe(&app.settings.prefs.assistant) },
        "shortcuts": {
            "Ctrl/Cmd+K": "command palette (Up/Down move, Return runs, Escape closes)",
            "Ctrl/Cmd+F": "filter both mod lists",
            "Ctrl/Cmd+Z": "undo", "Ctrl/Cmd+Shift+Z or Ctrl+Y": "redo",
            "Ctrl/Cmd+S": "save ModsConfig.xml",
            "Ctrl/Cmd+1..5": "switch screens (Mods, Downloads, Lists, Logs, Saves)",
            "Up/Down/Home/End (Saves screen)": "pick a save", "Return (Saves screen)": "use the selected save's mods",
            "Ctrl/Cmd+1..5": "switch screens (Mods, Downloads, Lists, Logs, Find in files)",
            "Ctrl/Cmd+Shift+F": "Find in files: the caret in its box (Return searches)",
            "Ctrl/Cmd+7": "the Workshop browser (Return in its box searches; Escape closes the details, then a related list)",
            "Up/Down, Left/Right, Return, Ctrl+C (Find in files)": "step through matches, fold or unfold the file, open it, copy the line",
            "F8 / Shift+F8": "next or previous issue in the load order",
            "Up/Down": "move the selection (Mods screen)", "Return": "add or remove the selected mod, or every selected mod (Mods screen)",
            "Ctrl/Cmd+click, Shift+click (a mod row)": "add a mod to the selection or drop it; select the shown rows from the first one selected",
            "Ctrl/Cmd+A (Mods screen)": "select every mod the selection's list shows", "Escape (several selected)": "back to one mod",
            "Alt+Up/Down": "move the selected mod earlier or later",
            "Left/Right": "Mod Swipe skip/add (while it is open)",
            "Left/Right, Home/End, Escape (pictures open)": "the picture before or after, the first or last, close; the wheel or a swipe steps too",
            "Escape": "close menu, cancel customizing, or return inspector to Details",
            "drag a title bar (in Customize mode)": "move a panel", "double-click a title bar (in Customize mode)": "fill the window / restore",
            "drag a mod": "reorder the load order, or drop it on the other list",
        },
    })
}
