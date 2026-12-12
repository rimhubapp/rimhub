//! The Stats screen: totals across the worlds the saves make up, the worlds (newest save of each
//! is the truth), the selected world's facts and saves, then the mods the saves used most and the
//! installed ones no save has used. Read-only: the one thing it changes is what counts, kept in
//! `stats.json`, and "Show in list" takes you to a mod on the Mods screen.
//!
//! The logic is in `crate::stats`; this only builds actions. Worlds are a short list, so it is a
//! plain column inside one scroll rather than a virtual list.

use crate::language::tr;
use crate::{tr, tr_n};
use rune::{El, ScrollSpec, TextStyle, col, el, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    ScrollBar, Switch,
};

use super::{act, empty, lucide, surfaces};
use crate::app::{Action, App};
use crate::stats::{
    Entry, LISTED, Totals, World, colony_of, date_said, days_survived, hours_said, mod_changes,
    read::Facts, saves_view, spaced,
};

/// A world's row.
const ROW: f32 = 70.0;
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
            false => empty::state(
                "stats-empty",
                &lucide::BAR_CHART,
                tr("The saves aren't read yet"),
                None,
                k,
            )
            .child(read_button(s, k, "stats-empty-read")),
        };
    };
    let t = s.stats.totals(&s.mods);
    if read.entries.is_empty() {
        return empty::state(
            "stats-empty",
            &lucide::BAR_CHART,
            tr("No saves yet"),
            Some(tr("RimWorld keeps its saves in the Saves folder beside its settings. Play and save a game, then read them again.")),
            k,
        )
        .child(read_button(s, k, "stats-empty-read"));
    }
    if t.worlds.is_empty() {
        // Every save is a file that can't be read.
        return empty::state(
            "stats-empty",
            &lucide::BAR_CHART,
            tr("None of the saves could be read"),
            Some(tr("They may be from a very different game version, or damaged. Read them again after the game has saved once more.")),
            k,
        )
        .child(read_button(s, k, "stats-empty-read"));
    }
    if t.counted == 0 && !s.stats.show_excluded {
        return col()
            .key("stats")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(header(s, &t, k))
            .child(
                empty::state(
                    "stats-empty",
                    &lucide::BAR_CHART,
                    tr("Everything is left out of Stats"),
                    Some(tr("Show what's left out to count a world or a save again.")),
                    k,
                )
                .child(
                    Button::new(tr("Show what's left out"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| act(s, Action::StatsShowExcluded { show: true }))
                        .build(k)
                        .key("stats-empty-show"),
                ),
            );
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
                        .gap(16.0)
                        .child(cards(s, &t, k))
                        .child(
                            row()
                                .w_full()
                                .gap(16.0)
                                .flex_wrap()
                                .child(worlds(s, &t, k))
                                .children(detail(s, &t, k)),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(16.0)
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
    empty::state("stats-reading", &lucide::BAR_CHART, &said, None, k).child(stop_button(k))
}

fn stop_button(k: &Kit) -> El {
    Button::new(tr("Stop"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut App| act(s, Action::StatsStop))
        .build(k)
        .key("stats-stop")
        .help(tr("Stop after this save; what was read stays"))
}

fn read_button(s: &App, k: &Kit, key: &'static str) -> El {
    Button::new(tr("Read the saves"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .disabled(s.stats.is_reading())
        .on_press(|s: &mut App| act(s, Action::StatsRead))
        .build(k)
        .key(key)
}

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
                    .color(k.c.text_accent),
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
    row()
        .key("stats-header")
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            text(summary)
                .key("stats-summary")
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(el().grow(1.0))
        .children(reading)
        .child(
            Switch::new(s.stats.show_excluded)
                .label(tr("Show what's left out"))
                .on_toggle(|s: &mut App| {
                    let show = !s.stats.show_excluded;
                    act(s, Action::StatsShowExcluded { show })
                })
                .build(k)
                .key("stats-show-excluded"),
        )
        .child(
            IconButton::new(&lucide::REFRESH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("Read again"))
                .disabled(s.stats.is_reading())
                .on_press(|s: &mut App| act(s, Action::StatsRead))
                .build(k)
                .key("stats-read")
                .help(tr("Read the saves again, after playing")),
        )
}

/// A big number with what it counts under it.
fn card(key: &'static str, value: String, label: String, note: String, k: &Kit) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(180.0)
        .padding(14.0)
        .gap(2.0)
        .radius(8.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .child(text(label).font(k.ty.small).color(k.c.text_muted))
        .child(
            text(value)
                .font(TextStyle {
                    size: 26.0,
                    line_height: 32.0,
                    ..k.ty.body_medium
                })
                .color(k.c.text_strong),
        )
        .child(text(note).font(k.ty.small).color(k.c.text_faint).wrap())
}

fn cards(s: &App, t: &Totals, k: &Kit) -> El {
    let n = s.stats.entries().len();
    let counted_saves = t
        .worlds
        .iter()
        .filter(|w| w.counted())
        .map(|w| w.saves.len())
        .sum::<usize>();
    row()
        .key("stats-cards")
        .w_full()
        .gap(12.0)
        .flex_wrap()
        .child(card(
            "stats-hours",
            hours_said(t.hours),
            tr("Time played").to_owned(),
            tr("The newest save of each world, added up").to_owned(),
            k,
        ))
        .child(card(
            "stats-worlds-count",
            t.counted.to_string(),
            tr("Worlds").to_owned(),
            tr!(
                "{} of {} saves belong to them",
                counted_saves,
                n - t.unreadable.len()
            ),
            k,
        ))
        .child(card(
            "stats-unused-count",
            super::logs::thousands(t.unused.len()),
            tr("Installed mods no save has used").to_owned(),
            match t.unreadable.len() {
                0 => tr("Counted over every save you haven't left out").to_owned(),
                bad => tr_n!(bad, "{} save couldn't be read", "{} saves couldn't be read"),
            },
            k,
        ))
}

fn section(title: String, note: Option<String>, k: &Kit) -> El {
    col()
        .w_full()
        .gap(1.0)
        .pb(4.0)
        .child(text(title).font(k.ty.ui_medium).color(k.c.text_strong))
        .children(note.map(|n| text(n).font(k.ty.small).color(k.c.text_faint).wrap()))
}

fn panel(key: &'static str, k: &Kit) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(300.0)
        .padding(14.0)
        .gap(4.0)
        .radius(8.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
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
            tr("Worlds").to_owned(),
            Some(tr("A colony's saves count once: its newest.").to_owned()),
            k,
        ))
        .child(list)
}

fn world_row(s: &App, at: usize, w: &World, k: &Kit) -> El {
    let sf = surfaces();
    let entry = &s.stats.entries()[w.newest.unwrap_or(w.shown)];
    let selected = s.stats.selected.as_deref() == Some(w.key.as_str());
    let counted = w.counted();
    let name = colony_of(entry);
    let facts = entry.facts.as_ref().ok();
    let tone = |on: rune::Color| if counted { on } else { k.c.text_faint };
    let hours = facts
        .and_then(|f| f.play_seconds)
        .map_or_else(|| "—".to_owned(), |sec| hours_said(sec / 3600.0));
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
    .variant(IconButtonVariant::GhostMuted)
    .control_size(ControlSize::Small)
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
        .h(ROW)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(6.0)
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
                                .color(tone(if selected {
                                    k.c.text_strong
                                } else {
                                    k.c.text_base
                                }))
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
                        .child(
                            text(hours)
                                .font(k.ty.ui_medium)
                                .color(tone(k.c.text_strong)),
                        ),
                )
                .child(
                    text(line2.join(" · "))
                        .font(k.ty.small)
                        .color(tone(k.c.text_muted))
                        .truncate(),
                )
                .child(
                    text(line3.join(" · "))
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .truncate(),
                ),
        )
        .child(toggle)
        .on_press(move |s: &mut App| act(s, Action::StatsSelect { world: key.clone() }));
    r = if selected {
        r.fill(sf.chosen)
    } else {
        r.hover(k.c.hover)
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
        .child(text(label).font(k.ty.small).color(k.c.text_muted).w(110.0))
        .child(
            text(value)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
}

fn detail(s: &App, t: &Totals, k: &Kit) -> Option<El> {
    let w = t
        .worlds
        .iter()
        .find(|w| Some(w.key.as_str()) == s.stats.selected.as_deref())?;
    let entry = &s.stats.entries()[w.newest.unwrap_or(w.shown)];
    let f: Option<&Facts> = entry.facts.as_ref().ok();
    let none = || "—".to_owned();
    let mut card = panel("stats-detail", k)
        .w_frac(0.38)
        .min_w(300.0)
        .child(section(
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
                if story.is_empty() { none() } else { story },
                k,
            ))
            .child(fact(
                tr("In-game date").to_owned(),
                date_said(f).unwrap_or_else(none),
                k,
            ))
            .child(fact(
                tr("Days survived").to_owned(),
                days_survived(f).map_or_else(none, |d| d.to_string()),
                k,
            ))
            .child(fact(
                tr("Time played").to_owned(),
                f.play_seconds
                    .map_or_else(none, |sec| hours_said(sec / 3600.0)),
                k,
            ))
            .child(fact(
                tr("Colonists").to_owned(),
                f.colonists.map_or_else(none, |n| n.to_string()),
                k,
            ))
            .child(fact(
                tr("RimWorld").to_owned(),
                if f.game_version.is_empty() {
                    none()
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
                    .color(k.c.text_faint)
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
        .color(k.c.text_muted)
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
                .color(k.c.text_muted)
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
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::StatsShowAllSaves { show: !expanded }))
            .build(k)
            .key("stats-saves-more"),
        );
    }
    Some(card)
}

fn save_row(s: &App, at: usize, newest: bool, k: &Kit) -> El {
    let e: &Entry = &s.stats.entries()[at];
    let left_out = s.stats.excluded_saves.contains(&e.file);
    let file = e.file.clone();
    let tone = if left_out {
        k.c.text_faint
    } else {
        k.c.text_base
    };
    row()
        .key(format!("stats-save-{at}"))
        .w_full()
        .h(LINE + 6.0)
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
                        .color(k.c.text_faint)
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
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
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
        tr("Most used mods").to_owned(),
        Some(tr("By how many worlds use them, not saves.").to_owned()),
        k,
    ));
    if t.top.is_empty() {
        return card.child(
            text(tr("No mods used yet"))
                .font(k.ty.small)
                .color(k.c.text_faint),
        );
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
                        .color(k.c.text_base)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(el().grow(1.0))
                .child(
                    text(tr!("{} of {} worlds", m.worlds, t.counted))
                        .font(k.ty.small)
                        .color(k.c.text_muted),
                )
                .child(
                    IconButton::new(&lucide::SEARCH)
                        .variant(IconButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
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
        tr("Installed, never used").to_owned(),
        Some(tr("In no save you haven't left out: a place to start cleaning up.").to_owned()),
        k,
    ));
    if t.unused.is_empty() {
        return card.child(
            text(tr("Every installed mod is in a save"))
                .font(k.ty.small)
                .color(k.c.text_faint),
        );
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
                        .color(k.c.text_base)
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
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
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
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::StatsAllMods { all: !all }))
            .build(k)
            .key("stats-more"),
        );
    }
    card
}
