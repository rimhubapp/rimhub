//! RimHub: a RimWorld mod manager on Rune, built on RimStack's engine.
//!
//! `cargo run` opens the window on 2,300 made-up mods (`-- --installed` reads yours; a release
//! window reads the installed game unless given `--made-up`). Headless, for agents and CI:
//! `-- --snap out.png --scene review`, `-- --tree tree.json`, `-- --describe`, and `-- --actions '[{"do":"preset","preset":"focus"}]' --snap out.png`.
//! See AGENTS.md.

#![forbid(unsafe_code)]
// Release builds are a windowed app, so Windows opens no console beside them. Debug and
// `tooling` builds keep the console: the headless flags print to it.
#![cfg_attr(
    all(windows, not(debug_assertions), not(feature = "tooling")),
    windows_subsystem = "windows"
)]
// `--describe` builds one large `serde_json::json!` object.
#![recursion_limit = "1024"]

mod agent;
mod answers;
mod app;
mod assistant;
mod before_play;
mod brand;
mod columns;
mod community;
mod confirm;
mod copies;
mod copy_removal;
mod deps;
mod downloads;
mod facts;
mod filter;
mod find;
mod first_run;
mod gallery;
mod game;
mod hidden;
mod history;
mod hub;
mod hunt;
mod images;
mod inactive;
mod info;
mod kept_mods;
mod language;
mod latest;
mod launches;
mod layout;
mod lists;
mod live;
mod local_copy;
mod logs;
mod mod_menu;
mod mod_settings;
mod mod_updates;
mod model;
mod modpack;
mod notes;
mod palette;
mod play;
mod players;
mod prefs;
mod reference;
mod rentry;
mod reports;
mod rimsort_tags;
mod saves;
mod selection;
mod session;
mod settings_screen;
mod setups;
mod shell;
mod sorting;
mod stats;
mod steamcmd;
mod swipe;
mod textures;
mod theme;
mod timelapse;
mod tour;
mod ui;
mod unsubscribe;
mod update;
mod update_actions;
mod versions;
mod workbench;
mod workshop;
mod yours;

#[cfg(test)]
mod atlas_tests;
#[cfg(test)]
mod design_tests;
#[cfg(test)]
mod ui_tests;

use rune::AppSpec;

use crate::app::{Action, App};
use crate::layout::{Panel, Preset};

/// Two made-up lists for the comparison scenes: the load order, and it with mods swapped in,
/// taken out and moved.
fn lists_pair(s: &mut App) {
    let active = s.mods.list(model::Side::Active).to_vec();
    let inactive = s.mods.list(model::Side::Inactive).to_vec();
    let at = |u: u32| format!("#{u}");
    act_all(
        s,
        &[Action::ListSave {
            name: "Vanilla plus".into(),
        }],
    );
    let mut steps = vec![
        Action::Deactivate {
            name: at(active[3]),
        },
        Action::Deactivate {
            name: at(active[9]),
        },
        Action::MoveBefore {
            name: at(active[40]),
            before: at(active[2]),
        },
    ];
    for &u in inactive.iter().step_by(150).take(9) {
        steps.push(Action::Activate { name: at(u) });
    }
    steps.push(Action::ListSave {
        name: "Medieval run".into(),
    });
    steps.push(Action::Revert);
    act_all(s, &steps);
}

/// A game that stands in for the installed one, so a scene shows what an installed game does
/// (nothing reads or writes it).
/// A game RimHub started is running, with "Ask after games" on.
fn answer_now_scene(s: &mut App) {
    stand_in_game(s);
    let _ = s.apply(&Action::ReportsAsk { on: true });
    let ids = s.mods.list(model::Side::Active)[..12]
        .iter()
        .filter_map(|&u| s.mods.get(u).map(model::rule_key))
        .collect();
    s.live.running = true;
    let time = launches::now();
    s.sessions.observe_at(
        true,
        Some(session::Session {
            time,
            ids,
            ..Default::default()
        }),
        true,
        time,
        "",
    );
}

/// The review of a survey's answers: exactly what would be sent, the privacy note and Send, to a
/// made-up server address.
fn survey_review_scene(s: &mut App) {
    use crate::session::Session;
    let uids: Vec<u32> = s.mods.list(model::Side::Active)[..8].to_vec();
    let names = [
        "Lantern Paths",
        "Granite Pantries",
        "Moss Gardens",
        "Canvas Sheds",
        "Rooftop Apiaries",
        "Copper Kilns",
        "Paper Bridges",
        "Wooden Signals",
    ];
    // Made-up mods have no package IDs of their own, which a report needs.
    s.mods.learn(|uid, m| {
        let Some(at) = uids.iter().position(|&u| u == uid) else {
            return false;
        };
        m.id = format!("madeup.mod{at}");
        m.name = names[at].into();
        m.version = if at % 2 == 0 { "1.2.3" } else { "" }.into();
        true
    });
    let keys: Vec<String> = uids
        .iter()
        .filter_map(|&u| s.mods.get(u).map(model::rule_key))
        .collect();
    let _ = s.apply(&Action::ReportsAsk { on: true });
    let _ = s.apply(&Action::ReportsUrl {
        url: "https://reports.example".into(),
    });
    s.sessions.prompt = Some(Session {
        time: 1_000,
        ids: keys,
        ended: launches::now() - 7_200,
        game: "1.6".into(),
        ..Default::default()
    });
    let _ = s.apply(&Action::SurveyOpen);
    for (at, answer) in [
        (0, session::Answer::Worked),
        (1, session::Answer::Didnt),
        (2, session::Answer::Worked),
        (3, session::Answer::Worked),
    ] {
        let _ = s.apply(&Action::SurveyAnswer {
            target: format!("#{}", uids[at]),
            answer,
        });
    }
    s.reports.store.key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into();
    let _ = s.apply(&Action::SurveyPreview);
}

/// Made-up active mods marked by hand for the answers scenes, with package IDs so a review can
/// build a report from them.
fn answers_scene(s: &mut App, marks: usize, sent: usize, show_answered: bool, open: bool) {
    let active = s.mods.list(model::Side::Active).to_vec();
    let picked: Vec<u32> = active
        .into_iter()
        .filter(|&u| s.mods.get(u).is_some_and(|m| !model::is_official(m)))
        .take(marks + sent)
        .collect();
    s.mods.learn(|uid, m| {
        let Some(at) = picked.iter().position(|&u| u == uid) else {
            return false;
        };
        m.id = format!("madeup.answers{at}");
        m.version = if at % 2 == 0 { "1.2.3" } else { "2.0" }.into();
        if at == 3 {
            m.latest_game = "1.4".into();
        }
        true
    });
    for (at, &uid) in picked.iter().take(marks).enumerate() {
        let answer = if at % 3 == 1 {
            crate::session::Answer::Didnt
        } else {
            crate::session::Answer::Worked
        };
        let _ = s.apply(&Action::ModAnswer {
            mods: vec![format!("#{uid}")],
            answer,
        });
    }
    for &uid in picked.iter().skip(marks).take(sent) {
        if let Some(m) = s.mods.get(uid) {
            let key = model::rule_key(m);
            s.reports.store.sent.push(crate::reports::Sent {
                time: launches::now(),
                game: s.mods.current_game(),
                answers: vec![(key.clone(), true)],
                mod_versions: std::collections::HashMap::from([(
                    key,
                    crate::reports::clean_version(&m.version).unwrap_or_default(),
                )]),
            });
        }
    }
    if show_answered {
        let _ = s.apply(&Action::AnswersFilter {
            show: answers::Filter::Answered,
        });
    }
    if open {
        let _ = s.apply(&Action::AnswersOpen);
    }
    s.reports.store.key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into();
    let _ = s.apply(&Action::ReportsUrl {
        url: "https://reports.example".into(),
    });
}

/// Marks `n` more unanswered made-up mods worked, after a scene's first answers went.
fn answers_mark_more(s: &mut App, n: usize) {
    let more: Vec<String> = s
        .mods
        .list(model::Side::Active)
        .iter()
        .copied()
        .filter(|&u| {
            s.mods.get(u).is_some_and(|m| !model::is_official(m))
                && crate::reports::mark_state(s, u).is_none()
        })
        .take(n)
        .map(|u| format!("#{u}"))
        .collect();
    let _ = s.apply(&Action::ModAnswer {
        mods: more,
        answer: crate::session::Answer::Worked,
    });
}

fn answers_review_scene(s: &mut App) {
    answers_scene(s, 3, 0, false, true);
    let _ = s.apply(&Action::SurveyPreview);
}

fn stand_in_game(s: &mut App) {
    s.game = Some(game::Game::at(
        std::path::PathBuf::from("ModsConfig.xml"),
        Default::default(),
    ));
}

/// A made-up Workshop mod in the load order that the game version warns about, selected, with
/// the facts of its files read.
fn details_scene(s: &mut App, tab: workbench::DetailsTab) {
    let active = s.mods.list(model::Side::Active).to_vec();
    let pick = active
        .iter()
        .copied()
        .find(|&u| u % 7 == 2 && s.mods.get(u).is_some_and(|m| s.mods.is_advisory(m)))
        .or_else(|| active.iter().copied().find(|&u| u % 7 == 2))
        .unwrap_or(2);
    act_all(
        s,
        &[
            Action::Select {
                name: format!("#{pick}"),
            },
            Action::DetailsTab { tab },
        ],
    );
    facts::poll(s);
}

/// Unsaved changes, and a sort that would move mods.
fn play_in_the_way(s: &mut App) {
    stand_in_game(s);
    act_all(
        s,
        &[
            Action::Activate { name: "#1".into() },
            Action::MoveBefore {
                name: "#121".into(),
                before: "#0".into(),
            },
            Action::SortPreview,
        ],
    );
}

enum HubScene {
    Feed,
    Empty,
    Offline,
    Updating,
    Git,
    Narrow,
}

/// The Hub with made-up news about made-up mods: some unread, one read, and old news.
enum AssistantScene {
    Setup,
    SetupCli,
    Chat,
    Markdown,
    Proposal,
    Patch,
}

fn assistant_scene(s: &mut App, which: AssistantScene) {
    match which {
        AssistantScene::Setup => {}
        // The coding CLIs, as if found on this PC (the paths are made up).
        AssistantScene::SetupCli => {
            let at = |n: &str| Some(std::path::PathBuf::from(n));
            s.chat.found = assistant::acp::Found {
                npx: at("npx"),
                claude: at("claude"),
                codex: at("codex"),
                gemini: at("gemini"),
            };
        }
        AssistantScene::Chat => assistant::chat::made_up(s, false),
        AssistantScene::Markdown => {
            assistant::chat::made_up(s, false);
            s.chat.entries.clear();
            let answer = "## Fix the patch order\n\nThe patch in **Outland Textures 58** fails because *Simple Armour 77* removes `Gun_Revolver`.\n\n1. Load **Outland Textures 58** after *Simple Armour 77*, or turn it off.\n2. Check the [load order guide](https://example.invalid/guide) and `Defs/ThingDef`.\n\n> A patch that targets a missing def can fail silently.\n\n```xml\n<Operation Class=\"PatchOperationReplace\">\n  <xpath>Defs/ThingDef[defName=\"Gun_Revolver\"]</xpath>\n</Operation>\n```\n\nNothing is changed until you approve a proposal and Save.";
            s.chat.entries.push(assistant::chat::Entry::You {
                text: "Why does my patch fail?".into(),
                attached: vec![],
            });
            s.chat.entries.push(assistant::chat::Entry::Said {
                raw: answer.into(),
                shown: answer.into(),
                done: answer.len(),
            });
        }
        AssistantScene::Proposal => assistant::chat::made_up(s, true),
        AssistantScene::Patch => assistant::chat::made_up_patch(s),
    }
    act_all(
        s,
        &[
            Action::Open {
                panel: Panel::Assistant,
            },
            Action::Maximize {
                panel: Panel::Assistant,
            },
        ],
    );
}

