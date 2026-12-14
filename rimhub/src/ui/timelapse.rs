//! The Timelapse screen: Progress Renderer (get it, turn it on), then, in later steps, its setup
//! and the colonies it has made pictures of. One card per job, one next action per state.

use rune::{El, FileDialogOptions, ScrollSpec, Tx, col, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    ScrollBar,
};

use super::atlas;
use super::cards::card;
use super::{act, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::timelapse::detect::{self, Fit, Found, Pr};
use crate::timelapse::frames::{Colony, GameDate};
use crate::timelapse::setup::{self, Basis, Format, HEIGHTS, INTERVALS, Preset, Setup};
use crate::timelapse::{self, Read};
use crate::{tr, tr_n};

/// The column's widest: a readable measure aligned with the other tools.
const COLUMN: f32 = 900.0;

pub(super) fn note(key: &str, says: String, k: &Kit) -> El {
    text(says)
        .key(key.to_owned())
        .font(k.ty.ui)
        .color(k.c.text_muted)
        .wrap()
}

pub fn body(s: &App, k: &Kit) -> El {
    if s.timelapse.editor.is_some() {
        return super::timelapse_editor::body(s, k);
    }
    let pr = detect::pr(s);
    // Keep projects and their source colonies together. Wrap setup underneath on laptops.
    let has_projects = !s.timelapse.projects.is_empty() || s.timelapse.removed.is_some();
    let has_colonies = pr.found().is_some()
        || s.timelapse
            .found
            .as_ref()
            .is_some_and(|f| !f.colonies.is_empty());
    let column = row()
        .key("timelapse-column")
        .w_full()
        .gap(16.0)
        .flex_wrap()
        .items_start()
        .children((has_projects || has_colonies).then(|| {
            col()
                .key("timelapse-library")
                .w(480.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .max_w(COLUMN)
                .gap(12.0)
                .children(has_projects.then(|| projects_card(s, k)))
                .children(has_colonies.then(|| colonies_card(s, k)))
        }))
        .child(
            col()
                .key("timelapse-capture")
                .w(620.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .max_w(COLUMN)
                .gap(12.0)
                .child(pr_card(&pr, s, k))
                .children(pr.found().map(|found| setup_card(&pr, found, s, k)))
                .child(mention(k)),
        );
    // The title stays put; the cards scroll under it, with the gutter the title has.
    let pad = atlas::gutter(s);
    col()
        .key("timelapse-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(atlas::header(
            s,
            "timelapse",
            tr("Timelapse"),
            Some(tr("Videos made from the pictures Progress Renderer takes").into()),
            Vec::new(),
        ))
        .child(
            col()
                .key("timelapse")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_start()
                .px(pad)
                .pb(16.0)
                .scroll(ScrollSpec::default())
                .child(column)
                .scroll_bar(k),
        )
}

fn pr_card(pr: &Pr, s: &App, k: &Kit) -> El {
    let (variant, state) = match pr {
        Pr::Missing | Pr::Original { .. } => (BadgeVariant::Warning, tr("Not installed")),
        Pr::Off(_) => (BadgeVariant::Warning, tr("Off")),
        Pr::On(_) => (BadgeVariant::Success, tr("On")),
    };
    let badge = Badge::new(state)
        .variant(variant)
        .build(k)
        .key("timelapse-pr-state");
    let body = match pr {
        Pr::Missing => get(
            tr("Progress Renderer takes a picture of your colony as you play. RimHub turns the pictures into a video afterwards, with the game closed.").into(),
            None,
            k,
        ),
        Pr::Original { name, .. } => get(
            tr!(
                "{} is installed, but it's outdated. The current Progress Renderer works on newer versions of the game.",
                name
            ),
            None,
            k,
        ),
        Pr::Off(found) => off(found, k),
        Pr::On(found) => on(found, s, k),
    };
    card(
        "timelapse-pr",
        tr("Progress Renderer"),
        Some(badge),
        body,
        k,
    )
}

/// Not there: what it does, and the one button.
fn get(says: String, extra: Option<El>, k: &Kit) -> El {
    col()
        .gap(10.0)
        .child(note("timelapse-pr-says", says, k))
        .children(extra)
        .child(
            row().child(
                Button::new(tr("Get Progress Renderer"))
                    .icon(&lucide::DOWNLOAD)
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Large)
                    .on_press(|s: &mut App| act(s, Action::TimelapseGet))
                    .build(k)
                    .key("timelapse-get-pr")
                    .help(tr(
                        "Queues it on Downloads, with Harmony, which it needs. Press Download there.",
                    )),
            ),
        )
        .child(note(
            "timelapse-pr-needs",
            tr("It needs Harmony, which is queued with it.").into(),
            k,
        ))
}

/// Installed, not in the load order.
fn off(found: &Found, k: &Kit) -> El {
    let uid = found.uid;
    col()
        .gap(10.0)
        .child(note(
            "timelapse-pr-says",
            tr!(
                "{} is installed but isn't in your load order. Turn it on in the Active list, then save, and it will take pictures as you play.",
                found.name
            ),
            k,
        ))
        .child(
            row().child(
                Button::new(tr("Show it"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::Select {
                                name: format!("#{uid}"),
                            },
                        )
                    })
                    .build(k)
                    .key("timelapse-show-pr")
                    .help(tr("Select it in the mod lists")),
            ),
        )
}

