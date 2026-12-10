//! The Saves screen: the game's saves on the left, newest first, and the selected one compared
//! with the load order on the right: what it needs that's missing (not installed, or not
//! active), what's been added since, whether the order changed, and "use this save's mods".
//!
//! The logic is in `crate::saves`; this only builds actions. A save's row is three fixed lines
//! (name and size, when and what with, what differs), so the list is `virtual_rows` with one
//! known height and never measures a row it hasn't shown.

use crate::language::{tr, upper};
use crate::{tr, tr_n};
use std::borrow::Cow;

use rimstack_core::rimworld::saves::{Compared, Verdict};
use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, ScrollBar, TextInput,
};

use super::{act, empty, lucide, surfaces};
use crate::app::{Action, App};
use crate::saves::{LISTED, Said, Save};

/// One save's row: three lines.
pub const ROW: f32 = 66.0;

/// The panel header's count (only shown when Saves shares a screen with other panels).
pub fn count(s: &App) -> Option<String> {
    let n = s.saves.read.as_ref()?.saves.len();
    Some(tr_n!(n, "{} save", "{} saves"))
}

/// A size in megabytes, one decimal.
fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

fn when(modified: u64) -> String {
    if modified == 0 {
        return tr("Unknown date").into();
    }
    let ago = crate::saves::now().saturating_sub(modified);
    let said = crate::language::put(&rimstack_core::base::elapsed::ago(ago));
    let mut chars = said.chars();
    chars
        .next()
        .map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

pub fn body(s: &App, k: &Kit) -> El {
    let Some(read) = &s.saves.read else {
        return match s.saves.is_reading() {
            true => empty::state(
                "saves-empty",
                &lucide::SAVE,
                tr("Reading the saves…"),
                None,
                k,
            ),
            false => empty::state(
                "saves-empty",
                &lucide::SAVE,
                tr("The saves aren't read yet"),
                None,
                k,
            )
            .child(read_button(s, k)),
        };
    };
    if read.saves.is_empty() {
        return empty::state(
            "saves-empty",
            &lucide::SAVE,
            tr("No saves yet"),
            Some(tr("RimWorld keeps its saves in the Saves folder beside its settings. Save a game, then read them again.")),
            k,
        )
        .child(row().gap(8.0).child(read_button(s, k)).child(folder_button(s, k)).child(backups_button(s, k)));
    }
    col()
        .key("saves")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(header(s, k))
        .child(
            row()
                .key("saves-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(list(s, k))
                .child(compared(s, k)),
        )
}

fn read_button(s: &App, k: &Kit) -> El {
    Button::new(tr("Read again"))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(s.saves.is_reading())
        .on_press(|s: &mut App| act(s, Action::SavesRead))
        .build(k)
        .key("saves-read")
        .help(tr("Read the game's saves again, after playing"))
}

fn folder_button(s: &App, k: &Kit) -> El {
    let made_up = s.saves.read.as_ref().is_some_and(|r| r.dir.is_none());
    Button::new(tr("Open folder"))
        .icon(&lucide::FOLDER)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(made_up)
        .on_press(|s: &mut App| act(s, Action::SavesOpenFolder))
        .build(k)
        .key("saves-open-folder")
        .help(match made_up {
            true => tr("Made-up saves have no folder: start with --installed"),
            false => tr("Open the game's saves folder"),
        })
}

fn backups_button(s: &App, k: &Kit) -> El {
    Button::new(tr("Backups folder"))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(s.game.is_none())
        .on_press(|s: &mut App| act(s, Action::SavesOpenBackups))
        .build(k)
        .key("saves-open-backups")
        .help(tr("The copies RimHub made of your saves"))
}

/// A row's picture. RimSaves keeps one beside a save; made-up saves are painted.
fn thumbnail(s: &App, save: &crate::saves::Save) -> Option<El> {
    let read = s.saves.read.as_ref()?;
    let pixels = match &save.preview {
        Some(path) => s.images.get(path, crate::images::THUMB)?,
        None if read.dir.is_none() => crate::gallery::painted(&save.file),
        None => return None,
    };
    Some(
        el().w(52.0)
            .h(30.0)
            .radius(4.0)
            .clip_rounded(4.0)
            .pixels_fit(&pixels, rune::SurfaceFit::Fill),
    )
}

/// The screen's own bar: how many, RimSaves' folders, the filter, and reading again.
fn header(s: &App, k: &Kit) -> El {
    let Some(read) = &s.saves.read else {
        return el();
    };
    let n = s.saves.in_folder();
    let compared = crate::saves::compared(s);
    let versions: Vec<(&str, bool)> = compared
        .iter()
        .map(|c| match c {
            Some(c) => (c.game_version.as_str(), c.other_game),
            None => ("", false),
        })
        .collect();
    let mut summary = tr_n!(n, "{} save", "{} saves");
    if let Some(version) = rimstack_core::rimworld::saves::version_all_share(&versions) {
        summary += &tr!(" · all from RimWorld {}", version);
    }
    let folders = (read.rimsaves && read.folders.len() > 1).then(|| folders(s, k));
    let filter = (n > crate::saves::FILTER_FROM || !s.saves.filter.text.is_empty()).then(|| {
        let mut input = TextInput::new(&s.saves.filter)
            .placeholder(tr("Filter saves"))
            .label(tr("Filter saves by name"))
            .leading_icon(&rune_kit::glyphs::SEARCH)
            .width(Some(220.0))
            .on_edit(|s: &mut App| &mut s.saves.filter)
            .on_change(|s: &mut App, _: &mut Tx| {
                let text = s.saves.filter.text.clone();
                act(s, Action::SavesFilter { text });
            });
        if !s.saves.filter.text.is_empty() {
            // Rune only draws the ×; emptying the box is ours to do.
            input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
                act(
                    s,
                    Action::SavesFilter {
                        text: String::new(),
                    },
                )
            });
        }
        input.build(k).key("saves-filter")
    });
    let reading = s.saves.is_reading().then(|| {
        text(tr("Reading…"))
            .font(k.ty.small_medium)
            .color(k.c.text_accent)
    });
    row()
        .key("saves-header")
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            text(summary)
                .key("saves-summary")
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .children(folders)
        .children(filter)
        .child(el().grow(1.0))
        .children(reading)
        .child(read_button(s, k))
        .child(folder_button(s, k))
        .child(backups_button(s, k))
}