fn hub_scene(s: &mut App, which: HubScene) {
    let now = launches::now();
    if !matches!(which, HubScene::Empty) {
        hub::made_up_feed(s, now);
    }
    if matches!(which, HubScene::Updating) {
        let uid = s.mods.list(model::Side::Active)[0];
        let time = launches::now().saturating_sub(30);
        for (wid, at, have, text) in [
            (
                "9182736401",
                time,
                time - 1,
                "Fixed the alerts on the research bench.",
            ),
            (
                "9182736402",
                time - 60,
                time,
                "Added a new option for window layouts.",
            ),
        ] {
            let package = s.mods.get(uid).unwrap().id.clone();
            s.hub.steam.installed.insert(wid.into(), have);
            s.hub.add(vec![hub::steam::item(
                wid,
                package,
                rimstack_core::sources::changes::Note {
                    time: at,
                    text: text.into(),
                },
            )]);
        }
    }
    if matches!(which, HubScene::Offline) {
        s.hub.view.notice = Some(hub::view::Notice::Offline);
        s.hub.view.checked = Some(now.saturating_sub(3 * 3600));
    }
    s.hub.touch();
    let mut acts = vec![Action::Screen {
        screen: layout::Screen::Hub,
    }];
    if matches!(which, HubScene::Git)
        && let Some(pulled) = s.hub.items.iter().find(|i| i.source == hub::Source::Commit)
    {
        let mut pending = pulled.clone();
        pending.id = "git:made:2".into();
        pending.time = now;
        pending.added = now;
        pending.state = hub::State::Pending;
        pending.acts.push(hub::Act::Update);
        pending.body = "Add a signpost for the north road".into();
        if let Some(summary) = &mut pending.git {
            summary.count = 2;
            summary.details = "Add a signpost for the north road\nThe signpost now points to the workshop and the supply shed.".into();
        }
        acts.push(Action::HubSources {
            only: vec![hub::Source::Commit],
        });
        acts.push(Action::HubMore {
            id: pending.id.clone(),
            open: true,
        });
        s.hub.add(vec![pending]);
    }
    if matches!(which, HubScene::Narrow) {
        acts.push(Action::Open {
            panel: layout::Panel::Details,
        });
    }
    act_all(s, &acts);
}

fn act_all(s: &mut App, actions: &[Action]) {
    for a in actions {
        let _ = s.apply(a);
    }
}