/// On: where it stands for this game version.
fn on(found: &Found, s: &App, k: &Kit) -> El {
    let fit = match &found.fit {
        Fit::Lists(v) => tr!("Lists RimWorld {}", v),
        Fit::Older(v) => tr!(
            "Lists RimWorld {} at most; the game is {}",
            v,
            s.mods.current_game()
        ),
        Fit::Unknown => tr("Doesn't list a RimWorld version").into(),
    };
    col().gap(6.0).child(note(
        "timelapse-pr-says",
        format!("{} · {}", found.name, fit),
        k,
    ))
}

/// The one line about Timelapse 2026.
fn mention(k: &Kit) -> El {
    let url = format!(
        "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
        detect::TIMELAPSE_2026_ID
    );
    row().child(
        Button::new(tr("Build a timelapse in-game with Timelapse 2026"))
            .icon(&lucide::EXTERNAL)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::OpenLink { url: url.clone() }))
            .build(k)
            .key("timelapse-mention-2026")
            .help(tr("Opens its Workshop page")),
    )
}

fn size(bytes: u64) -> String {
    crate::textures::bytes_said(bytes)
}

/// The next lower and higher entry of `list` (ascending) around `now`.
fn around<T: PartialOrd + Copy>(list: &[T], now: T) -> (Option<T>, Option<T>) {
    (
        list.iter().rev().copied().find(|v| *v < now),
        list.iter().copied().find(|v| *v > now),
    )
}

/// One setting of the setup: its name, its value, and a button each way.
fn field(
    key: &'static str,
    label: String,
    shown: String,
    (lower, higher): (Option<String>, Option<String>),
    k: &Kit,
) -> El {
    let step =
        |glyph: &'static rune::Icon, name: String, to: Option<String>, tail: &'static str| {
            let disabled = to.is_none();
            IconButton::new(glyph)
                .variant(IconButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .label(name)
                .disabled(disabled)
                .on_press(move |s: &mut App| {
                    if let Some(value) = &to {
                        act(
                            s,
                            Action::TimelapseField {
                                key: key.replace('-', "_"),
                                value: value.clone(),
                            },
                        )
                    }
                })
                .build(k)
                .key(format!("timelapse-field-{key}-{tail}"))
        };
    row()
        .key(format!("timelapse-field-{key}"))
        .role("group")
        .label(label.clone())
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(label.clone())
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .w(150.0),
        )
        .child(step(&lucide::MINUS, tr!("Lower {}", label), lower, "less"))
        .child(
            text(shown)
                .key(format!("timelapse-field-{key}-value"))
                .font(k.ty.small_medium)
                .color(k.c.text_strong)
                .min_w(72.0)
                .align(rune::Align::Center),
        )
        .child(step(&lucide::PLUS, tr!("Raise {}", label), higher, "more"))
}