/// RimSaves' folders as a segmented control: All, then each, the one it saves into marked.
fn folders(s: &App, k: &Kit) -> El {
    let sf = surfaces();
    let Some(read) = &s.saves.read else {
        return el();
    };
    let current = read.current_folder.clone().unwrap_or_default();
    let mut all = vec![String::new()];
    all.extend(read.folders.iter().cloned());
    all.into_iter().fold(
        row()
            .key("saves-folders")
            .role("tablist")
            .label(tr("Save folders"))
            .padding(2.0)
            .gap(2.0)
            .radius(6.0)
            .fill(sf.seg)
            .center_y(),
        |r, folder| {
            let on = s.saves.folder == folder;
            let said = match folder.as_str() {
                "" => tr("All").to_string(),
                f if f == current => format!("{f} •"),
                f => f.to_string(),
            };
            let key = if folder.is_empty() {
                "saves-folder-all".to_string()
            } else {
                format!("saves-folder-{}", folder.to_lowercase().replace(' ', "-"))
            };
            let mut tab = row()
                .key(key)
                .role("tab")
                .label(if folder.is_empty() {
                    tr("All folders").to_string()
                } else {
                    folder.clone()
                })
                .a11y_selected(on)
                .focusable(true)
                .h(22.0)
                .px(8.0)
                .radius(4.0)
                .center_y()
                .child(text(said).font(k.ty.small_medium).color(if on {
                    k.c.text_strong
                } else {
                    k.c.text_muted
                }))
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::SavesFolder {
                            folder: folder.clone(),
                        },
                    )
                });
            tab = if on {
                tab.fill(sf.ctl_hi)
            } else {
                tab.hover(k.c.hover)
            };
            r.child(tab)
        },
    )
}