/// Named states for `--snap --scene <name>`, each from the same start.
type Scene = (&'static str, fn(&mut App));

fn columns_scene(s: &mut App, by: &str) {
    use prefs::ModColumn;
    let on =
        [ModColumn::Updated, ModColumn::Size].map(|column| Action::ModColumn { column, on: true });
    act_all(s, &on);
    act_all(s, &[Action::ActiveOrder { by: by.into() }]);
}

pub const SCENES: &[Scene] = &[
    // The default: Inactive | Load order | the inspector, on RimStack's Midnight.
    ("workbench", |_| {}),
    ("outside-order", |s| {
        s.live.outside = Some(vec!["example.outside".into()]);
    }),
    ("focus", |s| {
        act_all(
            s,
            &[Action::Preset {
                preset: Preset::Focus,
            }],
        )
    }),
    ("mirrored", |s| {
        act_all(
            s,
            &[Action::Preset {
                preset: Preset::Mirrored,
            }],
        )
    }),
    ("layout-rimpy", |s| {
        act_all(
            s,
            &[Action::LayoutStyle {
                preset: Preset::RimPy,
            }],
        )
    }),
    ("layout-rimsort", |s| {
        act_all(
            s,
            &[Action::LayoutStyle {
                preset: Preset::RimSort,
            }],
        )
    }),
    ("settings-layout", |s| {
        let _ = s.apply(&Action::LayoutStyle {
            preset: Preset::RimPy,
        });
        let _ = s.apply(&Action::SettingsOpen);
        let _ = s.apply(&Action::SettingsPage {
            page: settings_screen::Page::Appearance,
        });
    }),
    ("customize", |s| {
        act_all(
            s,
            &[
                Action::Customize,
                Action::Close {
                    panel: Panel::Inactive,
                },
            ],
        )
    }),
    ("filtered", |s| {
        act_all(
            s,
            &[Action::Filter {
                text: "fluffy weapons".into(),
            }],
        )
    }),
    ("dirty", |s| {
        act_all(
            s,
            &[
                Action::Activate { name: "#1".into() },
                Action::Select { name: "#2".into() },
            ],
        )
    }),
    // Play with something in the way: unsaved changes and a mod whose requirement is missing.
    ("before-play", |s| {
        play_in_the_way(s);
        s.play.open = true;
    }),
    // The same in the light theme, which tints the dots and the strip differently.
    ("before-play-light", |s| {
        play_in_the_way(s);
        act_all(
            s,
            &[Action::ThemeSet {
                theme: theme::ThemeName::RimhubLight,
            }],
        );
        s.play.open = true;
    }),
    // Only one thing in the way: two loaders under content, with the list already saved.
    ("before-play-errors", |s| {
        stand_in_game(s);
        let active = s.mods.list(model::Side::Active).to_vec();
        let last = format!("#{}", active[active.len() - 1]);
        act_all(
            s,
            &[
                Action::MoveBefore {
                    name: format!("#{}", active[0]),
                    before: last.clone(),
                },
                Action::MoveBefore {
                    name: format!("#{}", active[1]),
                    before: last,
                },
            ],
        );
        let now = s.mods.list(model::Side::Active).to_vec();
        s.mods.mark_saved(now);
        s.play.open = true;
    }),
    // Only unsaved changes: nothing wrong, the game would just start with the saved list.
    ("before-play-unsaved", |s| {
        stand_in_game(s);
        let first = s.mods.list(model::Side::Active)[3];
        act_all(
            s,
            &[Action::Deactivate {
                name: format!("#{first}"),
            }],
        );
        s.play.open = true;
    }),
    // The popup in German, the widest of the Latin languages.
    ("before-play-german", |s| {
        play_in_the_way(s);
        act_all(
            s,
            &[Action::LanguageSet {
                locale: "de".into(),
            }],
        );
        s.play.open = true;
    }),
    ("before-play-russian", |s| {
        play_in_the_way(s);
        act_all(
            s,
            &[Action::LanguageSet {
                locale: "ru".into(),
            }],
        );
        s.play.open = true;
    }),
    // The game emptied its list of mods: the strip offers the last launch's, or the file's.
    ("game-reset", |s| {
        stand_in_game(s);
        s.live.reset = Some((0..42).map(|n| format!("example.mod{n}")).collect());
    }),
    // RimWorld is running: Play says so and waits, and the status bar has a green mark.
    ("game-running", |s| {
        stand_in_game(s);
        s.live.running = true;
    }),
    // A game RimHub started is running with "Ask after games" on: "Answer about mods" by Play.
    ("answer-now", answer_now_scene),
    // That button pressed: the survey says the game is still running.
    ("answer-now-survey", |s| {
        answer_now_scene(s);
        let _ = s.apply(&Action::SurveyNow);
    }),
    ("settings-play", |s| act_all(s, &[Action::SettingsOpen])),
    ("sorting", |s| {
        act_all(
            s,
            &[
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
                Action::SortPreview,
            ],
        )
    }),
    ("sort-rules-updated", |s| s.sort_files.offer = true),
    ("issues", |s| {
        // Two loaders dragged under content: real errors, beside the version advisories.
        let active = s.mods.list(model::Side::Active).to_vec();
        let last = format!("#{}", active[active.len() - 1]);
        act_all(
            s,
            &[
                Action::MoveBefore {
                    name: format!("#{}", active[0]),
                    before: last.clone(),
                },
                Action::MoveBefore {
                    name: format!("#{}", active[1]),
                    before: last,
                },
                Action::Inspect {
                    view: workbench::Inspector::Issues,
                },
                Action::IssueStep { by: 1 },
            ],
        )
    }),
    ("deps", |s| {
        if let Some(r) = deps::DemoRoles::for_mods(&s.mods) {
            act_all(
                s,
                &[
                    Action::MoveBefore {
                        name: format!("#{}", r.anchor_dependents[1]),
                        before: format!("#{}", r.anchor_lib),
                    },
                    Action::Activate {
                        name: format!("#{}", r.inact_clash),
                    },
                    Action::Activate {
                        name: format!("#{}", r.inact_chain_top),
                    },
                    Action::Select {
                        name: format!("#{}", r.mid),
                    },
                    Action::DetailsTab {
                        tab: workbench::DetailsTab::Order,
                    },
                ],
            );
        }
    }),
    ("lists", |s| {
        act_all(
            s,
            &[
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
                Action::Screen {
                    screen: layout::Screen::Lists,
                },
            ],
        );
        s.lists.chosen = Some("From a friend".into());
    }),
    // A list added to the load order with one mod installed (added at the end) and one missing
    // (offered for queueing on Downloads).
    ("lists-add-order", |s| {
        let active = s.mods.list(model::Side::Active)[0];
        let inactive = s.mods.list(model::Side::Inactive)[0];
        let (active_id, inactive_id) = (
            lists::id_of(s.mods.get(active).unwrap()),
            lists::id_of(s.mods.get(inactive).unwrap()),
        );
        let text = format!(
            "Active [{}][No url specified]\nInactive [{}][No url specified]\nMissing [madeup.missing][No url specified]\n",
            active_id, inactive_id
        );
        act_all(
            s,
            &[
                Action::ListImport {
                    name: "With friends".into(),
                    text,
                },
                Action::ListAddToOrder {
                    name: "With friends".into(),
                },
                Action::Screen {
                    screen: layout::Screen::Lists,
                },
            ],
        );
        s.lists.chosen = Some("With friends".into());
    }),
    // The Lists screen's transfer section: the load order text, file saving, modpacks and import.
    ("lists-transfer", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Lists,
                },
                Action::ListsSection {
                    section: lists::Section::Transfer,
                },
            ],
        );
    }),
    // Lists' Earlier load orders and the journal: a list used twice, textures kept and one taken
    // back, a sort kept.
    ("lists-history", |s| {
        act_all(
            s,
            &[
                Action::ListSave {
                    name: "Vanilla plus".into(),
                },
                Action::Toggle { name: "#0".into() },
                Action::ListSave {
                    name: "Medieval run".into(),
                },
                Action::ListLoad {
                    name: "Vanilla plus".into(),
                },
                Action::ListLoad {
                    name: "Medieval run".into(),
                },
                Action::Screen {
                    screen: layout::Screen::Textures,
                },
                Action::TexturesKeep {
                    from: textures::Keep::Earlier,
                    all: true,
                },
            ],
        );
        let kept = s.history.kept.journal.last().map(|e| e.id);
        if let Some(id) = kept {
            act_all(s, &[Action::HistoryTakeBack { id }]);
        }
        act_all(
            s,
            &[
                Action::TexturesStep { by: 1 },
                Action::TexturesKeep {
                    from: textures::Keep::Earlier,
                    all: false,
                },
                Action::SortPreview,
                Action::SortApply,
                Action::Screen {
                    screen: layout::Screen::Lists,
                },
            ],
        );
        act_all(
            s,
            &[Action::ListsSection {
                section: lists::Section::History,
            }],
        );
    }),
    // The Inactive list flat by its newest updates, with the new mods' marks.
    ("inactive-sorted", |s| {
        act_all(
            s,
            &[Action::InactiveOrder {
                by: "updated down".into(),
            }],
        )
    }),
    // The load order with every column on, shown by size; and its two menus.
    ("load-order-columns", |s| columns_scene(s, "size down")),
    ("load-order-grouped", |s| {
        let active = s.mods.list(model::Side::Active);
        let tags = [active[4], active[18]].map(|uid| (uid, vec!["Tweaks".to_string()]));
        s.mods.set_tags(&tags);
        columns_scene(s, "group");
    }),
    // The Tags column on both lists: one tag, several (first and "+N"), and none.
    ("load-order-tags", |s| {
        let active = s.mods.list(model::Side::Active);
        let inactive = s.mods.list(model::Side::Inactive);
        let tag = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        s.mods.set_tags(&[
            (active[2], tag(&["Tweaks"])),
            (active[4], tag(&["Late game", "Raids", "Check"])),
            (active[5], tag(&["Visuals", "Tweaks"])),
            (inactive[0], tag(&["Tweaks"])),
            (inactive[1], tag(&["Raids", "Late game"])),
        ]);
        act_all(
            s,
            &[Action::ModColumn {
                column: prefs::ModColumn::Tags,
                on: true,
            }],
        );
    }),
    ("load-order-columns-menu", |s| {
        columns_scene(s, "load down");
        s.menu = Some("active-columns-menu");
    }),
    ("load-order-order-menu", |s| {
        columns_scene(s, "load down");
        s.menu = Some("active-order");
    }),
    ("inactive-order-menu", |s| {
        act_all(
            s,
            &[Action::InactiveOrder {
                by: "updated down".into(),
            }],
        );
        s.menu = Some("inactive-order");
    }),
    ("inactive-filter-menu", |s| {
        act_all(
            s,
            &[Action::Filter {
                text: "is:workshop has:code".into(),
            }],
        );
        s.menu = Some("inactive-categories");
    }),
    ("inactive-new", |s| {
        act_all(
            s,
            &[Action::Filter {
                text: "is:new".into(),
            }],
        )
    }),
    // The filter's terms as pills under Inactive's header, the plain words left in the box.
    ("filter-pills", |s| {
        act_all(
            s,
            &[Action::Filter {
                text: "is:workshop has:code !is:git !is:outdated older:1 weapons".into(),
            }],
        )
    }),
    // Inactive closed: the pills follow the filter into the load order's header.
    ("filter-pills-active", |s| {
        act_all(
            s,
            &[
                Action::Close {
                    panel: Panel::Inactive,
                },
                Action::Filter {
                    text: "is:new !has:code fluffy".into(),
                },
            ],
        )
    }),
    // The New tab picked, beside a pill: only new, code-free mods, with Activate all.
    ("inactive-new-pills", |s| {
        act_all(
            s,
            &[
                Action::NewShow { on: true },
                Action::Filter {
                    text: "is:new !has:code".into(),
                },
            ],
        )
    }),
    // Two lists compared: what's only in each and what moved.
    ("lists-compare", |s| {
        lists_pair(s);
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Lists,
                },
                Action::ListCompare {
                    name: "Vanilla plus".into(),
                    with: Some("Medieval run".into()),
                },
            ],
        );
    }),
    // A list picked as the reference, its inactive mods marked on the Mods screen.
    ("lists-reference", |s| {
        lists_pair(s);
        act_all(
            s,
            &[
                Action::ListLoad {
                    name: "Vanilla plus".into(),
                },
                Action::ListReference {
                    name: Some("Medieval run".into()),
                },
            ],
        );
    }),
    // A list with mods that aren't installed, named by the Workshop names database.
    ("lists-workshop-names", |s| {
        act_all(
            s,
            &[
                Action::CommunityFetch,
                Action::ListSave {
                    name: "Medieval run".into(),
                },
                Action::ListExport {
                    name: Some("Medieval run".into()),
                },
            ],
        );
        let text = s.lists.exported.take().unwrap_or_default()
            + &format!(
                "[{}]\n[madeup.glitter_tech]\n",
                community::MADE_UP_MISSING.0
            );
        act_all(
            s,
            &[
                Action::ListImport {
                    name: "From a friend".into(),
                    text,
                },
                Action::ListLoad {
                    name: "From a friend".into(),
                },
                Action::Screen {
                    screen: layout::Screen::Lists,
                },
            ],
        );
    }),
    ("palette", |s| {
        act_all(
            s,
            &[Action::PaletteOpen {
                query: Some("lo".into()),
            }],
        )
    }),
    // The mod menu on a Workshop mod that has a tag, and on a Git checkout.
    ("mod-menu", |s| {
        let uid = s.mods.list(model::Side::Active)[11];
        act_all(
            s,
            &[
                Action::Select {
                    name: format!("#{uid}"),
                },
                Action::ModMenu {
                    name: format!("#{uid}"),
                },
            ],
        )
    }),
    ("mod-menu-git", |s| {
        let uid = s.mods.list(model::Side::Active)[0];
        act_all(
            s,
            &[Action::ModMenu {
                name: format!("#{uid}"),
            }],
        )
    }),
    // The menu with four mods chosen: the counts, and the tag taken off only where it is.
    ("mod-menu-many", |s| {
        let active = s.mods.list(model::Side::Active).to_vec();
        let mods: Vec<String> = [11, 12, 13, 14]
            .iter()
            .map(|&n| format!("#{}", active[n]))
            .collect();
        act_all(
            s,
            &[
                Action::SelectMods {
                    mods: mods.clone(),
                    how: selection::How::Only,
                },
                Action::ModMenu {
                    name: mods[0].clone(),
                },
            ],
        )
    }),
    // A tag's heading and its menu.
    ("tag-menu", |s| {
        let uid = s.mods.list(model::Side::Active)[11];
        act_all(
            s,
            &[Action::TagMenu {
                side: model::Side::Active,
                name: format!("#{uid}"),
            }],
        )
    }),
    ("keyboard", |s| act_all(s, &[Action::ShortcutsOpen])),
    // Made-up player answers on: pills on the rows, and the mod with the best figure selected so
    // Details says what its sources say.
    ("reports", |s| {
        act_all(
            s,
            &[
                Action::DatabaseToggle {
                    database: community::Database::Reports,
                    on: true,
                },
                Action::CommunityFetch,
            ],
        );
        let best = s.mods.list(model::Side::Active).iter().copied().find(|&u| {
            s.mods
                .get(u)
                .is_some_and(|m| s.mods.players_say_works(m) && s.mods.is_outdated(&m.latest_game))
        });
        if let Some(uid) = best {
            act_all(
                s,
                &[Action::Select {
                    name: format!("#{uid}"),
                }],
            );
        }
    }),
    // A local mark and a red player pill can coexist on the same mod.
    ("reports-marked", |s| {
        act_all(
            s,
            &[
                Action::DatabaseToggle {
                    database: community::Database::Reports,
                    on: true,
                },
                Action::CommunityFetch,
            ],
        );
        let broken = s.mods.list(model::Side::Active).iter().copied().find(|&u| {
            s.mods.get(u).is_some_and(|m| {
                s.mods
                    .version_claim(m)
                    .pill()
                    .is_some_and(|(_, verdict)| verdict == model::Verdict::Bad)
            })
        });
        if let Some(uid) = broken {
            let name = format!("#{uid}");
            act_all(
                s,
                &[
                    Action::ModVersionIgnore {
                        mods: vec![name.clone()],
                        on: true,
                    },
                    Action::Select { name },
                ],
            );
        }
    }),
    // Downloads with replacements suggested and SteamCMD not yet there.
    ("replacements", |s| {
        let screen = layout::Screen::Downloads;
        let section = downloads::Section::Replacements;
        act_all(
            s,
            &[
                Action::CommunityFetch,
                Action::Screen { screen },
                Action::DownloadsSection { section },
            ],
        );
        community::made_up_many(s);
        s.steamcmd.found = Some(false);
        // Never written to: it only makes the button show.
        s.steamcmd.dir = Some("made-up".into());
    }),
    // A page just published, with the Lists screen's ways to start fresh and share.
    ("rentry", |s| {
        let screen = layout::Screen::Lists;
        act_all(s, &[Action::Screen { screen }]);
        s.rentry.published = Some(rimstack_core::sources::rentry::Published {
            url: "https://rentry.co/made-up-list".into(),
            edit_code: "made-up-code".into(),
        });
        s.rentry.asking = true;
    }),
    // The messages kept, after a few things happened; the status bar tells how the last start
    // went.
    ("messages", |s| {
        s.shell.last_start = Some(shell::LastStart {
            time: 1_796_652_000,
            errors: 3,
        });
        let uid = s.mods.list(model::Side::Inactive)[0];
        let name = format!("#{uid}");
        act_all(
            s,
            &[
                Action::ModsReread,
                Action::Activate { name },
                Action::NoticesOpen,
            ],
        );
    }),
    // Details of a made-up Workshop mod, a tab each, and the overview when nothing is selected.
    ("details-about", |s| {
        details_scene(s, workbench::DetailsTab::About);
        if let Some(uid) = s.selected
            && let Some(m) = s.mods.get(uid)
        {
            let items = [
                (1_731_000_000, "Fixed the tick rate on big colonies and added a setting to turn the new alerts off."),
                (1_726_000_000, "Compatible with 1.5."),
            ].into_iter().map(|(time, text)| hub::steam::item(
                "9182736401", m.id.clone(), rimstack_core::sources::changes::Note { time, text: text.into() }
            )).collect();
            s.hub.items = items;
        }
    }),
    ("details-about-fetch", |s| {
        details_scene(s, workbench::DetailsTab::About);
        act_all(s, &[Action::DetailsFiling { open: true }]);
    }),
    ("details-order", |s| {
        details_scene(s, workbench::DetailsTab::Order)
    }),
    ("details-files", |s| {
        details_scene(s, workbench::DetailsTab::Files)
    }),
    // A made-up mod with two settings files, on the Settings tab.
    ("details-settings", |s| {
        let uid = s.mods.list(model::Side::Active)[1];
        act_all(
            s,
            &[
                Action::Select {
                    name: format!("#{uid}"),
                },
                Action::DetailsTab {
                    tab: workbench::DetailsTab::Settings,
                },
            ],
        )
    }),
    ("mod-settings", |s| act_all(s, &[Action::ModSettingsScan])),
    // An active mod's file open in the editor, with two unsaved changes.
    ("mod-settings-editor", |s| {
        let uid = s.mods.list(model::Side::Active)[1];
        let folder = mod_settings::made_up_folder(&s.mods.get(uid).unwrap().name);
        let file = format!("Mod_{folder}_Settings.xml");
        let base = "SettingsBlock/ModSettings";
        act_all(
            s,
            &[
                Action::ModSettingsScan,
                Action::ModSettingsOpen { file: file.clone() },
                Action::ModSettingsEdit {
                    file: file.clone(),
                    path: format!("{base}/showLetters"),
                    value: "False".into(),
                },
                Action::ModSettingsEdit {
                    file: file.clone(),
                    path: format!("{base}/steelCostFactor"),
                    value: "2.5".into(),
                },
                Action::ModSettingsField {
                    file,
                    path: format!("{base}/alertSound"),
                },
            ],
        )
    }),
    // A list setting with an item just added (a copy of the last, unsaved).
    ("mod-settings-list", |s| {
        let uid = s.mods.list(model::Side::Active)[1];
        let folder = mod_settings::made_up_folder(&s.mods.get(uid).unwrap().name);
        let file = format!("Mod_{folder}_PresetSettings.xml");
        act_all(
            s,
            &[
                Action::ModSettingsScan,
                Action::ModSettingsOpen { file },
                Action::ModSettingsAddItem {
                    path: "SettingsBlock/ModSettings/perDef".into(),
                },
            ],
        )
    }),
    // Timelapse with Progress Renderer in the load order; and without it.
    ("timelapse", |s| {
        timelapse::made_up_pr(s, true);
        act_all(s, &[Action::TimelapseScan]);
    }),
    // The editor over a made-up colony: pictures on disk, a project open part-way through, the
    // colony's name written on it.
    ("timelapse-rename", |s| {
        timelapse::made_up_pr(s, true);
        act_all(s, &[Action::TimelapseScan]);
        timelapse::editor::made_up_project(s, 12);
        act_all(s, &[Action::TimelapseRenameStart]);
    }),
    ("lists-transfer", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Lists,
                },
                Action::ListsSection {
                    section: lists::Section::Transfer,
                },
            ],
        )
    }),
    ("timelapse-editor", |s| {
        timelapse::made_up_pr(s, true);
        act_all(s, &[Action::TimelapseScan]);
        timelapse::editor::made_up_project(s, 12);
        act_all(
            s,
            &[Action::TimelapseEdit {
                edit: timelapse::editor::Edit {
                    name: Some(true),
                    ..Default::default()
                },
            }],
        );
    }),
    // The editor with the output kept in the pictures' own (here square) shape: the preview must
    // still leave the transport and scrub bar on screen (snap it at --size 2000x1050 and 900x560).
    ("timelapse-editor-source", |s| {
        timelapse::made_up_pr(s, true);
        act_all(s, &[Action::TimelapseScan]);
        timelapse::editor::made_up_project(s, 12);
        act_all(
            s,
            &[Action::TimelapseEdit {
                edit: timelapse::editor::Edit {
                    size: Some(timelapse::project::Size::Source),
                    ..Default::default()
                },
            }],
        );
    }),
    // The editor with no FFmpeg anywhere: the encoder card offers the download.
    ("timelapse-ffmpeg-missing", |s| {
        timelapse::made_up_pr(s, true);
        act_all(s, &[Action::TimelapseScan]);
        timelapse::editor::made_up_project(s, 12);
        act_all(s, &[Action::TimelapseFfmpegFind]);
    }),
    // A video half made: FFmpeg found, the bar part-way, a time left, and Cancel.
    ("timelapse-export-running", |s| {
        timelapse::made_up_pr(s, true);
        act_all(s, &[Action::TimelapseScan]);
        timelapse::editor::made_up_project(s, 12);
        timelapse::export::made_up_running(s, 48, 120);
    }),
    ("timelapse-no-pr", |s| act_all(s, &[Action::TimelapseScan])),
    // The setup card after a hand edit (the preset is Custom now).
    ("timelapse-setup", |s| {
        timelapse::made_up_pr(s, true);
        act_all(
            s,
            &[
                Action::TimelapseScan,
                Action::TimelapsePreset {
                    preset: timelapse::setup::Preset::Detailed,
                },
                Action::TimelapseField {
                    key: "quality".into(),
                    value: "93".into(),
                },
            ],
        );
    }),
    ("mod-settings-off", |s| {
        let show = mod_settings::Filter::Off;
        act_all(s, &[Action::ModSettingsFilter { show }])
    }),
    ("mod-settings-gone", |s| {
        let show = mod_settings::Filter::NotInstalled;
        act_all(s, &[Action::ModSettingsFilter { show }])
    }),
    ("mod-settings-aside", |s| {
        let show = mod_settings::Filter::NotInstalled;
        act_all(
            s,
            &[
                Action::ModSettingsFilter { show },
                Action::ModSettingsSetAsideAsk {
                    file: "Mod_RetiredTweaks_TweakSettings.xml".into(),
                },
            ],
        )
    }),
    // The choice of settings files for an export, over the made-up load order.
    ("modpack-export", |s| {
        act_all(s, &[Action::ModSettingsScan, Action::ModpackExportAsk])
    }),
    // What opening a modpack shows: its list, the mods not installed, the settings files.
    ("modpack-import", |s| {
        let shown = modpack::flow::sample(s);
        s.modpack.import = Some(shown);
    }),
    ("overview", |s| {
        act_all(
            s,
            &[
                Action::Select { name: "#2".into() },
                Action::Activate { name: "#1".into() },
            ],
        );
        s.selected = None;
    }),
    ("overview-review", |s| {
        crate::mod_updates::remote::made_up(s);
        if let Some(roles) = crate::deps::DemoRoles::for_mods(&s.mods) {
            act_all(
                s,
                &[Action::Activate {
                    name: format!("#{}", roles.inact_clash),
                }],
            );
        }
        act_all(s, &[Action::DismissPrompt]);
        s.selected = None;
    }),
    ("overview-unread", |s| {
        s.unread =
            Some("RimWorld's folder wasn't found: no game or Workshop folder was set.".into());
        s.selected = None;
    }),
    ("details-rich", |s| {
        act_all(
            s,
            &[Action::Select {
                name: "Outland Biomes 286".into(),
            }],
        )
    }),
    ("downloads", downloads::scene),
    ("downloads-changed", mod_updates::scene),
    // Made-up updates waiting: a checkout behind, an outdated SteamCMD copy, a Workshop mod,
    // a watched item, and a checkout Git couldn't reach.
    ("downloads-updates", mod_updates::remote::scene),
    // The same with the inactive mods and the Git list opened, and one Steam update sent.
    ("downloads-updates-open", mod_updates::remote::scene_open),
    // Steam wasn't running: the update Steam was asked for wasn't done.
    ("downloads-updates-steam", mod_updates::remote::scene_steam),
    // Nothing waiting, but a checkout that can't be pulled, copies of unknown version and
    // unlisted ones, and every checkout.
    ("downloads-updates-cards", mod_updates::remote::scene_cards),
    // Unlisted copies and every checkout, with nothing else to say.
    (
        "downloads-updates-listed",
        mod_updates::remote::scene_listed,
    ),
    (
        "downloads-updates-checking",
        mod_updates::remote::scene_checking,
    ),
    ("settings-mod-updates", |s| {
        mod_updates::remote::made_up(s);
        let _ = s.apply(&Action::ModUpdatesAuto { on: true });
        let _ = s.apply(&Action::SettingsOpen);
        let _ = s.apply(&Action::SettingsPage {
            page: settings_screen::Page::Workshop,
        });
    }),
    // Made-up Workshop mods unsubscribed: done, held at each step, and one Steam refused.
    ("unsubscribe-queue", unsubscribe::scene),
    // The confirmation over the Mods screen, for an active Workshop mod and two inactive ones.
    ("unsubscribe-confirm", |s| {
        let workshop = |s: &App, side| -> Vec<u32> {
            s.mods
                .list(side)
                .iter()
                .copied()
                .filter(|&u| unsubscribe::workshop_id(s, u).is_some())
                .collect()
        };
        let active = workshop(s, model::Side::Active);
        let inactive = workshop(s, model::Side::Inactive);
        let mods = active
            .iter()
            .take(1)
            .chain(inactive.iter().take(2))
            .map(|u| format!("#{u}"))
            .collect();
        act_all(s, &[Action::Unsubscribe { mods }]);
    }),
    ("logs", |s| {
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 200_000 },
                Action::LogsPage {
                    page: logs::Page::Overview,
                },
            ],
        )
    }),
    ("logs-selection", |s| {
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 400 },
                Action::LogsPage {
                    page: logs::Page::Raw,
                },
                Action::LogsSelectRange { from: 3, to: 7 },
            ],
        );
    }),
    ("logs-filtered", |s| {
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 200_000 },
                Action::LogsFilter {
                    text: "cross-reference".into(),
                },
                Action::LogsPage {
                    page: logs::Page::Raw,
                },
            ],
        )
    }),
    // What changed since the last clean launch listed, a run of look-alikes opened, and the
    // log's long lines wrapped.
    ("logs-since", |s| {
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 400 },
                Action::LogsSinceList { on: true },
                Action::LogsWrapLines { on: true },
            ],
        );
        if let Some(&at) = s.logs.listed().iter().find(|&&at| s.logs.run(at).is_some()) {
            act_all(
                s,
                &[Action::LogsToggleRun { at }, Action::LogsSelectGroup { at }],
            );
        }
    }),
    // Blame: the errors counted by the mod they point at.
    ("logs-blame", |s| {
        act_all(
            s,
            &[Action::LogsPage {
                page: logs::Page::Errors,
            }],
        );
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 20_000 },
                Action::LogsView {
                    view: logs::View::Mods,
                },
            ],
        )
    }),
    // One mod's errors, its first picked: the way to the mod beside the trace.
    ("logs-blame-mod", |s| {
        act_all(s, &[Action::LogsGenerate { lines: 20_000 }]);
        let name = s.logs.culprits().iter().find_map(|c| c.name.clone());
        act_all(s, &[Action::LogsOnlyMod { name }]);
        if let Some(&at) = s.logs.listed().first() {
            act_all(s, &[Action::LogsSelectGroup { at }]);
        }
    }),
    // The launches column on the previous launch, read, with a problem picked.
    ("logs-previous", |s| {
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 20_000 },
                Action::LogsPick {
                    log: launches::Pick::Previous,
                },
                Action::LogsSelectGroup { at: 0 },
            ],
        )
    }),
    // A recorded launch whose log wasn't kept: what was recorded of it.
    ("logs-record", |s| {
        act_all(
            s,
            &[
                Action::LogsGenerate { lines: 20_000 },
                Action::LogsPick {
                    log: launches::Pick::Recorded(1),
                },
            ],
        )
    }),
    // A problem with a stack trace, its long lines wrapped; one blamed by its Workshop folder.
    ("logs-problem", |s| {
        act_all(s, &[Action::LogsGenerate { lines: 20_000 }]);
        let groups = s.logs.loaded.as_ref().map(|l| l.groups.clone());
        let at = groups.and_then(|g| g.iter().position(|g| g.trace.len() > 2));
        act_all(
            s,
            &[
                Action::LogsSelectGroup {
                    at: at.unwrap_or(0),
                },
                Action::LogsWrapTrace { on: true },
            ],
        );
    }),
    ("logs-problem-path", |s| {
        act_all(s, &[Action::LogsGenerate { lines: 20_000 }]);
        let groups = s.logs.loaded.as_ref().map(|l| l.groups.clone());
        let at = groups.and_then(|g| g.iter().position(|g| g.head.contains("/294100/")));
        act_all(
            s,
            &[Action::LogsSelectGroup {
                at: at.unwrap_or(0),
            }],
        );
    }),
    // The first run's steps, on made-up folders; the first with no game found.
    ("first-run", |s| {
        act_all(s, &[Action::FirstRunShow { step: Some(0) }])
    }),
    ("first-run-missing", |s| first_run::begin_missing(s, 0)),
    // The intro tour: its first step, the load order's, and Play's (snap it at --size 900x560).
    ("tour-1", |s| act_all(s, &[Action::TourStart])),
    ("tour-4", |s| {
        act_all(s, &[Action::TourStart, Action::TourStep { to: 3 }])
    }),
    ("tour-900", |s| {
        act_all(s, &[Action::TourStart, Action::TourStep { to: 4 }])
    }),
    ("first-run-community", |s| {
        act_all(s, &[Action::FirstRunShow { step: Some(1) }])
    }),
    ("first-run-sorting", |s| {
        act_all(s, &[Action::FirstRunShow { step: Some(2) }])
    }),
    ("first-run-appearance", |s| {
        act_all(s, &[Action::FirstRunShow { step: Some(3) }])
    }),
    ("first-run-start", |s| {
        act_all(s, &[Action::FirstRunShow { step: Some(4) }])
    }),
    // Made-up saves: four colonies (one with three saves, one with two), one that can't be read.
    ("stats", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Stats,
                },
                Action::StatsSelect {
                    world: "Hollow Creek".into(),
                },
            ],
        )
    }),
    // A world and a save left out, with the toggle on so they show.
    ("stats-excluded", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Stats,
                },
                Action::StatsExcludeWorld {
                    world: "Glimmer Bay".into(),
                    excluded: true,
                },
                Action::StatsExcludeSave {
                    file: "Autosave-1".into(),
                    excluded: true,
                },
                Action::StatsShowExcluded { show: true },
                Action::StatsSelect {
                    world: "Hollow Creek".into(),
                },
            ],
        )
    }),
    // No saves in the folder.
    ("stats-empty", |s| {
        act_all(
            s,
            &[Action::Screen {
                screen: layout::Screen::Stats,
            }],
        );
        s.stats.read = Some(stats::Read::default());
        s.stats.revision += 1;
    }),
    // A made-up colony with ten saves, folded to the newest three and the earliest; its mods
    // changed over the run. `--actions '[{"do":"stats_show_all_saves","show":true}]'` unfolds it.
    ("stats-long", |s| {
        act_all(
            s,
            &[Action::Screen {
                screen: layout::Screen::Stats,
            }],
        );
        let now = saves::now();
        let mods = |n: usize, from: usize| -> Vec<String> {
            (from..from + n)
                .map(|i| format!("madeup.longhaul{i}"))
                .collect()
        };
        let mut read = stats::Read::default();
        for n in 0..10u64 {
            // The first four saves lack the newest mods and have three that later left.
            let ids = if n < 4 { mods(8, 0) } else { mods(8, 3) };
            read.entries.push(stats::Entry {
                file: format!("Long Haul {n}.rws"),
                path: format!("madeup/Long Haul {n}.rws"),
                bytes: 40_000_000,
                modified: now.saturating_sub((10 - n) * 86_400),
                facts: Ok(stats::read::Facts {
                    game_version: "1.6.4633 rev1260".into(),
                    mod_names: ids
                        .iter()
                        .map(|i| i.replace("madeup.", "Made-up "))
                        .collect(),
                    mod_ids: ids,
                    play_seconds: Some((20 + n * 12) as f64 * 3600.0),
                    ticks_game: Some(400_000 + n * 600_000),
                    start_abs_tick: Some(615_000),
                    colony: Some("Long Haul".into()),
                    storyteller: Some("Phoebe".into()),
                    difficulty: Some("Rough".into()),
                    world_name: Some("Madeup-V".into()),
                    seed: Some("long-seed".into()),
                    random_value: Some("77".into()),
                    start_tile: Some("1,0".into()),
                    colonists: Some(4 + n as u32),
                }),
            });
        }
        read.entries.reverse();
        s.stats.read = Some(read);
        s.stats.revision += 1;
        // `--actions` may have run first; selecting the world resets the fold, so keep it.
        let unfolded = s.stats.saves_expanded;
        act_all(
            s,
            &[Action::StatsSelect {
                world: "Long Haul".into(),
            }],
        );
        s.stats.saves_expanded = unfolded;
    }),
    ("saves-gallery", |s| {
        act_all(s, &[Action::SavesRead]);
        s.timelapse.found = Some(timelapse::frames::made_up());
        timelapse::editor::made_up_pictures(s, 30);
        let colony = Some(s.timelapse.found.as_ref().unwrap().colonies[0].id.clone());
        act_all(
            s,
            &[Action::SavesGallery {
                open: true,
                colony,
                frame: Some(3),
            }],
        );
    }),
    ("saves", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Saves,
                },
                Action::SavesSelect {
                    name: "Ashfall Outpost".into(),
                },
            ],
        )
    }),
    ("saves-light", |s| {
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::Screen {
                    screen: layout::Screen::Saves,
                },
                Action::SavesSelect {
                    name: "Iron Valley".into(),
                },
            ],
        )
    }),
    ("hub", |s| hub_scene(s, HubScene::Feed)),
    // The Sources popover open under the Hub header.
    ("hub-sources", |s| {
        hub_scene(s, HubScene::Feed);
        act_all(s, &[Action::HubSourcesMenu { open: true }]);
    }),
    ("hub-empty", |s| hub_scene(s, HubScene::Empty)),
    ("hub-offline", |s| hub_scene(s, HubScene::Offline)),
    ("hub-updating", |s| hub_scene(s, HubScene::Updating)),
    ("hub-git", |s| hub_scene(s, HubScene::Git)),
    // The feed in half the width, beside Details.
    ("hub-narrow", |s| hub_scene(s, HubScene::Narrow)),
    ("find", |s| {
        act_all(
            s,
            &[
                Action::FindStart {
                    text: Some("Steel".into()),
                },
                Action::FindStep { by: 1 },
            ],
        )
    }),
    ("find-light", |s| {
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::FindStart {
                    text: Some("Steel".into()),
                },
                Action::FindStep { by: 1 },
            ],
        )
    }),
    ("find-preview-search", |s| {
        act_all(
            s,
            &[
                Action::FindTypes {
                    text: "xml, ".into(),
                },
                Action::FindSwitch {
                    switch: find::Switch::Source,
                    on: Some(false),
                },
                Action::FindStart {
                    text: Some("steel".into()),
                },
                Action::FindStep { by: 1 },
                Action::FindPreviewQuery {
                    text: "steel".into(),
                },
            ],
        );
    }),
    ("find-empty", |s| {
        act_all(
            s,
            &[Action::Screen {
                screen: layout::Screen::Find,
            }],
        )
    }),
    ("find-narrowed", |s| {
        act_all(
            s,
            &[
                Action::FindWhere {
                    place: find::Place::Installed,
                },
                Action::FindSwitch {
                    switch: find::Switch::Word,
                    on: Some(true),
                },
                Action::FindTypes {
                    text: "xml, cs".into(),
                },
                Action::FindSwitch {
                    switch: find::Switch::Source,
                    on: Some(false),
                },
                Action::FindStart {
                    text: Some("Plasteel".into()),
                },
                Action::FindFilter {
                    text: "_things".into(),
                },
                Action::FindStep { by: 1 },
            ],
        )
    }),
    ("empty", |s| {
        act_all(s, &[Action::Customize]);
        act_all(s, &Panel::ALL.map(|panel| Action::Close { panel }));
    }),
    ("theme-warm", |s| {
        act_all(
            s,
            &[Action::ThemeSet {
                theme: theme::ThemeName::RimhubDark,
            }],
        )
    }),
    ("theme-light", |s| {
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::Activate { name: "#1".into() },
            ],
        )
    }),
    ("theme-contrast", |s| {
        act_all(
            s,
            &[Action::ThemeSet {
                theme: theme::ThemeName::Contrast,
            }],
        )
    }),
    ("rail", |s| {
        act_all(
            s,
            &[Action::Navigation {
                nav: prefs::Nav::Rail,
            }],
        )
    }),
    // Two active mods' versions of one texture side by side, the later one used.
    ("textures", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Textures,
                },
                Action::TexturesStep { by: 1 },
            ],
        )
    }),
    ("textures-slider", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Textures,
                },
                Action::TexturesStep { by: 1 },
                Action::TexturesLook {
                    look: textures::Look::Wipe,
                },
                Action::TexturesSplit { at: 0.4 },
                Action::TexturesZoom {
                    scale: 2.0,
                    around: None,
                },
                Action::TexturesPan { x: 0.15, y: -0.1 },
            ],
        )
    }),
    ("textures-light", |s| {
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::Screen {
                    screen: layout::Screen::Textures,
                },
                Action::TexturesStep { by: 1 },
                Action::TexturesKeep {
                    from: textures::Keep::Earlier,
                    all: false,
                },
            ],
        )
    }),
    // The texture on show, set aside from the Details panel's Files tab: Textures follows.
    ("textures-set-aside-elsewhere", |s| {
        act_all(
            s,
            &[Action::Screen {
                screen: layout::Screen::Textures,
            }],
        );
        let picked = s.textures.chosen_pair().and_then(|pair| {
            let shared = s.textures.chosen()?;
            Some((pair.later, format!("Textures/{}.png", shared.name)))
        });
        if let Some((later, file)) = picked {
            act_all(
                s,
                &[Action::HideFile {
                    name: format!("#{later}"),
                    file,
                }],
            );
        }
    }),
    ("textures-difference", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Textures,
                },
                Action::TexturesLook {
                    look: textures::Look::Difference,
                },
            ],
        )
    }),
    // From 1.7: active mods' textures that replace the game's, grouped by mod and folder.
    ("textures-replaces", |s| {
        s.mods.set_game("1.7");
        act_all(
            s,
            &[Action::TexturesPart {
                part: textures::Part::Replaces,
            }],
        );
    }),
    // The same faint replacement shown at full strength, and the difference view.
    ("textures-replaces-boost", |s| {
        s.mods.set_game("1.7");
        act_all(
            s,
            &[
                Action::TexturesPart {
                    part: textures::Part::Replaces,
                },
                Action::TexturesBoost { on: true },
            ],
        );
    }),
    ("textures-replaces-difference", |s| {
        s.mods.set_game("1.7");
        act_all(
            s,
            &[
                Action::TexturesPart {
                    part: textures::Part::Replaces,
                },
                Action::TexturesLook {
                    look: textures::Look::Difference,
                },
            ],
        );
    }),
    // Before 1.7 the section says it needs RimWorld 1.7.
    ("textures-replaces-1-6", |s| {
        s.mods.set_game("1.6");
        act_all(
            s,
            &[Action::TexturesPart {
                part: textures::Part::Replaces,
            }],
        );
    }),
    // From 1.7 (made-up mods are on 1.6): nothing is converted; spare DDS files found.
    ("textures-dds", |s| {
        s.mods.set_game("1.7");
        act_all(
            s,
            &[
                Action::TexturesPart {
                    part: textures::Part::Dds,
                },
                Action::TexturesFindSpare,
                Action::TexturesFold { group: 0 },
            ],
        )
    }),
    // Up to 1.6, where a DDS loads faster: converting, a mod picked, removing all asked.
    ("textures-dds-convert", |s| {
        s.mods.set_game("1.6");
        act_all(
            s,
            &[Action::TexturesPart {
                part: textures::Part::Dds,
            }],
        );
        let third = s.textures.rows().get(2).map(|r| format!("#{}", r.uid));
        act_all(
            s,
            &[
                Action::TexturesPick { name: third },
                Action::TexturesAsk {
                    ask: textures::Ask::RemoveAll,
                },
            ],
        )
    }),
    // The DDS files the game refuses, one mod opened, setting them aside asked.
    ("textures-audit", |s| {
        s.mods.set_game("1.7");
        act_all(
            s,
            &[
                Action::TexturesPart {
                    part: textures::Part::Dds,
                },
                Action::TexturesAudit,
                Action::TexturesFold { group: 1 },
                Action::TexturesAsk {
                    ask: textures::Ask::SetAside,
                },
            ],
        )
    }),
    ("settings", |s| act_all(s, &[Action::SettingsOpen])),
    ("settings-search", |s| {
        act_all(
            s,
            &[
                Action::SettingsOpen,
                Action::SettingsFind { text: "mod".into() },
            ],
        )
    }),
    ("settings-misbehaves", |s| {
        act_all(
            s,
            &[
                Action::SettingsOpen,
                Action::SettingsPage {
                    page: settings_screen::Page::Troubleshooting,
                },
            ],
        )
    }),
    // Translations run longer than English: German and Russian are the widest, so these are
    // where clipped text shows first.
    ("settings-german", |s| {
        act_all(
            s,
            &[
                Action::LanguageSet {
                    locale: "de".into(),
                },
                Action::SettingsOpen,
            ],
        )
    }),
    ("workbench-russian", |s| {
        act_all(
            s,
            &[Action::LanguageSet {
                locale: "ru".into(),
            }],
        )
    }),
    ("first-run-russian", |s| {
        act_all(
            s,
            &[
                Action::LanguageSet {
                    locale: "ru".into(),
                },
                Action::FirstRunShow { step: Some(0) },
            ],
        )
    }),
    // The AI assistant (made-up transcript, nothing sent): its setup cards, a crash explained
    // with a load-order proposal, the mod hunt's card (it lists what the hunt writes), and the
    // chat in a narrow window (snap it at --size 900x560).
    ("assistant-setup", |s| {
        assistant_scene(s, AssistantScene::Setup)
    }),
    ("assistant-setup-cli", |s| {
        assistant_scene(s, AssistantScene::SetupCli)
    }),
    ("assistant", |s| assistant_scene(s, AssistantScene::Chat)),
    ("assistant-markdown", |s| {
        assistant_scene(s, AssistantScene::Markdown)
    }),
    ("assistant-proposal", |s| {
        assistant_scene(s, AssistantScene::Proposal)
    }),
    ("assistant-patch", |s| {
        assistant_scene(s, AssistantScene::Patch)
    }),
    ("assistant-narrow", |s| {
        assistant_scene(s, AssistantScene::Chat)
    }),
    // The assistant's round button with its badge, its floating chat over the Mods screen, its
    // Settings section, and an automatic review's result (snap these at --size 900x560 too).
    ("assistant-bubble", |s| {
        assistant::chat::made_up_review(s);
        s.chat.entries.clear();
        s.chat.review.unseen = 3;
    }),
    ("assistant-float", |s| {
        assistant::chat::made_up(s, false);
        act_all(s, &[Action::AssistantFloat { open: true }]);
    }),
    ("settings-assistant", |s| {
        assistant::chat::made_up(s, false);
        s.settings.prefs.assistant.review = assistant::chat::review::Mode::DuringPlay;
        s.chat.review.last = "No new errors since the last review".into();
        act_all(
            s,
            &[
                Action::SettingsOpen,
                Action::SettingsPage {
                    page: settings_screen::Page::Assistant,
                },
            ],
        )
    }),
    ("assistant-review-result", |s| {
        assistant::chat::made_up_review(s);
        // Taller than usual, so the whole review shows. The badge is for what hasn't been seen:
        // opening the chat clears it, so the bubble scene shows it and this one what it led to.
        act_all(
            s,
            &[
                Action::AssistantFloatSize {
                    width: 420.0,
                    height: 700.0,
                },
                Action::AssistantFloat { open: true },
            ],
        );
    }),
    // A mod hunt two rounds in, and one that found its mod.
    ("hunt", |s| {
        act_all(
            s,
            &[
                Action::HuntStart,
                Action::HuntAnswer { works: false },
                Action::HuntAnswer { works: true },
            ],
        )
    }),
    ("hunt-found", |s| {
        act_all(s, &[Action::HuntStart]);
        let culprit = s.hunt.as_ref().and_then(|h| h.suspects().get(5).copied());
        while let (Some(h), Some(culprit)) = (&s.hunt, culprit) {
            if !h.asking() {
                break;
            }
            let on = s.mods.list(model::Side::Active).contains(&culprit);
            act_all(s, &[Action::HuntAnswer { works: !on }]);
        }
    }),
    // A hunt picked up with its save copied, as an installed game shows it. The copy is made up:
    // a scene never touches the disk.
    ("hunt-copied", |s| {
        act_all(s, &[Action::HuntStart, Action::HuntAnswer { works: false }]);
        hunt_copied(s);
    }),
    ("hunt-light", |s| {
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::HuntStart,
            ],
        );
        hunt_copied(s);
    }),
    // Find in files with searches made before, the Recent menu open.
    ("find-recent", |s| {
        act_all(
            s,
            &[
                Action::FindStart {
                    text: Some("Plasteel".into()),
                },
                Action::FindSwitch {
                    switch: find::Switch::Word,
                    on: Some(true),
                },
                Action::FindStart {
                    text: Some("ThingDef".into()),
                },
                Action::FindStart {
                    text: Some("Steel".into()),
                },
            ],
        );
        s.menu = Some("find-recent");
    }),
    ("find-recent-light", |s| {
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::FindStart {
                    text: Some("Plasteel".into()),
                },
                Action::FindStart {
                    text: Some("Steel".into()),
                },
            ],
        );
        s.menu = Some("find-recent");
    }),
    // The mods with matches, shown in the Mods screen's list (in:search).
    ("find-in-mods", |s| {
        act_all(
            s,
            &[
                Action::FindStart {
                    text: Some("Plasteel".into()),
                },
                Action::FindShowMods,
            ],
        )
    }),
    // A game started from RimHub just ended and "Ask after games" is on: the banner asks.
    ("session-prompt", |s| {
        let _ = s.apply(&Action::ReportsAsk { on: true });
        s.sessions.prompt = Some(session::Session {
            time: 1_000,
            ids: vec!["ann.roads".into()],
            ended: 1_100,
            game: "1.6".into(),
            ..Default::default()
        });
    }),
    // The survey after a game: twenty made-up mods, a few new, updated or not listing the game,
    // with a couple answered and one with an earlier answer as a hint.
    ("survey", |s| {
        use crate::session::Session;
        let uids: Vec<u32> = s.mods.list(model::Side::Active)[..20].to_vec();
        let keys: Vec<String> = uids
            .iter()
            .filter_map(|&u| s.mods.get(u).map(model::rule_key))
            .collect();
        let now = launches::now();
        s.mods.learn(|uid, m| {
            let Some(at) = uids.iter().position(|&u| u == uid) else {
                return false;
            };
            m.updated = (at % 7 == 3).then(|| now - 36_000);
            m.latest_game = if at % 9 == 4 { "1.4" } else { "1.6" }.into();
            true
        });
        let _ = s.apply(&Action::ReportsAsk { on: true });
        s.sessions.prompt = Some(Session {
            time: now - 8_000,
            ids: keys.clone(),
            ended: now - 7_200,
            game: "1.6".into(),
            before_time: now - 90_000,
            // The first twenty minus the two nearest the end are what the game before ran.
            before: keys[..18].to_vec(),
            ..Default::default()
        });
        s.sessions
            .said
            .insert((keys[5].clone(), "1.6".into()), true);
        let _ = s.apply(&Action::SurveyOpen);
        for (uid, answer) in [
            (uids[0], session::Answer::Worked),
            (uids[1], session::Answer::Didnt),
            (uids[2], session::Answer::Worked),
        ] {
            let _ = s.apply(&Action::SurveyAnswer {
                target: format!("#{uid}"),
                answer,
            });
        }
    }),
    ("survey-review", survey_review_scene),
    // Send pressed: back at the questions, the sent answers marked and at the end, and the
    // top bar's indicator saying the send went.
    ("survey-sent", |s| {
        survey_review_scene(s);
        let _ = s.apply(&Action::SurveySend);
    }),
    // Made-up community data downloaded, the works-on list switched off again.
    ("settings-community", |s| {
        act_all(
            s,
            &[
                Action::CommunityFetch,
                Action::DatabaseToggle {
                    database: community::Database::WorksOn,
                    on: false,
                },
                Action::SettingsOpen,
            ],
        );
        let _ = s.apply(&Action::SettingsPage {
            page: settings_screen::Page::LoadOrder,
        });
    }),
    // Two rules of your own on the selected mod, one broken, and a third waiting for its mod.
    ("your-rules", |s| {
        let active = s.mods.list(model::Side::Active).to_vec();
        let (one, two, three) = (
            format!("#{}", active[3]),
            format!("#{}", active[4]),
            format!("#{}", active[9]),
        );
        act_all(
            s,
            &[
                Action::Select { name: two.clone() },
                Action::UserRuleAdd {
                    first: one.clone(),
                    then: two.clone(),
                },
                Action::UserRuleAdd {
                    first: three,
                    then: two,
                },
                Action::DetailsTab {
                    tab: workbench::DetailsTab::Order,
                },
                Action::UserRulePick {
                    how: Some(yours::Pick::Before),
                },
            ],
        )
    }),
    // A made-up mod with your note, and the note on another being written.
    ("notes", |s| {
        let active = s.mods.list(model::Side::Active).to_vec();
        act_all(
            s,
            &[Action::Select {
                name: format!("#{}", active[5]),
            }],
        )
    }),
    ("note-editing", |s| {
        let active = s.mods.list(model::Side::Active).to_vec();
        act_all(
            s,
            &[Action::NoteEdit {
                name: format!("#{}", active[3]),
            }],
        )
    }),
    // A made-up mod installed twice (its Workshop copy newer) and a "(Continued)" lookalike.
    ("copies", |s| {
        let active = s.mods.list(model::Side::Active).to_vec();
        copies::made_up(s);
        act_all(
            s,
            &[
                Action::Select {
                    name: format!("#{}", active[7]),
                },
                Action::DetailsTab {
                    tab: workbench::DetailsTab::Files,
                },
            ],
        )
    }),
    ("copies-remove", |s| {
        let local = s.mods.list(model::Side::Active)[7];
        if let Some(workshop) = copies::made_up(s) {
            act_all(
                s,
                &[
                    Action::CopyUse {
                        name: format!("#{workshop}"),
                    },
                    Action::DetailsTab {
                        tab: workbench::DetailsTab::Files,
                    },
                ],
            );
            copy_removal::preview(s, local);
        }
    }),
    // Several inactive mods selected (a Shift+click run and a Ctrl+click), the bar under them.
    ("multi-select", |s| multi_select(s, model::Side::Inactive)),
    // Several load-order mods selected, the bar offering Deactivate.
    ("multi-select-active", |s| {
        multi_select(s, model::Side::Active)
    }),
    // The Recycle Bin's question for the selection, two of the selected mods staying.
    ("multi-select-recycle", |s| {
        multi_select(s, model::Side::Inactive);
        let chosen = selection::chosen(s);
        copy_removal::preview_selection(s, &chosen, 2);
    }),
    // Both copies in the load order: an issue, resolved from the Files tab.
    ("copies-issue", |s| {
        let copy = copies::made_up(s);
        if let Some(copy) = copy {
            act_all(
                s,
                &[
                    Action::Activate {
                        name: format!("#{copy}"),
                    },
                    Action::Inspect {
                        view: workbench::Inspector::Issues,
                    },
                ],
            );
        }
    }),
    ("copies-light", |s| {
        let active = s.mods.list(model::Side::Active).to_vec();
        copies::made_up(s);
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::Select {
                    name: format!("#{}", active[9]),
                },
                Action::DetailsTab {
                    tab: workbench::DetailsTab::Files,
                },
            ],
        )
    }),
    // A made-up texture mod with two textures set aside.
    ("set-aside", |s| {
        if let Some(&uid) = s.hidden.made_up.keys().next() {
            act_all(
                s,
                &[
                    Action::Select {
                        name: format!("#{uid}"),
                    },
                    Action::DetailsTab {
                        tab: workbench::DetailsTab::Files,
                    },
                ],
            );
        }
    }),
    ("notes-light", |s| {
        let active = s.mods.list(model::Side::Active).to_vec();
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::Select {
                    name: format!("#{}", active[5]),
                },
            ],
        )
    }),
    // RimSort's rules imported (one broken by the load order) and the replacements fetched:
    // Issues lists the broken rule with Move, and the mods that have a replacement.
    ("issues-community", |s| {
        act_all(
            s,
            &[
                Action::CommunityFetch,
                Action::UserRulesImport,
                Action::Inspect {
                    view: workbench::Inspector::Issues,
                },
            ],
        )
    }),
    // A mod with a replacement suggested, in Details.
    ("details-replaced", |s| {
        act_all(s, &[Action::CommunityFetch]);
        if let Some(&uid) = community::replaced(s).first() {
            act_all(
                s,
                &[Action::Select {
                    name: format!("#{uid}"),
                }],
            );
        }
    }),
    // A requirement that isn't installed, named by the Workshop names database.
    ("details-workshop-name", |s| {
        act_all(s, &[Action::CommunityFetch]);
        let needy = (0..s.mods.total() as u32).find(|&u| {
            s.deps()
                .of(u)
                .requires
                .iter()
                .any(|r| r.package_id == community::MADE_UP_MISSING.0)
        });
        if let Some(uid) = needy {
            act_all(
                s,
                &[
                    Action::Select {
                        name: format!("#{uid}"),
                    },
                    Action::DetailsTab {
                        tab: workbench::DetailsTab::Order,
                    },
                ],
            );
        }
    }),
    // The Workshop browser on made-up items: one opened, one queued with what it requires.
    ("workshop", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Workshop,
                },
                Action::WorkshopAdd {
                    id: Some("3100000003".into()),
                    with_requirements: false,
                },
                Action::WorkshopSelect {
                    id: Some("3100000002".into()),
                },
            ],
        )
    }),
    ("workshop-light", |s| {
        act_all(
            s,
            &[
                Action::ThemeSet {
                    theme: theme::ThemeName::RimhubLight,
                },
                Action::Screen {
                    screen: layout::Screen::Workshop,
                },
                Action::WorkshopSelect {
                    id: Some("3100000002".into()),
                },
            ],
        )
    }),
    ("workshop-sort-menu", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Workshop,
                },
                Action::WorkshopKeyKeep {
                    key: Some(workshop::Secret("made-up".into())),
                },
            ],
        );
        s.menu = Some("workshop-sort");
    }),
    ("workshop-description", |s| {
        act_all(
            s,
            &[
                Action::Screen {
                    screen: layout::Screen::Workshop,
                },
                Action::WorkshopKeyKeep {
                    key: Some(workshop::Secret("made-up".into())),
                },
                Action::WorkshopSelect {
                    id: Some("3100000002".into()),
                },
            ],
        );
    }),
    // A search with filters in use, with a made-up key: Steam's sorts, stars, collections.
    ("workshop-key", |s| {
        act_all(
            s,
            &[
                Action::WorkshopKeyKeep {
                    key: Some(workshop::Secret("made-up".into())),
                },
                Action::WorkshopTag {
                    tag: "1.6".into(),
                    include: true,
                },
                Action::WorkshopTag {
                    tag: "Translation".into(),
                    include: false,
                },
                Action::WorkshopSelect {
                    id: Some("2009463077".into()),
                },
            ],
        )
    }),
    // A related list: what an item requires.
    ("workshop-related", |s| {
        act_all(
            s,
            &[Action::WorkshopRelated {
                which: workshop::Related::Requires,
                id: Some("3100000002".into()),
            }],
        )
    }),
    ("workshop-none", |s| {
        act_all(
            s,
            &[
                Action::WorkshopTag {
                    tag: "Scenario".into(),
                    include: true,
                },
                Action::WorkshopSearch {
                    text: Some("harmony".into()),
                },
            ],
        )
    }),
    // The picture viewer over the Workshop browser: a made-up key's item, its first screenshot.
    ("gallery-workshop", |s| gallery_workshop(s, false)),
    ("gallery-workshop-light", |s| gallery_workshop(s, true)),
    // An installed (made-up) mod's pictures, with its Workshop pictures added.
    ("gallery-mod", |s| {
        act_all(
            s,
            &[
                Action::Select { name: "#5".into() },
                Action::GalleryOpen {
                    source: gallery::Source::Mod,
                    index: 0,
                    name: None,
                },
                Action::GalleryWorkshop,
            ],
        )
    }),
    // The left rail's Downloads pill: work to go, all finished, one failed (with Logs' count).
    ("rail-downloads", |s| rail_downloads(s, Queue::Going, None)),
    ("rail-downloads-done", |s| {
        rail_downloads(s, Queue::Done, None)
    }),
    ("rail-downloads-failed", |s| {
        rail_downloads(s, Queue::Failed, None)
    }),
    ("rail-downloads-light", |s| {
        rail_downloads(s, Queue::Failed, Some(theme::ThemeName::RimhubLight))
    }),
    ("rail-downloads-contrast", |s| {
        rail_downloads(s, Queue::Done, Some(theme::ThemeName::Contrast))
    }),
    // The same pills in the top tabs.
    ("tabs-downloads-failed", |s| {
        rail_downloads(s, Queue::Failed, None);
        act_all(
            s,
            &[Action::Navigation {
                nav: prefs::Nav::Tabs,
            }],
        );
    }),
    // Collections with a made-up key: the collection has no picture, and says so.
    ("workshop-collections", |s| workshop_collections(s, false)),
    ("workshop-collections-light", |s| {
        workshop_collections(s, true)
    }),
    // One made-up collection opened: its items and "Save as list".
    ("workshop-collection", |s| {
        workshop_collections(s, false);
        act_all(
            s,
            &[Action::WorkshopSelect {
                id: Some("3000000001".into()),
            }],
        );
    }),
    // Cards still loading their pictures beside ones that have theirs.
    ("workshop-loading", |s| {
        act_all(
            s,
            &[
                Action::WorkshopKeyKeep {
                    key: Some(workshop::Secret("made-up".into())),
                },
                Action::WorkshopTag {
                    tag: "1.5".into(),
                    include: true,
                },
            ],
        );
        let ids: Vec<String> = s
            .workshop
            .rows
            .iter()
            .take(2)
            .map(|r| r.id.clone())
            .collect();
        for id in ids {
            s.workshop.pictures.remove(&id);
        }
    }),
    // Settings' Workshop section with a made-up key kept (a tall window shows it).
    ("settings-workshop-key", |s| {
        act_all(
            s,
            &[
                Action::WorkshopKeyKeep {
                    key: Some(workshop::Secret("made-up".into())),
                },
                Action::SettingsOpen,
            ],
        );
        let _ = s.apply(&Action::SettingsPage {
            page: settings_screen::Page::Workshop,
        });
    }),
    ("settings-workshop-nokey", |s| {
        act_all(s, &[Action::SettingsOpen])
    }),
    // Local marks, the answers page, its review and its top-bar indicator.
    ("answers-menu", |s| {
        let uid = s
            .mods
            .list(model::Side::Active)
            .iter()
            .copied()
            .find(|&u| s.mods.get(u).is_some_and(|m| !model::is_official(m)))
            .unwrap_or(0);
        act_all(
            s,
            &[
                Action::ModAnswer {
                    mods: vec![format!("#{uid}")],
                    answer: session::Answer::Worked,
                },
                Action::Select {
                    name: format!("#{uid}"),
                },
                Action::ModMenu {
                    name: format!("#{uid}"),
                },
            ],
        );
    }),
    ("answers-card", |s| {
        let uid = s
            .mods
            .list(model::Side::Active)
            .iter()
            .copied()
            .find(|&u| s.mods.get(u).is_some_and(|m| !model::is_official(m)))
            .unwrap_or(0);
        act_all(
            s,
            &[
                Action::ModAnswer {
                    mods: vec![format!("#{uid}")],
                    answer: session::Answer::Worked,
                },
                Action::Select {
                    name: format!("#{uid}"),
                },
                Action::DetailsTab {
                    tab: workbench::DetailsTab::About,
                },
            ],
        );
    }),
    ("answers-indicator", |s| {
        answers_scene(s, 3, 0, false, false)
    }),
    ("answers-page", |s| answers_scene(s, 3, 1, false, true)),
    ("answers-answered", |s| answers_scene(s, 3, 1, true, true)),
    ("answers-review", answers_review_scene),
    // Send pressed on the answers page: still the list, the sent mods marked sent.
    ("answers-sent", |s| {
        answers_review_scene(s);
        let _ = s.apply(&Action::SurveySend);
    }),
    // The send queue open under the indicator: two answers not sent yet and a send that went.
    ("answers-queue", |s| {
        answers_review_scene(s);
        let _ = s.apply(&Action::SurveySend);
        answers_mark_more(s, 2);
        let _ = s.apply(&Action::AnswersQueue { open: true });
    }),
    // A send with no reports server set: kept waiting, and why.
    ("answers-queue-waiting", |s| {
        answers_review_scene(s);
        let _ = s.apply(&Action::ReportsUrl { url: String::new() });
        let _ = s.apply(&Action::SurveyPreview);
        let _ = s.apply(&Action::SurveySend);
        let _ = s.apply(&Action::AnswersQueue { open: true });
    }),
    ("update-notice", crate::update_actions::demo),
    ("settings-update", |s| {
        crate::update_actions::demo(s);
        act_all(s, &[Action::SettingsOpen]);
    }),
];

