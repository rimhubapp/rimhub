//! The Stats screen, the Atlas "Colony history" view (`design/Atlas.md`, view 4): totals across the
//! worlds the saves make up, the worlds (newest save of each is the truth), the selected world's
//! facts, its play time per save where the saves record it, and its saves; then the mods the saves
//! used most and the installed ones no save has used. Read-only: the one thing it changes is what
//! counts, kept in `stats.json`, and "Show in list" takes you to a mod on the Mods screen.
//!
//! What a save doesn't record is shown as unknown, never as zero, and a trend is drawn only from
//! saves that record a play time (two or more).
//!
//! The logic is in `crate::stats`; this only builds actions. Worlds are a short list, so it is a
//! plain column inside one scroll rather than a virtual list.

use crate::language::tr;
use crate::{tr, tr_n};
use rune::{El, ScrollSpec, col, el, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    ScrollBar,
};

use super::atlas;
use super::{act, lucide};
use crate::app::{Action, App};
use crate::stats::{
    Entry, LISTED, Totals, World, colony_of, date_said, days_survived, hours_said, mod_changes,
    read::Facts, saves_view, spaced,
};

/// A world's row.
const ROW: f32 = 64.0;
/// A line in the mods cards and the detail's facts.
const LINE: f32 = 28.0;

fn when(modified: u64) -> String {
    match modified {
        0 => tr("Unknown date").into(),
        at => crate::launches::relative(at, crate::launches::now()),
    }
}

fn size(bytes: u64) -> String {
    crate::textures::bytes_said(bytes)
}

/// The panel header's count, when Stats shares a screen with other panels.
pub fn count(s: &App) -> Option<String> {
    s.stats.read.as_ref()?;
    let n = s.stats.totals(&s.mods).counted;
    Some(tr_n!(n, "{} world", "{} worlds"))
}

