//! The first run's window: the brand and the steps down the left, the step on show beside them,
//! Back / Skip to Start / Next (or Start) at the bottom. RimStack's layout, in RimHub's tokens.

use crate::language::tr;
use crate::tr;
use rune::{El, FileDialogOptions, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Kit, ScrollBar, SegmentedControl};

use super::{act, icons, lucide};
use crate::app::{Action, App};
use crate::community::Database;
use crate::first_run::{FirstRun, Folder, Found, STEPS};
use crate::prefs::{Nav, UI_SCALES};

const TEXT_SIZES: [f32; 4] = [1.0, 1.1, 1.25, 1.5];

pub fn body(s: &App, f: &FirstRun, k: &Kit) -> El {
    let (name, meaning) = STEPS[f.step];
    let last = f.step + 1 == STEPS.len();
    let back = (f.step > 0).then(|| {
        let to = f.step - 1;
        Button::new(tr("Back"))
            .variant(ButtonVariant::Neutral)
            .on_press(move |s: &mut App| act(s, Action::FirstRunStep { step: to }))
            .control_size(ControlSize::ExtraLarge)
            .build(k)
            .key("first-back")
    });
    let skip = (!last).then(|| {
        Button::new(tr("Skip to Start"))
            .variant(ButtonVariant::GhostMuted)
            .on_press(|s: &mut App| act(s, Action::FirstRunStart))
            .control_size(ControlSize::ExtraLarge)
            .build(k)
            .key("first-skip")
            .help(tr("Keep everything as it is and start"))
    });
    let next = match last {
        false => {
            let to = f.step + 1;
            Button::new(tr("Next"))
                .variant(ButtonVariant::Submit)
                .on_press(move |s: &mut App| act(s, Action::FirstRunStep { step: to }))
                .control_size(ControlSize::ExtraLarge)
                .build(k)
                .key("first-next")
        }
        true => Button::new(tr("Start"))
            .icon(&lucide::CHECK)
            .variant(ButtonVariant::Submit)
            .on_press(|s: &mut App| act(s, Action::FirstRunStart))
            .control_size(ControlSize::ExtraLarge)
            .build(k)
            .key("first-start"),
    };
    let buttons = row()
        .key("first-buttons")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0))
        .children(back)
        .children(skip)
        .child(next);
    let content = col()
        .key("first-content")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .pr(12.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(super::atlas::display("first-title", tr(name)))
                .child(super::atlas::meta(tr(meaning))),
        )
        .children((f.step == 0).then(|| {
            block(
                tr("Language"),
                vec![
                    row()
                        .w_full()
                        .padding(12.0)
                        .child(super::language_picker(s, "first-run", k)),
                ],
                k,
            )
        }))
        .children(step(s, f, k))
        .scroll_bar(k);
    let right = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .gap(16.0)
        .child(content)
        .child(buttons);
    let card = row()
        .key("first-run")
        .role("dialog")
        .label(tr!("{} setup", crate::brand::NAME))
        .w_full()
        .max_w(940.0)
        .h_full()
        .max_h(680.0)
        .gap(48.0)
        .child(side(f, k))
        .child(right);
    col()
        .key("first-run-window")
        .w_full()
        .h_full()
        .center()
        .px(32.0)
        .py(32.0)
        .fill(k.c.bg_deep)
        .child(card)
}