fn gallery_workshop(s: &mut App, light: bool) {
    if light {
        act_all(
            s,
            &[Action::ThemeSet {
                theme: theme::ThemeName::RimhubLight,
            }],
        );
    }
    act_all(
        s,
        &[
            Action::WorkshopKeyKeep {
                key: Some(workshop::Secret("made-up".into())),
            },
            Action::WorkshopSelect {
                id: Some("2009463077".into()),
            },
            Action::GalleryOpen {
                source: gallery::Source::Workshop,
                index: 1,
                name: None,
            },
        ],
    )
}

/// Where the Downloads queue stands in the rail scenes.
#[derive(Clone, Copy, PartialEq)]
enum Queue {
    Going,
    Done,
    Failed,
}

/// The rail on the Mods screen with the made-up Downloads queue in a state, the made-up log's
/// errors counted beside it.
fn rail_downloads(s: &mut App, queue: Queue, theme: Option<theme::ThemeName>) {
    if let Some(theme) = theme {
        act_all(s, &[Action::ThemeSet { theme }]);
    }
    downloads::scene(s);
    act_all(
        s,
        &[
            Action::Navigation {
                nav: prefs::Nav::Rail,
            },
            Action::LogsGenerate { lines: 20_000 },
            Action::Screen {
                screen: layout::Screen::Mods,
            },
        ],
    );
    let d = &mut s.downloads;
    let n = d.entries.len();
    for (at, e) in d.entries.iter_mut().enumerate() {
        e.state = match queue {
            Queue::Going if e.state.finished() => downloads::State::Queued,
            Queue::Going => continue,
            Queue::Failed if at + 1 == n => downloads::State::Failed {
                why: "Steam couldn't be reached".into(),
            },
            Queue::Done | Queue::Failed => downloads::State::Done,
        };
    }
    d.revision += 1;
}