pub fn body(s: &App, k: &Kit) -> El {
    let Some(read) = &s.stats.read else {
        return match s.stats.is_reading() {
            true => reading(s, k),
            false => col()
                .key("stats")
                .w_full()
                .h_full()
                .min_h(0.0)
                .child(atlas::empty(
                    "stats-empty",
                    &lucide::BAR_CHART,
                    tr("Saves not read yet"),
                    "",
                    Some(read_button(s, k, "stats-empty-read")),
                )),
        };
    };
    let t = s.stats.totals(&s.mods);
    if read.entries.is_empty() {
        return col()
            .key("stats")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(atlas::empty(
                "stats-empty",
                &lucide::BAR_CHART,
                tr("No saves yet"),
                tr("No saves found in RimWorld's Saves folder."),
                Some(read_button(s, k, "stats-empty-read")),
            ));
    }
    if t.worlds.is_empty() {
        // Every save is a file that can't be read.
        return col()
            .key("stats")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(atlas::empty(
                "stats-empty",
                &lucide::BAR_CHART,
                tr("None of the saves could be read"),
                tr("Saves may be damaged or from a different game version."),
                Some(read_button(s, k, "stats-empty-read")),
            ));
    }
    if t.counted == 0 && !s.stats.show_excluded {
        return col()
            .key("stats")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(header(s, &t, k))
            .child(atlas::empty(
                "stats-empty",
                &lucide::BAR_CHART,
                tr("All worlds and saves are excluded"),
                tr("Show excluded worlds and saves to include them again."),
                Some(
                    Button::new(tr("Show excluded"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| act(s, Action::StatsShowExcluded { show: true }))
                        .build(k)
                        .key("stats-empty-show"),
                ),
            ));
    }
    col()
        .key("stats")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(header(s, &t, k))
        .child(
            col()
                .key("stats-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        .padding(16.0)
                        .gap(24.0)
                        .child(cards(s, &t, k))
                        .child(
                            row()
                                .w_full()
                                .gap(24.0)
                                .flex_wrap()
                                .child(worlds(s, &t, k))
                                .children(detail(s, &t, k)),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(24.0)
                                .flex_wrap()
                                .child(top_mods(&t, k))
                                .child(unused_mods(s, &t, k)),
                        ),
                )
                .scroll_bar(k),
        )
}

fn reading(s: &App, k: &Kit) -> El {
    let said = match s.stats.progress() {
        Some((done, total)) if total > 0 => tr!("Reading the saves… {} of {}", done, total),
        _ => tr("Reading the saves…").to_owned(),
    };
    atlas::empty(
        "stats-reading",
        &lucide::BAR_CHART,
        said,
        "",
        Some(stop_button(k)),
    )
}

fn stop_button(k: &Kit) -> El {
    Button::new(tr("Stop"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .on_press(|s: &mut App| act(s, Action::StatsStop))
        .build(k)
        .key("stats-stop")
        .help(tr("Stop reading after the current save"))
}

fn read_button(s: &App, k: &Kit, key: &'static str) -> El {
    Button::new(tr("Read the saves"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(s.stats.is_reading())
        .on_press(|s: &mut App| act(s, Action::StatsRead))
        .build(k)
        .key(key)
}

/// The page's title, then its totals and controls at the end of the same row.
fn header(s: &App, t: &Totals, k: &Kit) -> El {
    let reading = s.stats.is_reading().then(|| {
        let said = match s.stats.progress() {
            Some((done, total)) if total > 0 => tr!("Reading {} of {}", done, total),
            _ => tr("Reading…").to_owned(),
        };
        row()
            .gap(8.0)
            .center_y()
            .child(
                text(said)
                    .key("stats-reading")
                    .font(k.ty.small_medium)
                    .color(atlas::t().accent_ink),
            )
            .child(stop_button(k))
    });
    let left_out = t.excluded_worlds + t.excluded_saves;
    let mut summary = tr_n!(t.counted, "{} world", "{} worlds");
    summary += &format!(
        " · {}",
        tr_n!(s.stats.entries().len(), "{} save", "{} saves")
    );
    if t.excluded_saves > 0 || t.excluded_worlds > 0 {
        summary += &tr!(" · {} left out", left_out);
    }
    let mut actions = vec![
        text(summary)
            .key("stats-summary")
            .font(k.ty.small_medium)
            .color(atlas::t().sub)
            .min_w(0.0)
            .truncate(),
    ];
    actions.extend(reading);
    actions.push(super::leading_switch(
        "stats-show-excluded",
        s.stats.show_excluded,
        tr("Show excluded"),
        k,
        |s| {
            let show = !s.stats.show_excluded;
            act(s, Action::StatsShowExcluded { show })
        },
    ));
    actions.push(
        IconButton::new(&lucide::REFRESH)
            .variant(IconButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .label(tr("Read again"))
            .disabled(s.stats.is_reading())
            .on_press(|s: &mut App| act(s, Action::StatsRead))
            .build(k)
            .key("stats-read")
            .help(tr("Read saves again")),
    );
    atlas::header(s, "stats", tr("Colony history"), None, actions)
}

/// A big number with what it counts under it: a tile on a raised surface.
fn card(key: &'static str, value: String, label: String, note: String, k: &Kit) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(180.0)
        .padding(16.0)
        .gap(4.0)
        .radius(12.0)
        .fill(atlas::t().raised)
        .child(text(label).font(k.ty.small_medium).color(atlas::t().sub))
        .child(
            text(value)
                .font(atlas::display_style())
                .color(atlas::t().ink)
                .min_w(0.0)
                .truncate(),
        )
        .child(text(note).font(k.ty.small).color(atlas::t().faint).wrap())
}

/// The play time of the worlds that count, and what it stands on. Worlds whose saves record no
/// play time are counted as unknown: the total is unknown when none do.
fn playtime(s: &App, t: &Totals) -> (String, String) {
    let counted: Vec<&World> = t.worlds.iter().filter(|w| w.counted()).collect();
    let unrecorded = counted
        .iter()
        .filter(|w| play_seconds(s, w).is_none())
        .count();
    let value = if !counted.is_empty() && unrecorded == counted.len() {
        tr("Unknown").to_owned()
    } else {
        hours_said(t.hours)
    };
    let note = if counted.is_empty() {
        tr("No world counts yet").to_owned()
    } else if unrecorded == 0 {
        tr("Newest save of each world").to_owned()
    } else {
        tr_n!(
            unrecorded,
            "{} world has no recorded play time",
            "{} worlds have no recorded play time"
        )
    };
    (value, note)
}

/// A world's newest save's recorded play time, in seconds, when it records one.
fn play_seconds(s: &App, w: &World) -> Option<f64> {
    let entry = s.stats.entries().get(w.newest.unwrap_or(w.shown))?;
    entry.facts.as_ref().ok()?.play_seconds
}

fn cards(s: &App, t: &Totals, k: &Kit) -> El {
    let n = s.stats.entries().len();
    let counted_saves = t
        .worlds
        .iter()
        .filter(|w| w.counted())
        .map(|w| w.saves.len())
        .sum::<usize>();
    let (hours, hours_note) = playtime(s, t);
    row()
        .key("stats-cards")
        .w_full()
        .gap(12.0)
        .flex_wrap()
        .child(card(
            "stats-hours",
            hours,
            tr("Time played").to_owned(),
            hours_note,
            k,
        ))
        .child(card(
            "stats-worlds-count",
            t.counted.to_string(),
            tr("Worlds").to_owned(),
            tr!(
                "{} of {} readable saves across worlds",
                counted_saves,
                n - t.unreadable.len()
            ),
            k,
        ))
        .child(card(
            "stats-unused-count",
            super::logs::thousands(t.unused.len()),
            tr("Unused installed mods").to_owned(),
            match t.unreadable.len() {
                0 => tr("All included saves were read").to_owned(),
                bad => tr_n!(bad, "{} save couldn't be read", "{} saves couldn't be read"),
            },
            k,
        ))
}

/// A section's heading (21/28) with what it's about under it.
fn section(key: &str, title: String, note: Option<String>, _k: &Kit) -> El {
    col()
        .key(format!("{key}-section"))
        .w_full()
        .gap(2.0)
        .pb(8.0)
        .child(atlas::heading(&format!("{key}-heading"), title))
        .children(note.map(atlas::meta))
}

/// A column of the page: open, not boxed; it scrolls with the page.
fn panel(key: &'static str, k: &Kit) -> El {
    let _ = k;
    col().key(key).grow(1.0).min_w(300.0).gap(4.0)
}

fn worlds(s: &App, t: &Totals, k: &Kit) -> El {
    let shown: Vec<(usize, &World)> = t
        .worlds
        .iter()
        .enumerate()
        .filter(|(_, w)| w.counted() || s.stats.show_excluded)
        .collect();
    let mut list = col()
        .key("stats-list")
        .role("listbox")
        .label(tr("Worlds"))
        .w_full();
    for (at, w) in &shown {
        list = list.child(world_row(s, *at, w, k));
    }
    panel("stats-worlds", k)
        .w_frac(0.55)
        .min_w(380.0)
        .child(section(
            "stats-worlds",
            tr("Worlds").to_owned(),
            Some(tr("Each world counts once, using its newest save.").to_owned()),
            k,
        ))
        .child(list)
}

fn world_row(s: &App, at: usize, w: &World, k: &Kit) -> El {
    let t = atlas::t();
    let entry = &s.stats.entries()[w.newest.unwrap_or(w.shown)];
    let selected = s.stats.selected.as_deref() == Some(w.key.as_str());
    let counted = w.counted();
    let name = colony_of(entry);
    let facts = entry.facts.as_ref().ok();
    let tone = |on: rune::Color| if counted { on } else { t.faint };
    let hours = facts
        .and_then(|f| f.play_seconds)
        .map_or_else(|| tr("Unknown").to_owned(), |sec| hours_said(sec / 3600.0));
    let line2: Vec<String> = facts
        .map(|f| {
            [
                f.storyteller.as_deref().map(spaced),
                f.difficulty.as_deref().map(spaced),
                date_said(f),
            ]
            .into_iter()
            .flatten()
            .collect()
        })
        .unwrap_or_default();
    let mut line3 = Vec::new();
    if let Some(n) = facts.and_then(|f| f.colonists) {
        line3.push(tr_n!(n as usize, "{} colonist", "{} colonists"));
    }
    line3.push(tr_n!(w.saves.len(), "{} save", "{} saves"));
    line3.push(when(entry.modified));
    let key = w.key.clone();
    let exclude_key = w.key.clone();
    let excluded = !counted;
    let toggle = IconButton::new(if excluded {
        &lucide::PLUS
    } else {
        &lucide::EYE_OFF
    })
    .variant(IconButtonVariant::Neutral)
    .control_size(ControlSize::Large)
    .label(if excluded {
        tr!("Count {} again", name)
    } else {
        tr!("Leave {} out of Stats", name)
    })
    .on_press(move |s: &mut App| {
        act(
            s,
            Action::StatsExcludeWorld {
                world: exclude_key.clone(),
                excluded: !excluded,
            },
        )
    })
    .build(k)
    .key(format!("stats-world-{at}-exclude"))
    .help(if excluded {
        tr("Count this world again")
    } else {
        tr("Leave this world out of Stats")
    });
    let mut r = row()
        .key(format!("stats-world-{at}"))
        .role("option")
        .label(format!("{name}, {hours}"))
        .a11y_selected(selected)
        .focusable(true)
        .w_full()
        .min_h(ROW)
        .px(10.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(name.clone())
                                .font(k.ty.ui_medium)
                                .color(tone(t.ink))
                                .shrink()
                                .min_w(0.0)
                                .truncate(),
                        )
                        .children((!counted).then(|| {
                            Badge::new(if w.world_excluded {
                                tr("Left out")
                            } else {
                                tr("All saves left out")
                            })
                            .variant(BadgeVariant::Neutral)
                            .build(k)
                        }))
                        .child(el().grow(1.0))
                        .child(text(hours).font(k.ty.ui_medium).color(tone(t.ink))),
                )
                .child(
                    text(line2.join(" · "))
                        .font(k.ty.small)
                        .color(tone(t.sub))
                        .truncate(),
                )
                .child(
                    text(line3.join(" · "))
                        .font(k.ty.small)
                        .color(t.faint)
                        .truncate(),
                ),
        )
        .child(toggle)
        .on_press(move |s: &mut App| act(s, Action::StatsSelect { world: key.clone() }));
    r = if selected {
        r.fill(t.accent_soft)
    } else {
        r.hover(t.hover)
    };
    r
}

/// One fact: its name, then its value.
fn fact(label: String, value: String, k: &Kit) -> El {
    row()
        .w_full()
        .h(LINE)
        .gap(12.0)
        .center_y()
        .child(text(label).font(k.ty.small).color(atlas::t().sub).w(110.0))
        .child(
            text(value)
                .font(k.ty.ui)
                .color(atlas::t().ink)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
}

/// The play time at each save of a world, oldest first, as bars. Drawn only from the saves that
/// record a play time: with fewer than two, it says there's no trend to show.
fn trend(s: &App, w: &World, k: &Kit) -> El {
    let t = atlas::t();
    let entries = s.stats.entries();
    let mut samples: Vec<(u64, f64, String)> = w
        .saves
        .iter()
        .filter_map(|&at| {
            let e = entries.get(at)?;
            let sec = e.facts.as_ref().ok()?.play_seconds?;
            Some((e.modified, sec / 3600.0, e.name().to_owned()))
        })
        .collect();
    samples.sort_by_key(|sample| sample.0);
    let mut out = col()
        .key("stats-trend")
        .w_full()
        .gap(4.0)
        .pt(8.0)
        .child(atlas::label(tr("Play time per save")));
    if samples.len() < 2 {
        return out.child(atlas::meta(tr(
            "Not enough saves record a play time to show a trend.",
        )));
    }
    let most = samples
        .iter()
        .map(|sample| sample.1)
        .fold(0.0_f64, f64::max)
        .max(f64::MIN_POSITIVE);
    for (name, hours) in samples.iter().map(|sample| (&sample.2, sample.1)) {
        out = out.child(
            row()
                .w_full()
                .h(LINE)
                .gap(8.0)
                .center_y()
                .child(
                    text(name.clone())
                        .font(k.ty.small)
                        .color(t.sub)
                        .w(110.0)
                        .truncate(),
                )
                .child(
                    el().grow(1.0)
                        .min_w(0.0)
                        .h(8.0)
                        .radius(4.0)
                        .fill(t.well)
                        .child(
                            el().w_frac((hours / most) as f32)
                                .h_full()
                                .radius(4.0)
                                .fill(t.accent),
                        ),
                )
                .child(
                    text(hours_said(hours))
                        .font(k.ty.small)
                        .color(t.ink)
                        .min_w(64.0),
                ),
        );
    }
    out
}

fn detail(s: &App, t: &Totals, k: &Kit) -> Option<El> {
    let w = t
        .worlds
        .iter()
        .find(|w| Some(w.key.as_str()) == s.stats.selected.as_deref())?;
    let entry = &s.stats.entries()[w.newest.unwrap_or(w.shown)];
    let f: Option<&Facts> = entry.facts.as_ref().ok();
    let unknown = || tr("Unknown").to_owned();
    let mut card = panel("stats-detail", k)
        .w_frac(0.38)
        .min_w(300.0)
        .child(section(
            "stats-detail",
            colony_of(entry),
            f.and_then(|f| f.world_name.clone())
                .map(|world| tr!("on {}", world)),
            k,
        ));
    if let Some(f) = f {
        let story = [f.storyteller.as_deref(), f.difficulty.as_deref()]
            .into_iter()
            .flatten()
            .map(spaced)
            .collect::<Vec<_>>()
            .join(" · ");
        card = card
            .child(fact(
                tr("Storyteller").to_owned(),
                if story.is_empty() { unknown() } else { story },
                k,
            ))
            .child(fact(
                tr("In-game date").to_owned(),
                date_said(f).unwrap_or_else(unknown),
                k,
            ))
            .child(fact(
                tr("Days survived").to_owned(),
                days_survived(f).map_or_else(unknown, |d| d.to_string()),
                k,
            ))
            .child(fact(
                tr("Time played").to_owned(),
                f.play_seconds
                    .map_or_else(unknown, |sec| hours_said(sec / 3600.0)),
                k,
            ))
            .child(fact(
                tr("Colonists").to_owned(),
                f.colonists.map_or_else(unknown, |n| n.to_string()),
                k,
            ))
            .child(fact(
                tr("RimWorld").to_owned(),
                if f.game_version.is_empty() {
                    unknown()
                } else {
                    f.game_version.clone()
                },
                k,
            ))
            .child(fact(
                tr("Mods").to_owned(),
                tr_n!(f.mod_ids.len(), "{} mod", "{} mods"),
                k,
            ))
            .child(fact(tr("Last played").to_owned(), when(entry.modified), k));
    }
    card = card.child(trend(s, w, k));
    if let Some(changes) = mod_changes(s.stats.entries(), &w.saves, &s.stats.excluded_saves) {
        let said = if changes.added.is_empty() && changes.removed.is_empty() {
            tr("No change").to_owned()
        } else {
            [
                (!changes.added.is_empty()).then(|| tr!("+{} added", changes.added.len())),
                (!changes.removed.is_empty()).then(|| tr!("{} removed", changes.removed.len())),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
        };
        card = card.child(fact(tr("Mods over the run").to_owned(), said, k));
        for (label, names) in [
            (tr("Added: {}"), &changes.added),
            (tr("Removed: {}"), &changes.removed),
        ] {
            if names.is_empty() {
                continue;
            }
            let shown = names.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
            let more = names.len().saturating_sub(6);
            let list = if more > 0 {
                format!("{shown} {}", tr!("… {} more", more))
            } else {
                shown
            };
            card = card.child(
                text(label.replacen("{}", &list, 1))
                    .font(k.ty.small)
                    .color(atlas::t().faint)
                    .wrap(),
            );
        }
    }
    card = card.child(
        text(tr_n!(
            w.saves.len(),
            "{} save of this world",
            "{} saves of this world"
        ))
        .font(k.ty.text_xsmall_medium)
        .color(atlas::t().sub)
        .pt(8.0),
    );
    let expanded = s.stats.saves_expanded;
    let view = saves_view(s.stats.entries(), &w.saves, expanded);
    for &at in &view.head {
        card = card.child(save_row(s, at, w.newest == Some(at), k));
    }
    if view.hidden > 0 {
        card = card.child(
            text(tr!("… {} more", view.hidden))
                .font(k.ty.small)
                .color(atlas::t().sub)
                .pl(4.0),
        );
    }
    if let Some(at) = view.tail {
        card = card.child(save_row(s, at, w.newest == Some(at), k));
    }
    if w.saves.len() > crate::stats::SAVES_SHOWN {
        card = card.child(
            Button::new(if expanded {
                tr("Show fewer").to_owned()
            } else {
                tr!("Show all {} saves", w.saves.len())
            })
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::StatsShowAllSaves { show: !expanded }))
            .build(k)
            .key("stats-saves-more"),
        );
    }
    Some(card)
}

fn save_row(s: &App, at: usize, newest: bool, k: &Kit) -> El {
    let t = atlas::t();
    let e: &Entry = &s.stats.entries()[at];
    let left_out = s.stats.excluded_saves.contains(&e.file);
    let file = e.file.clone();
    let tone = if left_out { t.faint } else { t.ink };
    row()
        .key(format!("stats-save-{at}"))
        .w_full()
        .min_h(LINE + 6.0)
        .gap(8.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(e.name().to_owned())
                        .font(k.ty.ui)
                        .color(tone)
                        .truncate(),
                )
                .child(
                    text(format!("{} · {}", when(e.modified), size(e.bytes)))
                        .font(k.ty.text_xsmall)
                        .color(t.faint)
                        .truncate(),
                ),
        )
        .children(newest.then(|| {
            Badge::new(tr("Counts"))
                .variant(BadgeVariant::Success)
                .build(k)
        }))
        .children(left_out.then(|| {
            Badge::new(tr("Left out"))
                .variant(BadgeVariant::Neutral)
                .build(k)
        }))
        .child(
            IconButton::new(if left_out {
                &lucide::PLUS
            } else {
                &lucide::EYE_OFF
            })
            .variant(IconButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .label(if left_out {
                tr!("Count {} again", e.name())
            } else {
                tr!("Leave {} out of Stats", e.name())
            })
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::StatsExcludeSave {
                        file: file.clone(),
                        excluded: !left_out,
                    },
                )
            })
            .build(k)
            .key(format!("stats-save-{at}-exclude"))
            .help(if left_out {
                tr("Count this save again")
            } else {
                tr("Leave this save out of Stats")
            }),
        )
}

fn top_mods(t: &Totals, k: &Kit) -> El {
    let mut card = panel("stats-top-mods", k).child(section(
        "stats-top-mods",
        tr("Most used mods").to_owned(),
        Some(tr("Ranked by world count").to_owned()),
        k,
    ));
    if t.top.is_empty() {
        return card.child(atlas::meta(tr("No mods used yet")));
    }
    for m in &t.top {
        let show = m.name.clone();
        card = card.child(
            row()
                .w_full()
                .h(LINE)
                .gap(8.0)
                .center_y()
                .child(
                    text(m.name.clone())
                        .font(k.ty.ui)
                        .color(atlas::t().ink)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(el().grow(1.0))
                .child(
                    text(tr!("{} of {} worlds", m.worlds, t.counted))
                        .font(k.ty.small)
                        .color(atlas::t().sub),
                )
                .child(
                    IconButton::new(&lucide::SEARCH)
                        .variant(IconButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .label(tr!("Show {} in the list", m.name))
                        .on_press(move |s: &mut App| {
                            act(s, Action::StatsShowMod { name: show.clone() })
                        })
                        .build(k)
                        .key(format!("stats-top-{}", crate::ui::hub::hash(&m.id)))
                        .help(tr("Show in list")),
                ),
        );
    }
    card
}

fn unused_mods(s: &App, t: &Totals, k: &Kit) -> El {
    let mut card = panel("stats-unused", k).child(section(
        "stats-unused",
        tr("Installed, never used").to_owned(),
        Some(tr("Absent from all included saves").to_owned()),
        k,
    ));
    if t.unused.is_empty() {
        return card.child(atlas::meta(tr("No unused installed mods")));
    }
    let limit = if s.stats.all_mods {
        t.unused.len()
    } else {
        LISTED
    };
    for u in t.unused.iter().take(limit) {
        let uid = u.uid;
        card = card.child(
            row()
                .key(format!("stats-unused-{uid}"))
                .w_full()
                .h(LINE)
                .gap(8.0)
                .center_y()
                .child(
                    text(u.name.clone())
                        .font(k.ty.ui)
                        .color(atlas::t().ink)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .children(u.active.then(|| {
                    Badge::new(tr("Active"))
                        .variant(BadgeVariant::Warning)
                        .build(k)
                }))
                .child(el().grow(1.0))
                .child(
                    Button::new(tr("Show in list"))
                        .icon(&lucide::SEARCH)
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .on_press(move |s: &mut App| {
                            act(
                                s,
                                Action::StatsShowMod {
                                    name: format!("#{uid}"),
                                },
                            )
                        })
                        .build(k)
                        .key(format!("stats-unused-{uid}-show"))
                        .label(tr!("Show {} in the list", u.name)),
                ),
        );
    }
    if t.unused.len() > LISTED {
        let all = s.stats.all_mods;
        card = card.child(
            Button::new(if all {
                tr("Show fewer").to_owned()
            } else {
                tr!("Show all {}", t.unused.len())
            })
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::StatsAllMods { all: !all }))
            .build(k)
            .key("stats-more"),
        );
    }
    card
}