/// The brand, then each step with its number, a tick once passed.
fn side(f: &FirstRun, k: &Kit) -> El {
    let marks = STEPS
        .iter()
        .enumerate()
        .fold(col().gap(10.0), |c, (at, (name, _))| {
            let on = at == f.step;
            let done = at < f.step;
            let (ground, ink) = match (on, done) {
                (true, _) => (k.c.bg_accent, super::atlas::t().on_accent),
                (false, true) => (k.c.success.bg, k.c.success.fg),
                (false, false) => (k.c.layer_02, k.c.text_muted),
            };
            let mark = match done {
                true => row()
                    .size(22.0, 22.0)
                    .center()
                    .radius(11.0)
                    .fill(ground)
                    .child(icon(&lucide::CHECK, 12.0).color(ink)),
                false => row()
                    .size(22.0, 22.0)
                    .center()
                    .radius(11.0)
                    .fill(ground)
                    .border(1.0, if on { ground } else { k.c.border_weak })
                    .child(
                        text((at + 1).to_string())
                            .font(k.ty.text_xsmall_medium)
                            .color(ink),
                    ),
            };
            c.child(
                row()
                    .key(format!("first-step-{at}"))
                    .role("tab")
                    .label(tr(name))
                    .a11y_selected(on)
                    .gap(10.0)
                    .center_y()
                    .child(mark)
                    .child(
                        text(tr(name))
                            .font(if on { k.ty.ui_medium } else { k.ty.ui })
                            .color(if on { k.c.text_strong } else { k.c.text_muted }),
                    )
                    .on_press(move |s: &mut App| act(s, Action::FirstRunStep { step: at })),
            )
        });
    col()
        .key("first-side")
        .w(200.0)
        .h_full()
        .gap(6.0)
        .child(icon(&icons::HUB, 48.0).color(super::brand()))
        .child(
            text(crate::brand::NAME)
                .font(TextStyle {
                    size: 24.0,
                    line_height: 30.0,
                    ..k.ty.body_medium
                })
                .color(super::brand())
                .mt(6.0),
        )
        .child(
            text(tr(crate::brand::TAGLINE))
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .wrap(),
        )
        .child(el().h(24.0))
        .child(marks)
}

fn step(s: &App, f: &FirstRun, k: &Kit) -> Vec<El> {
    match f.step {
        0 => found(s, f, k),
        1 => community(s, k),
        2 => sorting(s, k),
        3 => appearance(s, k),
        _ => vec![block(
            tr("After Start"),
            vec![
                line(
                    Mark::Note,
                    tr("Problems are counted above the load order, each with its fix"),
                    k,
                ),
                line(
                    Mark::Note,
                    tr("Sort shows every move, and why, before anything changes"),
                    k,
                ),
                line(
                    Mark::Note,
                    tr("Save writes ModsConfig.xml and copies the file as it was first"),
                    k,
                ),
                line(Mark::Note, tr("Change these options later in Settings."), k),
            ],
            k,
        )],
    }
}

/// A titled card of lines, hairlines between them.
fn block(title: &str, lines: Vec<El>, k: &Kit) -> El {
    let n = lines.len();
    let card = lines.into_iter().enumerate().fold(
        col()
            .w_full()
            .radius(8.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak),
        |c, (at, l)| {
            let c = c.child(l);
            match at + 1 < n {
                true => c.child(el().w_full().h(1.0).fill(k.c.border_weak)),
                false => c,
            }
        },
    );
    col()
        .w_full()
        .gap(6.0)
        .mt(20.0)
        .children((!title.is_empty()).then(|| {
            text(title.to_owned())
                .font(k.ty.small_medium)
                .color(k.c.text_muted)
                .ml(12.0)
        }))
        .child(card)
}

#[derive(Clone, Copy)]
enum Mark {
    Found,
    Missing,
    Note,
}

fn mark(m: Mark, k: &Kit) -> El {
    let glyph = match m {
        Mark::Found => icon(&lucide::CHECK, 14.0).color(k.c.success.fg),
        Mark::Missing => icon(&lucide::CIRCLE_ALERT, 14.0).color(k.c.danger.fg),
        Mark::Note => el().size(5.0, 5.0).radius(2.5).fill(k.c.icon_faint),
    };
    row().w(18.0).center().child(glyph)
}