fn workshop_collections(s: &mut App, light: bool) {
    if light {
        act_all(
            s,
            &[Action::ThemeSet {
                theme: theme::ThemeName::RimhubLight,
            }],
        );
    }
    act_all(
        s,
        &[
            Action::WorkshopKeyKeep {
                key: Some(workshop::Secret("made-up".into())),
            },
            Action::WorkshopSwitch {
                switch: workshop::Switch::Collections,
                on: Some(true),
            },
        ],
    )
}

/// Selects a run of `side`'s shown mods and one more further down, as Shift+ and Ctrl+click do,
/// with a list kept so "Add to list" shows.
fn multi_select(s: &mut App, side: model::Side) {
    let shown = selection::shown(s, side);
    let name = |u: u32| format!("#{u}");
    act_all(
        s,
        &[
            Action::ListSave {
                name: "Medieval run".into(),
            },
            Action::SelectMods {
                mods: vec![name(shown[3])],
                how: selection::How::Only,
            },
            Action::SelectMods {
                mods: vec![name(shown[7])],
                how: selection::How::Range,
            },
            Action::SelectMods {
                mods: vec![name(shown[11])],
                how: selection::How::Toggle,
            },
        ],
    );
}

/// Shows the hunt's save as copied, the way an installed game's hunt says it.
fn hunt_copied(s: &mut App) {
    if let Some(h) = &mut s.hunt {
        h.backup = hunt::Backup::Copied {
            save: "Iron Valley.rws".into(),
            copy: std::path::PathBuf::from("save-before-search/Iron Valley.rws"),
        };
    }
}