fn presets(setup: &Setup, k: &Kit) -> El {
    let pill = |preset: Preset| {
        let on = setup.preset == preset;
        let says = tr(preset.label()).to_string();
        let pill = row()
            .key(format!("timelapse-preset-{}", preset.key()))
            .role("radio")
            .label(says.clone())
            .a11y_selected(on)
            .focusable(true)
            .h(26.0)
            .px(12.0)
            .center()
            .radius(13.0)
            .child(
                text(says)
                    .font(if on { k.ty.small_medium } else { k.ty.small })
                    .color(if on { k.c.text_strong } else { k.c.text_muted }),
            );
        let pill = match preset {
            // Custom is what editing a field makes; it isn't picked.
            Preset::Custom => pill,
            _ => pill.on_press(move |s: &mut App| act(s, Action::TimelapsePreset { preset })),
        };
        match on {
            true => pill.fill(k.c.layer_02).border(1.0, k.c.border_base),
            false => pill.border(1.0, k.c.border_weak).hover(k.c.hover),
        }
    };
    let shown: Vec<Preset> = Preset::ALL
        .into_iter()
        .chain((setup.preset == Preset::Custom).then_some(Preset::Custom))
        .collect();
    shown.into_iter().fold(
        row()
            .key("timelapse-presets")
            .role("radiogroup")
            .label(tr("Capture preset"))
            .w_full()
            .gap(6.0)
            .flex_wrap(),
        |r, preset| r.child(pill(preset)),
    )
}

/// Steps of `step` either way from `now`, kept inside `least..=most`.
fn number(now: u8, step: i32, least: i32, most: i32) -> (Option<String>, Option<String>) {
    let now = i32::from(now);
    let to = |v: i32| (v != now).then(|| v.to_string());
    (to((now - step).max(least)), to((now + step).min(most)))
}