fn list(s: &App, k: &Kit) -> El {
    let n = s.saves.shown.len();
    let kit = k.clone();
    let rows = col()
        .key("saves-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.saves.revision, s.settings.prefs.language.as_deref()))
        .virtual_rows(
            n,
            ROW,
            |s: &App, i| {
                let at = s.saves.shown.get(i).copied().unwrap_or(usize::MAX);
                Cow::Owned(format!("saves-item-{at}"))
            },
            move |s: &App, i| match s.saves.shown.get(i) {
                Some(&at) => save_row(s, at, &kit),
                None => el().h(ROW),
            },
        );
    let body = if n == 0 {
        col()
            .key("saves-none")
            .w_full()
            .grow(1.0)
            .center()
            .gap(10.0)
            .padding(16.0)
            .child(
                text(tr!(
                    "No save's name holds {}",
                    format!("{:?}", s.saves.filter.text)
                ))
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .wrap(),
            )
            .child(
                Button::new(tr("Clear filter"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| {
                        act(
                            s,
                            Action::SavesFilter {
                                text: String::new(),
                            },
                        )
                    })
                    .build(k)
                    .key("saves-clear-filter"),
            )
    } else {
        col()
            .key("saves-list")
            .role("listbox")
            .label(tr("Saves"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(rows)
            .scroll_bar(k)
    };
    col()
        .key("saves-list-side")
        .w_frac(0.42)
        .min_w(300.0)
        .max_w(560.0)
        .h_full()
        .min_h(0.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], k.c.border_weak)
        .child(body)
}

/// The badges a save's row shows, worst first.
fn chips(said: &Said, all_from: bool) -> Vec<(String, BadgeVariant)> {
    let mut chips = Vec::new();
    match said.verdict {
        Some(Verdict::Unreadable) | None => {
            chips.push((tr("Can't be read").into(), BadgeVariant::Danger));
            return chips;
        }
        Some(Verdict::Same) => {
            chips.push((tr("Same mods as now").into(), BadgeVariant::Success));
            return chips;
        }
        _ => {}
    }
    if said.not_installed > 0 {
        chips.push((
            tr!("{} not installed", said.not_installed),
            BadgeVariant::Danger,
        ));
    }
    if said.not_active > 0 {
        chips.push((tr!("{} not active", said.not_active), BadgeVariant::Warning));
    }
    if said.other_game {
        // When every save is from another version, saying so on each one is noise.
        let tone = match all_from {
            true => BadgeVariant::Neutral,
            false => BadgeVariant::Warning,
        };
        chips.push((tr("Other game version").into(), tone));
    }
    if said.added > 0 {
        chips.push((tr!("{} added", said.added), BadgeVariant::Neutral));
    }
    if said.reordered {
        chips.push((tr("Reordered").into(), BadgeVariant::Neutral));
    }
    chips
}

fn about(save: &Save, compared: Option<&Compared>, folder: bool) -> String {
    let mut parts = vec![when(save.modified)];
    if let Some(c) = compared {
        if !c.game_version.is_empty() {
            parts.push(tr!("RimWorld {}", c.game_version));
        }
        parts.push(tr_n!(c.mods, "{} mod", "{} mods"));
    }
    if folder {
        parts.push(save.folder.clone());
    }
    parts.join(" · ")
}

fn save_row(s: &App, at: usize, k: &Kit) -> El {
    let sf = surfaces();
    let Some(save) = s.saves.get(at) else {
        return el().h(ROW);
    };
    let compared = crate::saves::compared(s);
    let c = compared.get(at).and_then(Option::as_ref);
    let said = Said::of(c);
    let selected = s.saves.selected == Some(at);
    let read = s.saves.read.as_ref();
    let folder = read.is_some_and(|r| r.rimsaves) && s.saves.folder.is_empty();
    let all_from = {
        let versions: Vec<(&str, bool)> = compared
            .iter()
            .map(|c| {
                c.as_ref()
                    .map_or(("", false), |c| (&c.game_version, c.other_game))
            })
            .collect();
        rimstack_core::rimworld::saves::version_all_share(&versions).is_some()
    };
    let badges = chips(&said, all_from)
        .into_iter()
        .take(3)
        .fold(row().gap(4.0).center_y(), |r, (label, v)| {
            r.child(Badge::new(label).variant(v).build(k))
        });
    let file = save.file.clone();
    let mut r = row()
        .key(format!("saves-item-{at}"))
        .role("option")
        .label(format!("{}, {}", save.name, said.shown()))
        .a11y_selected(selected)
        .w_full()
        .h(ROW)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .children(thumbnail(s, save))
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
                            text(save.name.clone())
                                .font(k.ty.ui_medium)
                                .color(if selected {
                                    k.c.text_strong
                                } else {
                                    k.c.text_base
                                })
                                .shrink()
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(el().grow(1.0))
                        .children((save.bytes > 0).then(|| {
                            text(megabytes(save.bytes))
                                .font(k.ty.text_xsmall)
                                .color(k.c.text_faint)
                        })),
                )
                .child(
                    text(about(save, c, folder))
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .truncate(),
                )
                .child(badges),
        )
        .on_press(move |s: &mut App| act(s, Action::SavesSelect { name: file.clone() }));
    r = if selected {
        r.fill(sf.chosen)
    } else {
        r.hover(k.c.hover)
    };
    r
}

/// A section's small heading.
fn heading(t: String, k: &Kit) -> El {
    text(t)
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
        .pt(6.0)
}

/// One mod in a section: a glyph, its name, and why (when it says more than the heading).
fn mod_line(
    glyph: &'static rune::Icon,
    name: &str,
    why: Option<&str>,
    tone: rune::Color,
    k: &Kit,
) -> El {
    row()
        .w_full()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .child(icon(glyph, 14.0).color(tone))
        .child(
            text(name.to_owned())
                .font(k.ty.small)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(el().grow(1.0))
        .children(why.map(|w| {
            text(w.to_owned())
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint)
        }))
}

fn more_button(hidden: usize, open: bool, k: &Kit) -> El {
    let (label, on) = match open {
        true => (tr!("Show the first {}", LISTED), false),
        false => (tr!("{} more", hidden), true),
    };
    row().child(
        Button::new(label)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::SavesShowAll { on }))
            .build(k)
            .key(if on {
                "saves-show-all"
            } else {
                "saves-show-fewer"
            }),
    )
}