/// A release window has no console: a panic leaves a short note in RimHub's own folder so it
/// can be reported instead of vanishing.
fn keep_panic_log() {
    use std::io::Write;
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = mod_updates::remote::data_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let backtrace = std::backtrace::Backtrace::force_capture();
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("crash.log"))
            {
                let _ = writeln!(file, "{info}\n{backtrace}\n");
            }
        }
        previous(info);
    }));
}

static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn startup_mark(stage: &str) {
    use std::io::Write;
    if let Some(start) = STARTED.get()
        && let Some(path) = std::env::var_os("RIMHUB_STARTUP_LOG")
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(file, "{} ms  {stage}", start.elapsed().as_millis());
    }
}

fn main() {
    STARTED.get_or_init(std::time::Instant::now);
    startup_mark("main");
    keep_panic_log();
    // RimHub knows which mods changed from its own stamps (`live`, `kept_mods`); core's record of
    // every file costs a rescan as much as it saves.
    rimstack_core::mods::library::remember_code(false);
    // A short-lived copy started to ask Steam to subscribe: it does only that.
    if let Some(code) = downloads::steamworks_request() {
        std::process::exit(code);
    }
    // The stdio relay an agent spawns to reach the assistant's MCP server (A7).
    if let Some(code) = assistant::mcp::bridge_from_args() {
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
    // A 1080p-sized window, shrunk to fit a smaller or scaled screen; headless runs get the
    // same size from their virtual 1920×1080 display.
    rune::run_windows(|displays| {
        let mut window =
            rune::WindowSpec::new("rimhub", spec(window_size(displays))).map_app(|app| {
                app.on_popup_menu(|s, request, _| s.row_popup = Some(request))
                    .in_window_popup_menus(true)
                    .on_placement(|s, placement, _| {
                        if let Some(path) = &s.layout_path {
                            layout::save_placement(path, placement);
                        }
                        false
                    })
            });
        let temporary = std::env::args()
            .chain(rune::extra_args().iter().cloned())
            .any(|arg| matches!(arg.as_str(), "--fresh" | "--layout"));
        if !temporary
            && displays.iter().any(|display| display.id.is_some())
            && let Some(saved) = layout::default_path()
                .as_deref()
                .and_then(layout::load_placement)
        {
            window = window.window_placement(saved);
        }
        [window]
    });
    // A coding CLI the assistant started must not outlive the window.
    assistant::acp::shutdown_all();
}

/// The size RimHub opens at, in points: 1920×1080, or the primary display's work area when that's
/// smaller, less room for the window's frame.
fn window_size(displays: &[rune::Display]) -> (f32, f32) {
    let (want_w, want_h) = (1920.0_f32, 1080.0_f32);
    // A headless run's virtual display (no id) stands for no real screen: snaps get the full size.
    let Some(d) = displays
        .iter()
        .find(|d| d.primary)
        .or(displays.first())
        .filter(|d| d.id.is_some())
    else {
        return (want_w, want_h);
    };
    let (_, (w, h)) = d.work_area();
    let scale = d.scale.max(1.0) as f32;
    let (room_w, room_h) = (w as f32 / scale, h as f32 / scale - 40.0);
    if room_w <= 0.0 || room_h <= 0.0 {
        return (want_w, want_h);
    }
    (want_w.min(room_w).max(900.0), want_h.min(room_h).max(560.0))
}

/// Starts the window's background work: the mod scan first, then, once it's in, everything else.
fn setup_window(s: &mut App, waker: rune::Waker) {
    if s.startup.is_some() {
        agent::start_scan(s, waker);
        return;
    }
    s.lists.read(Some(&waker));
    s.history.read(Some(&waker));
    s.hub.read(Some(&waker));
    let game = s.mods.current_game();
    s.community
        .read(&game, s.mods.installed_keys(), Some(&waker));
    s.settings.watch(waker.clone());
    s.hunt_keeper.run_in_background(waker.clone());
    s.find.keep_recent_in_background();
    s.textures.preview_images.run_in_background();
    s.textures.preview_images.wake_view_on_decode(waker.clone());
    s.waker = Some(waker);
    live::poll(s);
    first_run::look_soon(s);
    s.versions.root = crate::mod_updates::remote::data_dir().map(|d| d.join("versions"));
    crate::versions::refresh(s);
    s.images.run_in_background();
    s.gallery.images.run_in_background();
    // A layout kept on the Saves screen opens there: read them now, off this thread.
    if s.screen == layout::Screen::Stats {
        stats::wanted(s);
    }
    if matches!(s.screen, layout::Screen::Saves | layout::Screen::Hub) {
        saves::wanted(s);
    }
    if s.screen == layout::Screen::Textures {
        textures::wanted(s);
    }
    if matches!(s.screen, layout::Screen::Workshop | layout::Screen::Hub) {
        workshop::wanted(s);
    }
}

fn spec(size: (f32, f32)) -> AppSpec<App> {
    AppSpec {
        scenes: SCENES,
        min_size: Some((900.0, 560.0)),
        on_key: Some(ui::on_key),
        setup: Some(setup_window),
        poll: Some(|s: &mut App, _, tx| {
            if s.startup.is_some() {
                return agent::poll_scan(s);
            }
            ui::open_pending(s, tx)
                | s.poll()
                | s.settings.poll()
                | ui::logs::reveal(s, tx)
                | ui::find::reveal(s, tx)
                | s.textures.preview_images.take_view_change()
                | ui::textures::reveal(s, tx)
                | ui::reveal_pending(s, tx)
                | play::poll(s)
                | first_run::poll(s)
                | ui::workshop::reset_scroll(s, tx)
                | ui::answers::reset_scroll(s, tx)
                | workshop::window_effects(s, tx)
                | update_actions::window_effects(s, tx)
                | mod_updates::remote::window_effects(s, tx)
                | settings_screen::window_effects(s, tx)
                | timelapse::editor::window_effects(s, tx)
        }),
        ..AppSpec::new(brand::NAME, size, agent::startup, ui::view)
    }
}