fn setup_card(pr: &Pr, found: &Found, s: &App, k: &Kit) -> El {
    let setup = timelapse::current_setup(s);
    let read = timelapse::read_of(s, pr);
    let file_ok = matches!(
        read,
        Some(Read::Absent) | Some(Read::Found { current: Ok(_), .. })
    );
    let intervals: Vec<u32> = INTERVALS.iter().rev().copied().collect();
    let hours = setup.hours();
    let heights = HEIGHTS.to_vec();
    let as_text =
        |(a, b): (Option<u32>, Option<u32>)| (a.map(|v| v.to_string()), b.map(|v| v.to_string()));
    let (format_less, format_more) = match setup.format {
        Format::Jpg => (None, Some("png".to_owned())),
        Format::Png => (Some("jpg".to_owned()), None),
    };
    let fields = col()
        .key("timelapse-fields")
        .w_full()
        .gap(8.0)
        .child(field(
            "interval",
            tr("Picture every").into(),
            setup::interval_said(hours),
            as_text(around(&intervals, hours)),
            k,
        ))
        .child(field(
            "time-of-day",
            tr("At the hour").into(),
            format!("{:02}h", setup.time_of_day),
            number(setup.time_of_day, 1, 0, 23),
            k,
        ))
        .child(field(
            "format",
            tr("Format").into(),
            setup.format.label().into(),
            (format_less, format_more),
            k,
        ))
        .child(field(
            "quality",
            tr("JPG quality").into(),
            setup.quality.to_string(),
            number(setup.quality, 5, 1, 100),
            k,
        ))
        .child(field(
            "height",
            tr("Picture height").into(),
            format!("{} px", setup.height),
            as_text(around(&heights, setup.height)),
            k,
        ))
        .child(field(
            "smooth",
            tr("Smoothing").into(),
            setup.smooth.to_string(),
            number(setup.smooth, 5, 0, 30),
            k,
        ));

    let choose = Button::new(tr("Choose folder…"))
        .icon(&lucide::FOLDER)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .on_press_tx(|_: &mut App, tx: &mut Tx| {
            let options = FileDialogOptions {
                title: tr("Choose the folder for pictures").into(),
                ..FileDialogOptions::new()
            };
            tx.open_folder(options, |s: &mut App, picked, _: &mut Tx| {
                if let Ok(Some(path)) = picked {
                    act(
                        s,
                        Action::TimelapseFramesFolder {
                            path: path.display().to_string(),
                        },
                    );
                }
            });
        })
        .build(k)
        .key("timelapse-choose-folder")
        .help(tr("Pick another folder for new pictures"));
    let folder = row()
        .key("timelapse-frames-folder")
        .pt(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_weak)
        .role("group")
        .label(tr("Output folder"))
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(tr("Output folder"))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong),
                )
                .child(
                    // The path opens the folder, as a link would.
                    row()
                        .key("timelapse-frames-path")
                        .role("link")
                        .label(tr("Open this folder"))
                        .focusable(true)
                        .min_w(0.0)
                        .child(
                            text(setup.folder.display().to_string())
                                .font(k.ty.small)
                                .color(k.c.text_accent)
                                .truncate(),
                        )
                        .on_press(|s: &mut App| act(s, Action::TimelapseOpenFramesFolder))
                        .help(tr("Open this folder")),
                ),
        )
        .child(choose);

    // What it costs: the preset's guess, and what the file's own settings would make.
    let (basis, from_frames) = timelapse::estimate_basis(s, &setup);
    let estimate = setup::estimate(&setup, basis);
    let mut costs = col()
        .key("timelapse-estimate")
        .w_full()
        .padding(12.0)
        .gap(5.0)
        .radius(6.0)
        .fill(k.c.layer_01)
        .child(
            text(tr("Estimated storage"))
                .font(k.ty.ui_medium)
                .color(k.c.text_strong),
        )
        .child(note(
            "timelapse-estimate-year",
            tr!(
                "{} frames/year  ·  {} per frame  ·  {} per year  ·  {} over 10 years",
                estimate.frames_per_year,
                size(estimate.per_frame),
                size(estimate.per_year),
                size(estimate.ten_years)
            ),
            k,
        ));
    if from_frames {
        costs = costs.child(note(
            "timelapse-estimate-basis",
            tr("Based on recent screenshots").into(),
            k,
        ));
    }
    if let Some(Read::Found {
        current: Ok(current),
        ..
    }) = read
    {
        let now = setup::estimate(&current.as_setup(), Basis::Aspect(1.0));
        costs = costs.child(note(
            "timelapse-estimate-now",
            tr!("Current settings: {} per in-game year", size(now.per_year)),
            k,
        ));
    }

    let problem = match read {
        None if !matches!(
            s.mod_settings.source,
            crate::mod_settings::Source::Folder(_)
        ) =>
        {
            Some(tr("Made-up settings have no folder: start with --installed").to_string())
        }
        None => Some(tr("Reading its settings…").to_string()),
        Some(Read::Failed(why)) => Some(why.clone()),
        Some(Read::Found {
            current: Err(why), ..
        }) => Some(why.clone()),
        _ => None,
    };
    let running = s.live.running;
    let apply = Button::new(tr("Apply"))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Large)
        .disabled(!file_ok || running)
        .on_press(|s: &mut App| act(s, Action::TimelapseApply))
        .build(k)
        .key("timelapse-apply")
        .help(if running {
            tr("Close RimWorld first: it writes mod settings when it quits")
        } else {
            tr("Write these settings into Progress Renderer's file; History can take it back")
        });
    let take_back = timelapse::takeable(s).map(|id| {
        Button::new(tr("Take back"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::HistoryTakeBack { id }))
            .build(k)
            .key("timelapse-take-back")
            .help(tr("Put its settings file back as it was"))
    });
    let edit_all = matches!(read, Some(Read::Found { .. })).then(|| {
        let file = found.settings_file();
        Button::new(tr("Edit every setting"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::ModSettingsShow { file: file.clone() }))
            .build(k)
            .key("timelapse-edit-all")
            .help(tr("Open its settings file in the mod settings editor"))
    });

    let body = col()
        .key("timelapse-setup")
        .w_full()
        .gap(10.0)
        .child(presets(&setup, k))
        .child(
            text(setup.summary())
                .key("timelapse-summary")
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .wrap(),
        )
        .child(fields)
        .child(folder)
        .child(note(
            "timelapse-folder-note",
            tr("Existing screenshots stay in their original folder.").into(),
            k,
        ))
        .child(costs)
        .children(problem.map(|why| {
            text(why)
                .key("timelapse-problem")
                .role("status")
                .font(k.ty.small)
                .color(k.c.warning.fg)
                .wrap()
        }))
        .child(note(
            "timelapse-in-game",
            tr("Progress Renderer must be enabled in RimWorld. Set JPG quality to Manual.").into(),
            k,
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .child(apply)
                .children(take_back),
        );
    // What the pictures are taken with. The video's own settings (size, speed, text) are in the
    // editor, under Output.
    card(
        "timelapse-setup-card",
        tr("Capture settings"),
        edit_all,
        body,
        k,
    )
}