fn line(m: Mark, says: &str, k: &Kit) -> El {
    row()
        .w_full()
        .min_h(38.0)
        .px(12.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .child(mark(m, k))
        .child(
            text(says.to_owned())
                .font(k.ty.ui)
                .color(match m {
                    Mark::Missing => k.c.danger.fg,
                    _ => k.c.text_base,
                })
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

fn found(s: &App, f: &FirstRun, k: &Kit) -> Vec<El> {
    let Some(found) = &f.found else {
        return vec![
            text(tr("Looking for RimWorld…"))
                .key("first-looking")
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .mt(20.0),
        ];
    };
    let folders = Folder::ALL
        .into_iter()
        .map(|folder| folder_line(s, found, folder, k))
        .collect();
    let mods = match &found.mods {
        Ok((active, inactive)) => line(
            Mark::Found,
            &tr!(
                "{} active mods, {} inactive, kept as they are",
                super::logs::thousands(*active),
                super::logs::thousands(*inactive)
            ),
            k,
        ),
        Err(why) => line(Mark::Missing, &tr!("Mods couldn't be read: {}", why), k),
    };
    let git = match &found.git {
        Some(version) => line(
            Mark::Found,
            &format!("Git, {}", tr!("version {}", version)),
            k,
        ),
        None => line(
            Mark::Note,
            tr("Git is not installed: a mod kept as a Git checkout cannot be checked or updated"),
            k,
        ),
    };
    let steamcmd = match found.steamcmd {
        true => line(Mark::Found, tr("SteamCMD installed"), k),
        false => line(
            Mark::Note,
            tr("SteamCMD unavailable. Downloads use Steam."),
            k,
        ),
    };
    let mut blocks = vec![
        block(tr("Game"), folders, k),
        block(tr("Current mod list"), vec![mods], k),
        block(tr("Programs"), vec![git, steamcmd], k),
    ];
    if s.rimsort_tags.source.is_some() {
        let importing = s.rimsort_tags.is_importing();
        let offer = row()
            .key("first-rimsort-tags")
            .role("group")
            .label(tr("RimSort tags found"))
            .w_full()
            .min_h(38.0)
            .px(12.0)
            .py(6.0)
            .gap(10.0)
            .center_y()
            .child(mark(Mark::Found, k))
            .child(
                text(tr("RimSort tags found"))
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                Button::new(if importing {
                    tr("Importing…")
                } else {
                    tr("Import tags from RimSort")
                })
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .disabled(importing)
                .on_press(|s: &mut App| act(s, Action::RimSortTagsImport))
                .build(k)
                .key("first-rimsort-tags-import")
                .label(tr("Import tags from RimSort"))
                .help(tr(
                    "Add RimSort's mod tags to your notes. Existing tags are kept.",
                )),
            );
        // Near the top, so it's visible without scrolling past the rest of what was found.
        blocks.insert(1, block(tr("RimSort"), vec![offer], k));
    }
    if f.is_looking() {
        blocks.insert(
            0,
            text(tr("Looking again…"))
                .key("first-looking")
                .font(k.ty.small)
                .color(k.c.text_accent)
                .mt(12.0),
        );
    }
    blocks
}

/// One of the game's folders: where it was found (or that it wasn't), and the way to choose it.
fn folder_line(s: &App, found: &Found, folder: Folder, k: &Kit) -> El {
    let at = found.folder(folder);
    let what = match (folder, &found.version) {
        (Folder::Game, Some(version)) => format!("RimWorld {version}"),
        _ => tr(folder.title()).to_string(),
    };
    let chosen = s.settings.prefs.folders.get(folder).is_some();
    let key = folder.key();
    let choose = Button::new(if at.is_some() {
        tr("Change…")
    } else {
        tr("Choose…")
    })
    .variant(if at.is_some() {
        ButtonVariant::GhostMuted
    } else {
        ButtonVariant::Neutral
    })
    .control_size(ControlSize::ExtraLarge)
    .on_press_tx(move |_: &mut App, tx: &mut Tx| {
        let options = FileDialogOptions {
            title: tr!("Choose the {} folder", tr(folder.title())),
            ..FileDialogOptions::new()
        };
        tx.open_folder(options, move |s: &mut App, picked, _: &mut Tx| {
            if let Ok(Some(path)) = picked {
                let path = Some(path.display().to_string());
                act(s, Action::FirstRunFolder { folder, path });
            }
        });
    })
    .build(k)
    .key(format!("first-folder-{key}"))
    .help(tr!("Choose the {} folder yourself", tr(folder.title())));
    let automatic = chosen.then(|| {
        Button::new(tr("Automatic"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::ExtraLarge)
            .on_press(move |s: &mut App| act(s, Action::FirstRunFolder { folder, path: None }))
            .build(k)
            .key(format!("first-folder-{key}-auto"))
            .help(tr("Go back to the folder found automatically"))
    });
    let (m, place, tone) = match at {
        Some(path) => (Mark::Found, path.display().to_string(), k.c.text_muted),
        None => (Mark::Missing, tr("Not found").to_string(), k.c.danger.fg),
    };
    row()
        .key(format!("first-found-{key}"))
        .role("group")
        .label(format!("{what}: {place}"))
        .w_full()
        .min_h(40.0)
        .px(12.0)
        .py(6.0)
        .gap(10.0)
        .center_y()
        .child(mark(m, k))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(text(what).font(k.ty.ui).color(k.c.text_base).truncate())
                .child(text(place).font(k.ty.mono).color(tone).truncate()),
        )
        .children(automatic)
        .child(choose)
}

fn community(s: &App, k: &Kit) -> Vec<El> {
    let off = &s.settings.prefs.databases_off;
    let game = s.mods.current_game();
    // Player answers need a server address and are the player's own choice, in Settings.
    let ticks = Database::ALL
        .into_iter()
        .filter(|db| *db != Database::Reports)
        .map(|db| {
            let what = match db {
                Database::Rules => tr("load-order rules players wrote, for Sort").to_string(),
                Database::WorksOn => {
                    tr!("mods known to work on RimWorld {} without listing it", game)
                }
                Database::Replacements => {
                    tr("newer mods that replace abandoned ones, in Issues").to_string()
                }
                Database::Names => tr("names of missing Workshop mods").to_string(),
                Database::Reports => String::new(),
            };
            let on = !off.contains(&db);
            row()
                .w_full()
                .min_h(38.0)
                .px(12.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .child(
                    Checkbox::new(on)
                        .label(tr(db.title()))
                        .on_toggle(move |s: &mut App| {
                            let on = s.settings.prefs.databases_off.contains(&db);
                            act(s, Action::DatabaseToggle { database: db, on })
                        })
                        .build(k)
                        .key(format!("first-db-{}", db.key())),
                )
                .child(
                    text(what)
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
        })
        .collect();
    let ask = row()
        .w_full()
        .min_h(38.0)
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .center_y()
        .child(
            Checkbox::new(s.settings.prefs.ask_after_games)
                .label(tr("Ask after games"))
                .on_toggle(|s: &mut App| {
                    // Turning it on shows the privacy note first.
                    match s.settings.prefs.ask_after_games {
                        true => act(s, Action::ReportsAsk { on: false }),
                        false => act(s, Action::ReportsNote),
                    }
                })
                .build(k)
                .key("first-ask-after-games"),
        )
        .child(
            text(tr("ask about mod compatibility after play"))
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    vec![
        // The step's own heading is already "Community data".
        block("", ticks, k),
        block(tr("Telling other players"), vec![ask], k),
        block(
            tr("Sources"),
            vec![
                line(
                    Mark::Note,
                    tr("RimSort's community rules and NoVersionWarning's list, from GitHub"),
                    k,
                ),
                line(Mark::Note, tr("Stored locally. Refresh in Settings."), k),
            ],
            k,
        ),
    ]
}

fn sorting(s: &App, k: &Kit) -> Vec<El> {
    let rules = !s.settings.prefs.databases_off.contains(&Database::Rules);
    let community = row()
        .w_full()
        .min_h(38.0)
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .center_y()
        .child(
            Checkbox::new(rules)
                .label(tr("Community rules"))
                .on_toggle(move |s: &mut App| {
                    let on = s.settings.prefs.databases_off.contains(&Database::Rules);
                    act(
                        s,
                        Action::DatabaseToggle {
                            database: Database::Rules,
                            on,
                        },
                    )
                })
                .build(k)
                .key("first-sort-community"),
        )
        .child(
            text(tr("for mods whose files don't say enough"))
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    vec![
        block(
            tr("Sort follows"),
            vec![
                line(
                    Mark::Note,
                    tr("Always apply mod rules and dependencies."),
                    k,
                ),
                line(Mark::Note, tr("Custom load order rules take priority."), k),
                community,
                row().w_full().px(12.0).py(6.0).child(
                    Checkbox::new(s.settings.prefs.patch_hints)
                        .label(tr("Use patch hints to suggest load order"))
                        .on_toggle(|s: &mut App| {
                            act(
                                s,
                                Action::PatchHints {
                                    on: !s.settings.prefs.patch_hints,
                                },
                            )
                        })
                        .build(k)
                        .key("first-sort-patch-hints"),
                ),
            ],
            k,
        ),
        block(
            tr("Either way"),
            vec![line(
                Mark::Note,
                tr("Sort shows every move and the rule behind it before anything changes"),
                k,
            )],
            k,
        ),
    ]
}

/// Use the actual column selection and labels, even before the first scan finishes.
fn workspace_preview(s: &App, k: &Kit) -> El {
    use crate::prefs::ModColumn::*;
    let mut sample = row()
        .key("first-workspace-preview")
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .scroll_x()
        .child(
            col()
                .grow(1.0)
                .min_w(138.0)
                .gap(4.0)
                .child(text(tr("Name")).font(k.ty.small).color(k.c.text_muted))
                .child(
                    row()
                        .center_y()
                        .gap(6.0)
                        .child(icon(&icons::HUB, 14.0).color(super::brand()))
                        .child(
                            text("Colony Tools")
                                .font(k.ty.ui_medium)
                                .color(k.c.text_strong),
                        )
                        .child(text("1.5").font(k.ty.small_medium).color(k.c.warning.fg)),
                ),
        );
    for column in s.settings.prefs.shown_columns() {
        let value = match column {
            Author => "Luna",
            Version => "2.1.0",
            Load => "42 ms",
            Dependencies => "3",
            Size => "6 MB",
            Tags => "UI",
            Updated | Downloaded | Activated => "2026-03-12",
        };
        sample = sample.child(
            col()
                .gap(4.0)
                .shrink_by(0.0)
                .child(
                    text(super::columns::short(column))
                        .font(k.ty.small)
                        .color(k.c.text_muted),
                )
                .child(text(value).font(k.ty.ui).color(k.c.text_base)),
        );
    }
    sample
}

fn appearance(s: &App, k: &Kit) -> Vec<El> {
    let prefs = &s.settings.prefs;
    let themes = s.settings.choices().into_iter().fold(
        row().key("first-themes").w_full().gap(8.0).flex_wrap(),
        |r, t| {
            r.child(super::settings::theme_card(
                &t,
                t.name == s.settings.theme().name,
                k,
            ))
        },
    );
    let percent = |v: &f32| format!("{}%", (v * 100.0).round());
    let sizes = SegmentedControl::new(
        &TEXT_SIZES.iter().map(percent).collect::<Vec<_>>(),
        TEXT_SIZES
            .iter()
            .position(|v| (v - prefs.text_scale).abs() < 0.03),
    )
    .label(tr("Text size"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::TextSize {
                scale: TEXT_SIZES[i],
            },
        )
    })
    .build(k)
    .key("first-text-size");
    let ui = SegmentedControl::new(
        &UI_SCALES.iter().map(percent).collect::<Vec<_>>(),
        UI_SCALES.iter().position(|v| *v == prefs.ui_scale),
    )
    .label(tr("Interface size"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::UiScale {
                scale: UI_SCALES[i],
            },
        )
    })
    .build(k)
    .key("first-ui-scale");
    let nav = SegmentedControl::new(
        &Nav::ALL.map(|n| tr(n.label()).to_owned()),
        Nav::ALL.iter().position(|n| *n == prefs.nav),
    )
    .label(tr("Screens"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::Navigation { nav: Nav::ALL[i] }))
    .build(k)
    .key("first-nav");
    let workspace = SegmentedControl::new(
        &[tr("Simple"), tr("Advanced")],
        Some(usize::from(!prefs.simple_workspace)),
    )
    .label(tr("Starting workspace"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::WorkspaceMode { simple: i == 0 }))
    .build(k)
    .key("first-workspace-mode");
    let pick = |what: &str, control: El| {
        row()
            .w_full()
            .min_h(44.0)
            .px(12.0)
            .py(6.0)
            .gap(16.0)
            .center_y()
            .flex_wrap()
            .child(
                text(what.to_owned())
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .w(150.0)
                    .wrap(),
            )
            .child(control)
    };
    vec![
        block(
            tr("Starting workspace"),
            vec![
                row().w_full().padding(12.0).child(workspace),
                workspace_preview(s, k),
                col().w_full().px(12.0).py(8.0).child(
                    text(super::settings::workspace_hint())
                        .key("first-workspace-hint")
                        .w_full()
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
            ],
            k,
        ),
        block(
            tr("Theme"),
            vec![row().w_full().padding(12.0).child(themes)],
            k,
        ),
        block(
            tr("Layout style"),
            vec![
                row()
                    .w_full()
                    .padding(12.0)
                    .child(super::settings::layout_picker(s, "first-layouts", k)),
            ],
            k,
        ),
        block(
            tr("Size and screens"),
            vec![
                pick(tr("Text size"), sizes),
                pick(tr("Interface size"), ui),
                pick(tr("Screens"), nav),
                pick(
                    tr("Mod rows"),
                    super::settings::mod_rows(s, "first-mod-rows", k),
                ),
                pick(
                    tr("Workshop pages"),
                    super::settings::workshop_destination(s, "first-workshop-destination", k),
                ),
            ],
            k,
        ),
    ]
}