/// The selected save against the load order.
fn compared(s: &App, k: &Kit) -> El {
    let sf = surfaces();
    let side = col()
        .key("saves-compare")
        .role("region")
        .label(tr("The selected save against the load order"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(sf.panel);
    let Some(at) = s.saves.selected.filter(|at| s.saves.shown.contains(at)) else {
        return side.child(empty::state(
            "saves-none-selected",
            &lucide::SAVE,
            tr("Pick a save"),
            Some(tr("Its mods are compared with the load order here.")),
            k,
        ));
    };
    let Some(save) = s.saves.get(at) else {
        return side;
    };
    let all = crate::saves::compared(s);
    let c = all.get(at).and_then(Option::as_ref);
    let said = Said::of(c);
    let mut info = vec![when(save.modified)];
    if save.bytes > 0 {
        info.push(megabytes(save.bytes));
    }
    if s.saves.read.as_ref().is_some_and(|r| r.rimsaves) {
        info.push(tr!("in {}", save.folder));
    }
    let tone = match said.verdict {
        Some(Verdict::Same) => (k.c.success.bg, k.c.success.fg, k.c.success.border),
        Some(Verdict::Differs) => (k.c.layer_02, k.c.text_base, k.c.border_weak),
        Some(Verdict::Unreadable) | None => (k.c.danger.bg, k.c.danger.fg, k.c.danger.border),
        Some(Verdict::Breaks) if said.not_installed > 0 => {
            (k.c.danger.bg, k.c.danger.fg, k.c.danger.border)
        }
        _ => (k.c.warning.bg, k.c.warning.fg, k.c.warning.border),
    };
    let verdict = row()
        .key("saves-verdict")
        .role("status")
        .w_full()
        .padding(10.0)
        .radius(8.0)
        .fill(tone.0)
        .border(1.0, tone.2)
        .child(
            text(match &save.header {
                Err(why) => tr!("Can't be read: {}", why),
                Ok(_) => said.shown(),
            })
            .font(k.ty.small_medium)
            .color(tone.1)
            .wrap(),
        );
    let file = save.file.clone();
    let use_list = said.usable().then(|| {
        Button::new(tr("Use this save's mod list"))
            .icon(&lucide::LIST)
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::SavesUseList {
                        name: Some(file.clone()),
                    },
                )
            })
            .build(k)
            .key("saves-use-list")
            .help(tr("Make the load order this save's mods, in its order (undo takes it back; Save writes it)"))
    });
    let picture = save
        .preview
        .as_deref()
        .and_then(|p| s.images.get(p, crate::images::HERO))
        .map(|pixels| {
            el().key("saves-preview")
                .w_full()
                .h(180.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(sf.well)
                .pixels_fit(&pixels, rune::SurfaceFit::Fill)
        });
    // A readable column: on a wide window, "not installed" stays near the name it's about.
    let mut content = col()
        .w_full()
        .max_w(720.0)
        .gap(8.0)
        .padding(16.0)
        .children(picture)
        .child(
            text(save.name.clone())
                .key("saves-name")
                .font(k.ty.body_medium)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(
            text(info.join(" · "))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap(),
        )
        .child(verdict)
        .child(row().gap(8.0).wrap().children(use_list));

    if let Some(c) = c {
        content = content.child(differences(s, c, &said, k));
    }
    if !save.facts.is_empty() {
        content = content
            .child(heading(upper("Colony"), k))
            .child(save.facts.iter().fold(
                col().key("saves-facts").w_full().gap(2.0),
                |col, (name, value)| {
                    col.child(
                        row()
                            .w_full()
                            .gap(12.0)
                            .center_y()
                            .child(
                                text(name.to_string())
                                    .font(k.ty.small)
                                    .color(k.c.text_muted)
                                    .w(110.0),
                            )
                            .child(
                                text(value.clone())
                                    .font(k.ty.small)
                                    .color(k.c.text_base)
                                    .shrink()
                                    .min_w(0.0)
                                    .truncate(),
                            ),
                    )
                },
            ));
    }
    if c.is_some() {
        content = content.child(keep_as_list(s, save, k));
    }
    side.child(
        col()
            .key("saves-compare-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(content)
            .scroll_bar(k),
    )
}

/// What's missing, added and moved, each list cut at `LISTED` until asked for all.
fn differences(s: &App, c: &Compared, said: &Said, k: &Kit) -> El {
    let mut out = col().key("saves-differences").w_full().gap(4.0);
    if said.other_game {
        out = out.child(heading(upper("Other game version"), k)).child(
            text(tr!(
                "Saved with RimWorld {}, not the installed version",
                c.game_version
            ))
            .font(k.ty.small)
            .color(k.c.warning.fg)
            .wrap(),
        );
    }
    let cut = |n: usize| if s.saves.show_all { n } else { n.min(LISTED) };
    if !c.missing.is_empty() {
        out = out.child(heading(
            tr!("Missing from the load order · {}", c.missing.len()).to_uppercase(),
            k,
        ));
        for gone in c.missing.iter().take(cut(c.missing.len())) {
            out = out.child(match gone.installed {
                true => mod_line(
                    &lucide::MINUS,
                    &gone.name,
                    Some(tr("not active")),
                    k.c.warning.fg,
                    k,
                ),
                false => mod_line(
                    &lucide::CIRCLE_ALERT,
                    &gone.name,
                    Some(tr("not installed")),
                    k.c.danger.fg,
                    k,
                ),
            });
        }
        if c.missing.len() > LISTED {
            out = out.child(more_button(c.missing.len() - LISTED, s.saves.show_all, k));
        }
    }
    if !c.added.is_empty() {
        out = out.child(heading(
            tr!("Added since · {}", c.added.len()).to_uppercase(),
            k,
        ));
        for name in c.added.iter().take(cut(c.added.len())) {
            out = out.child(mod_line(&lucide::PLUS, name, None, k.c.icon_faint, k));
        }
        if c.added.len() > LISTED {
            out = out.child(more_button(c.added.len() - LISTED, s.saves.show_all, k));
        }
    }
    if c.reordered {
        out = out.child(heading(upper("Order"), k)).child(
            text(tr("Shared mods are in a different order now"))
                .font(k.ty.small)
                .color(k.c.text_base)
                .wrap(),
        );
    }
    out
}

/// Keeps the save's mods as a named list, to load later from the Lists screen.
fn keep_as_list(s: &App, save: &Save, k: &Kit) -> El {
    let typed = !s.saves.list_name.text.trim().is_empty();
    let file = save.file.clone();
    let keep = move |s: &mut App| {
        let name = s.saves.list_name.text.trim().to_string();
        if !name.is_empty() {
            act(
                s,
                Action::SavesKeepList {
                    name,
                    save: Some(file.clone()),
                },
            );
        }
    };
    let input = TextInput::new(&s.saves.list_name)
        .placeholder(tr("Keep its mods as a list…"))
        .label(tr("Name for a list of this save's mods"))
        .width(None)
        .on_edit(|s: &mut App| &mut s.saves.list_name)
        .on_submit({
            let keep = keep.clone();
            move |s: &mut App, _: &mut Tx| keep(s)
        })
        .build(k)
        .key("saves-list-name")
        .grow(1.0)
        .min_w(0.0);
    col()
        .w_full()
        .gap(6.0)
        .child(heading(upper("Keep as a list"), k))
        .child(
            row().w_full().gap(8.0).center_y().child(input).child(
                Button::new(tr("Keep"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(!typed)
                    .on_press(keep)
                    .build(k)
                    .key("saves-keep-list")
                    .help(tr(
                        "Keep this save's mods under the name typed, on the Lists screen",
                    )),
            ),
        )
}

/// Keys on the Saves screen: Up/Down/Home/End pick a save, Return uses its mods, Ctrl+F
/// filters. Text fields keep their own keys.
pub fn on_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if ev.is_command('f') {
        tx.focus("saves-filter", true);
        return true;
    }
    if tx.text_focused() || s.saves.shown.is_empty() {
        return false;
    }
    let shown = &s.saves.shown;
    let last = shown.len() - 1;
    let pos = s
        .saves
        .selected
        .and_then(|at| shown.iter().position(|&x| x == at));
    let to = match ev.key {
        Key::Up => pos.map_or(0, |p| p.saturating_sub(1)),
        Key::Down => pos.map_or(0, |p| (p + 1).min(last)),
        Key::Home => 0,
        Key::End => last,
        Key::Enter => {
            act(s, Action::SavesUseList { name: None });
            return true;
        }
        _ => return false,
    };
    let at = shown[to];
    if let Some(file) = s.saves.get(at).map(|save| save.file.clone()) {
        act(s, Action::SavesSelect { name: file });
        tx.scroll_center_unless_visible_in_instant("saves-list", format!("saves-item-{at}"));
    }
    true
}