/// "5500–5506", or "5500" for one year.
fn years(first: Option<GameDate>, last: Option<GameDate>) -> Option<String> {
    let (first, last) = (first?, last?);
    Some(match first.year == last.year {
        true => first.year.to_string(),
        false => format!("{}–{}", first.year, last.year),
    })
}

/// One colony: what it is, how many pictures, how big; and what was left out and why.
fn colony_row(c: &Colony, keep: bool, k: &Kit) -> El {
    let frames = c.shown(keep).count();
    let mut says = vec![c.title()];
    says.extend(c.tile.as_ref().map(|t| tr!("tile {}", t)));
    says.extend(years(c.first(keep), c.last(keep)));
    says.push(tr_n!(frames, "{} frame", "{} frames"));
    says.push(crate::textures::bytes_said(c.bytes(keep)));
    let mut notes = col()
        .key(format!("timelapse-colony-{}-notes", c.id))
        .gap(2.0);
    if c.older > 0 {
        notes = notes.child(note(
            &format!("timelapse-colony-{}-older", c.id),
            tr!("Older re-renders ignored: {}", c.older),
            k,
        ));
    }
    if c.reloaded() > 0 {
        notes = notes.child(note(
            &format!("timelapse-colony-{}-reloaded", c.id),
            tr!("From a run you reloaded: {}", c.reloaded()),
            k,
        ));
    }
    if c.undated > 0 {
        notes = notes.child(note(
            &format!("timelapse-colony-{}-undated", c.id),
            tr!("Frames without a game date: {}", c.undated),
            k,
        ));
    }
    if c.over_cap > 0 {
        notes = notes.child(note(
            &format!("timelapse-colony-{}-over", c.id),
            tr!("Frames past the limit, not listed: {}", c.over_cap),
            k,
        ));
    }
    let name = says.join(" · ");
    col()
        .key(format!("timelapse-colony-{}", c.id))
        .role("group")
        .label(name.clone())
        .w_full()
        .gap(2.0)
        .py(4.0)
        .child(text(name).font(k.ty.ui_medium).color(k.c.text_base).wrap())
        .child(notes)
}

pub(super) fn toggle(key: &'static str, label: String, on: bool, to: Action, k: &Kit) -> El {
    super::leading_switch(key, on, &label, k, move |s| act(s, to.clone()))
}

fn colonies_card(s: &App, k: &Kit) -> El {
    let t = &s.timelapse;
    let keep = t.keep_reloaded;
    let mut body = col().key("timelapse-colonies").w_full().gap(6.0);
    match &t.found {
        None => {
            body = body.child(note(
                "timelapse-looking",
                tr("Looking for pictures…").into(),
                k,
            ))
        }
        Some(found) if found.colonies.is_empty() => {
            body = body
                .child(note(
                    "timelapse-no-pictures",
                    tr("No pictures yet. Play a few in-game days.").into(),
                    k,
                ))
                .child(note(
                    "timelapse-no-pictures-game",
                    tr("Progress Renderer must be enabled in RimWorld. Set JPG quality to Manual.")
                        .into(),
                    k,
                ));
        }
        Some(found) => {
            for colony in &found.colonies {
                let id = colony.id.clone();
                body = body.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(colony_row(colony, keep, k).grow(1.0))
                        .child(
                            Button::new(tr("New timelapse"))
                                .control_size(ControlSize::Large)
                                .disabled(colony.shown(keep).next().is_none())
                                .on_press(move |s: &mut App| {
                                    act(s, Action::TimelapseNew { colony: id.clone() })
                                })
                                .build(k)
                                .key(format!("timelapse-colony-{}-new", colony.id)),
                        ),
                );
            }
            if found.dropped > 0 {
                body = body.child(note(
                    "timelapse-dropped",
                    tr!("Colonies past the limit, not listed: {}", found.dropped),
                    k,
                ));
            }
        }
    }
    let reloaded: usize = t
        .found
        .as_ref()
        .map_or(0, |f| f.colonies.iter().map(Colony::reloaded).sum());
    let mut switches = row().w_full().gap(6.0).flex_wrap();
    if reloaded > 0 {
        switches = switches.child(toggle(
            "timelapse-keep-reloaded",
            tr!("Use the {} pictures of a reloaded run", reloaded),
            keep,
            Action::TimelapseKeepReloaded { on: !keep },
            k,
        ));
    }
    switches = switches.child(toggle(
        "timelapse-include-manual",
        tr("Include the manually folders").into(),
        t.include_manual,
        Action::TimelapseIncludeManual {
            on: !t.include_manual,
        },
        k,
    ));
    body = body.child(switches);
    let end = t.is_scanning().then(|| {
        text(tr("Looking…"))
            .key("timelapse-scanning")
            .font(k.ty.small)
            .color(k.c.text_faint)
    });
    card("timelapse-colonies-card", tr("Colonies"), end, body, k)
}

/// The player's projects: open one, copy it, or delete it (its pictures stay).
fn projects_card(s: &App, k: &Kit) -> El {
    let mut body = col().key("timelapse-projects").w_full().gap(6.0);
    for p in &s.timelapse.projects {
        let colony = s
            .timelapse
            .found
            .as_ref()
            .and_then(|f| f.colonies.iter().find(|c| c.id == p.colony))
            .map_or_else(|| tr("Pictures not found").to_owned(), Colony::title);
        let button = |key: &'static str, label: String, to: Action, variant: ButtonVariant| {
            Button::new(label)
                .variant(variant)
                .control_size(ControlSize::Large)
                .on_press(move |s: &mut App| act(s, to.clone()))
                .build(k)
                .key(format!("timelapse-project-{}-{key}", p.id))
        };
        let op = |op: &str| Action::TimelapseProject {
            op: op.into(),
            project: p.id.clone(),
            name: None,
        };
        body = body.child(
            row()
                .key(format!("timelapse-project-{}", p.id))
                .role("group")
                .label(p.name.clone())
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .py(2.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(160.0)
                        .child(
                            text(p.name.clone())
                                .font(k.ty.ui_medium)
                                .color(k.c.text_base)
                                .wrap(),
                        )
                        .child(note(
                            &format!("timelapse-project-{}-colony", p.id),
                            colony,
                            k,
                        )),
                )
                .child(button(
                    "open",
                    tr("Open").into(),
                    Action::TimelapseOpen {
                        project: p.id.clone(),
                    },
                    ButtonVariant::Neutral,
                ))
                .child(button(
                    "rename",
                    tr("Rename").into(),
                    op("edit-name"),
                    ButtonVariant::Neutral,
                ))
                .child(button(
                    "duplicate",
                    tr("Copy").into(),
                    op("duplicate"),
                    ButtonVariant::Neutral,
                ))
                .child(button(
                    "delete",
                    tr("Delete").into(),
                    op("delete"),
                    ButtonVariant::Neutral,
                )),
        );
    }
    if let Some(gone) = &s.timelapse.removed {
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(note(
                    "timelapse-project-deleted",
                    tr!("Deleted {}. The pictures are untouched.", gone.name),
                    k,
                ))
                .child(
                    Button::new(tr("Undo"))
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| {
                            act(
                                s,
                                Action::TimelapseProject {
                                    op: "restore".into(),
                                    project: String::new(),
                                    name: None,
                                },
                            )
                        })
                        .build(k)
                        .key("timelapse-project-restore"),
                ),
        );
    }
    card("timelapse-projects-card", tr("Timelapses"), None, body, k)
}
