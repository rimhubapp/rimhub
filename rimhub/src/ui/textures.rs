//! The Textures screen: its own bar (Conflicts | DDS files, what's read, Stop, Read again), then
//! one of two halves.
//!
//! - Conflicts: the pairs of active mods that ship the same texture on the left, the picked
//!   pair's textures under it, and the picked texture from both mods side by side (or their
//!   difference) on the right, with which one the game uses and a button to use the other.
//! - DDS files: RimStack's table of every mod's textures (count, PNG and DDS sizes, state), what
//!   can be done to all of them above it, and the picked mod, or what a check found, beside it.
//!
//! The logic is in `crate::textures`; this only builds actions. Every list is `virtual_rows` of
//! one fixed height.

use crate::language::tr;
use crate::tr;
use std::borrow::Cow;

use rimstack_core::mods::textures::State;
use rune::{Drag, El, GrowthSpec, Phase, ScrollSpec, Tx, WheelEvent, col, el, icon, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, ScrollBar, Slider, TextInput,
};

use super::{act, empty, lucide, surfaces};
use crate::app::{Action, App};
use crate::textures::{
    Ask, DdsRow, FoundKind, FoundLine, Keep, Line, Look, NO_CONVERSION, Pair, Part, Shared,
    bytes_said,
};

/// A conflicts row: a pair, or one of its textures (two lines each).
const LINE: f32 = 44.0;
/// A DDS table row.
const ROW: f32 = 32.0;
/// A found file's row.
const FILE: f32 = 28.0;
/// The DDS table's number columns.
const COUNT_W: f32 = 72.0;
const SIZE_W: f32 = 84.0;
const DDS_W: f32 = 104.0;

/// The panel header's count (only shown when Textures shares a screen with other panels).
pub fn count(s: &App) -> Option<String> {
    let n = s.textures.scan.as_ref()?.pairs.len();
    Some(crate::tr_n!(n, "{} pair", "{} pairs"))
}

/// Brings the picked conflict or DDS row into view after the selection moved.
pub fn reveal(s: &mut App, tx: &mut Tx) -> bool {
    if !std::mem::take(&mut s.textures.reveal) {
        return false;
    }
    match s.textures.part {
        Part::Conflicts => {
            let t = &s.textures;
            let line = match (t.pair, t.texture) {
                (Some(p), Some(i)) => Line::Texture(p, i),
                (Some(p), None) => Line::Pair(p),
                _ => return false,
            };
            if t.lines.contains(&line) {
                tx.scroll_center_unless_visible_in_instant("textures-lines", line_key(line));
            }
        }
        Part::Dds => {
            if let Some(uid) = s.textures.picked {
                tx.scroll_center_unless_visible_in_instant(
                    "textures-rows",
                    format!("textures-row-{uid}"),
                );
            }
        }
    }
    true
}

/// Keys on the Textures screen. Conflicts: Up/Down step through the textures (into the next
/// pair at the end), 1 and 2 use the left or the right one, Ctrl+F filters. DDS: Up/Down pick a
/// mod. Text fields keep their own keys.
pub fn on_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if ev.is_command('f') && s.textures.part == Part::Conflicts {
        tx.focus("textures-filter", true);
        return true;
    }
    if tx.text_focused() || s.textures.scan.is_none() {
        return false;
    }
    let by = match ev.key {
        Key::Up => -1,
        Key::Down => 1,
        // Further than any list is long: both ways of stepping stop at the ends.
        Key::Home => i32::MIN as isize,
        Key::End => i32::MAX as isize,
        Key::Text(ref t) if s.textures.part == Part::Conflicts && (t == "1" || t == "2") => {
            let from = if t == "1" { Keep::Earlier } else { Keep::Later };
            act(s, Action::TexturesKeep { from, all: false });
            return true;
        }
        _ => return false,
    };
    match s.textures.part {
        Part::Conflicts => act(s, Action::TexturesStep { by }),
        Part::Dds => {
            let rows: Vec<u32> = s.textures.rows().iter().map(|r| r.uid).collect();
            if rows.is_empty() {
                return false;
            }
            let at = s
                .textures
                .picked
                .and_then(|u| rows.iter().position(|&r| r == u));
            let to = match at {
                Some(at) => (at as isize + by).clamp(0, rows.len() as isize - 1) as usize,
                None => 0,
            };
            act(
                s,
                Action::TexturesPick {
                    name: Some(format!("#{}", rows[to])),
                },
            );
        }
    }
    true
}

pub fn body(s: &App, k: &Kit) -> El {
    let t = &s.textures;
    if t.scan.is_none() {
        return match t.progress_said() {
            Some(said) => empty::state("textures-empty", &lucide::IMAGE, &said, None, k)
                .child(stop_button(k)),
            None => empty::state(
                "textures-empty",
                &lucide::IMAGE,
                tr("The textures aren't read yet"),
                Some(tr("Every mod's textures are counted, and the ones two active mods both ship are found.")),
                k,
            )
            .child(read_button(s, k)),
        };
    }
    let main = match t.part {
        Part::Conflicts => conflicts(s, k),
        Part::Dds => dds(s, k),
    };
    col()
        .key("textures")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(header(s, k))
        .children(problem(s, k))
        .child(main.grow(1.0).min_h(0.0))
}

fn read_button(s: &App, k: &Kit) -> El {
    Button::new(tr("Read again"))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(s.textures.is_running())
        .on_press(|s: &mut App| act(s, Action::TexturesRead))
        .build(k)
        .key("textures-read")
        .help(tr(
            "Count every mod's textures again, after mods changed outside RimHub",
        ))
}

fn stop_button(k: &Kit) -> El {
    Button::new(tr("Stop"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut App| act(s, Action::TexturesStop))
        .build(k)
        .key("textures-stop")
        .help(tr(
            "Stops after the current mod; what is already done is kept",
        ))
}

/// A segmented control of `(key, label, on)` tabs.
fn tabs(key: &str, label: &str, items: Vec<(String, String, bool, Action)>, k: &Kit) -> El {
    let sf = surfaces();
    items.into_iter().fold(
        row()
            .key(key.to_owned())
            .role("tablist")
            .label(label.to_owned())
            .padding(2.0)
            .gap(2.0)
            .radius(6.0)
            .fill(sf.seg)
            .center_y(),
        |r, (key, said, on, action)| {
            let tab = row()
                .key(key)
                .role("tab")
                .label(said.clone())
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
                .on_press(move |s: &mut App| act(s, action.clone()));
            r.child(match on {
                true => tab.fill(sf.ctl_hi),
                false => tab.hover(k.c.hover),
            })
        },
    )
}

/// The screen's bar: which half, what's read, and the job running.
fn header(s: &App, k: &Kit) -> El {
    let t = &s.textures;
    let parts = Part::ALL
        .into_iter()
        .map(|part| {
            (
                format!("textures-part-{}", part.key()),
                tr(part.label()).to_string(),
                t.part == part,
                Action::TexturesPart { part },
            )
        })
        .collect();
    let summary = match t.part {
        Part::Conflicts => {
            let n = t.pairs().len();
            match n {
                0 => tr("No two active mods share a texture").to_string(),
                n => crate::tr_n!(
                    n,
                    "{} pair of active mods share textures; the later one's is used",
                    "{} pairs of active mods share textures; the later one's is used"
                ),
            }
        }
        Part::Dds => {
            let rows = t.rows();
            let total: usize = rows.iter().map(|r| r.sum.textures).sum();
            let have = total - rows.iter().map(|r| r.sum.not_converted()).sum::<usize>();
            tr!(
                "{} of {} textures have a DDS",
                thousands(have),
                thousands(total)
            )
        }
    };
    let stopped = t.scan.as_ref().is_some_and(|s| s.stopped).then(|| {
        Badge::new(tr("Stopped early"))
            .variant(BadgeVariant::Warning)
            .build(k)
    });
    let running = t.progress_said().map(|said| {
        row()
            .gap(8.0)
            .center_y()
            .child(
                text(said)
                    .key("textures-progress")
                    .role("status")
                    .font(k.ty.small_medium)
                    .color(k.c.text_accent)
                    .truncate(),
            )
            .child(stop_button(k))
    });
    row()
        .key("textures-header")
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(tabs("textures-parts", tr("Textures"), parts, k))
        .child(
            text(summary)
                .key("textures-summary")
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .children(stopped)
        .child(el().grow(1.0))
        .children(running)
        .child(read_button(s, k))
}

/// What the last job said went wrong, or what waits to be confirmed.
fn problem(s: &App, k: &Kit) -> Option<El> {
    let t = &s.textures;
    if let Some(ask) = t.ask {
        return Some(confirm(s, ask, k));
    }
    let said = t.problem.clone()?;
    Some(
        row()
            .key("textures-problem")
            .role("alert")
            .w_full()
            .px(12.0)
            .py(8.0)
            .gap(8.0)
            .center_y()
            .fill(k.c.danger.bg)
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.danger.border)
            .child(icon(&lucide::CIRCLE_ALERT, 14.0).color(k.c.danger.fg))
            .child(
                text(said)
                    .font(k.ty.small_medium)
                    .color(k.c.danger.fg)
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
            ),
    )
}

/// RimStack's confirmation: what will change, the first file, Cancel, and the deed.
fn confirm(s: &App, ask: Ask, k: &Kit) -> El {
    let t = &s.textures;
    let rows = t.rows();
    let (said, first, deed, danger) = match ask {
        Ask::RemoveAll => {
            let made: usize = rows.iter().map(|r| r.made()).sum();
            let mods = rows.iter().filter(|r| r.made() > 0).count();
            (
                crate::tr_count!(
                    made,
                    "Delete {} DDS file made by RimHub or RimStack ({})? The PNG files stay, and they can be converted again.",
                    "Delete {} DDS files made by RimHub or RimStack ({})? The PNG files stay, and they can be converted again.",
                    thousands(made),
                    crate::tr_n!(mods, "{} mod", "{} mods")
                ),
                None,
                tr("Delete them"),
                true,
            )
        }
        Ask::SetAside => {
            let found = t.found.as_ref();
            let n = found.map_or(0, |f| f.files());
            (
                crate::tr_n!(
                    n,
                    "Set {} DDS file aside? Each is renamed to .dds.rimstack-bad inside its own mod's folder, so the game loads the mod's own texture instead.",
                    "Set {} DDS files aside? Each is renamed to .dds.rimstack-bad inside its own mod's folder, so the game loads the mod's own texture instead."
                ),
                found
                    .and_then(|f| f.first_file())
                    .map(|p| p.display().to_string()),
                tr("Set aside"),
                false,
            )
        }
        Ask::DeleteSpare => {
            let found = t.found.as_ref();
            let n = found.map_or(0, |f| f.files());
            (
                crate::tr_n!(
                    n,
                    "Delete {} DDS file? Each shows the same picture as the PNG beside it, which stays, and the game makes its own copy from the PNG. Steam brings a mod's files back when it updates or checks the mod.",
                    "Delete {} DDS files? Each shows the same picture as the PNG beside it, which stays, and the game makes its own copy from the PNG. Steam brings a mod's files back when it updates or checks the mod."
                ),
                found
                    .and_then(|f| f.first_file())
                    .map(|p| p.display().to_string()),
                tr("Delete them"),
                true,
            )
        }
    };
    let tone = match danger {
        true => &k.c.danger,
        false => &k.c.warning,
    };
    row()
        .key("textures-confirm")
        .role("alertdialog")
        .label(said.clone())
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .fill(tone.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], tone.border)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(said).font(k.ty.small_medium).color(tone.fg).wrap())
                .children(first.map(|f| {
                    text(tr!("The first of them: {}", f))
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_muted)
                        .truncate()
                })),
        )
        .child(
            Button::new(tr("Cancel"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::TexturesCancelAsk))
                .build(k)
                .key("textures-confirm-cancel"),
        )
        .child(
            Button::new(deed)
                .variant(if danger {
                    ButtonVariant::Danger
                } else {
                    ButtonVariant::Warning
                })
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::TexturesConfirm))
                .build(k)
                .key("textures-confirm-do"),
        )
}

fn thousands(n: usize) -> String {
    super::logs::thousands(n)
}

/// A mod's place in the load order, from 1.
fn place(s: &App, uid: u32) -> Option<usize> {
    s.mods
        .list(crate::model::Side::Active)
        .iter()
        .position(|&u| u == uid)
        .map(|at| at + 1)
}

fn name(s: &App, uid: u32) -> String {
    s.mods.get(uid).map_or(String::new(), |m| m.name.clone())
}

// ---------------------------------------------------------------------------------------------
// Conflicts.

fn line_key(line: Line) -> String {
    match line {
        Line::Pair(p) => format!("textures-pair-{p}"),
        Line::Texture(p, t) => format!("textures-texture-{p}-{t}"),
    }
}

fn conflicts(s: &App, k: &Kit) -> El {
    let t = &s.textures;
    if t.pairs().is_empty() {
        return empty::state(
            "textures-no-conflicts",
            &lucide::CHECK,
            tr("No two active mods ship the same texture"),
            Some(tr("When two do, the game uses the one from the mod that loads later. They'd be listed here, side by side.")),
            k,
        )
        .child(
            Button::new(tr("Show DDS files"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::TexturesPart { part: Part::Dds }))
                .build(k)
                .key("textures-to-dds"),
        );
    }
    row()
        .key("textures-conflicts")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(pair_list(s, k))
        .child(compare(s, k))
}

fn pair_list(s: &App, k: &Kit) -> El {
    let t = &s.textures;
    let mut input = TextInput::new(&t.filter)
        .placeholder(tr("Filter textures and mods"))
        .label(tr("Filter the conflicting textures by name or mod"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .on_edit(|s: &mut App| &mut s.textures.filter)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.textures.filter.text.clone();
            act(s, Action::TexturesFilter { text });
        });
    if !t.filter.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::TexturesFilter {
                    text: String::new(),
                },
            )
        });
    }
    let n = t.lines.len();
    let kit = k.clone();
    let rows = col()
        .key("textures-line-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((t.revision, s.settings.prefs.language.as_deref()))
        .virtual_rows(
            n,
            LINE,
            |s: &App, i| {
                Cow::Owned(
                    s.textures
                        .lines
                        .get(i)
                        .map_or_else(|| format!("textures-none-{i}"), |l| line_key(*l)),
                )
            },
            move |s: &App, i| match s.textures.lines.get(i) {
                Some(&Line::Pair(p)) => pair_row(s, p, &kit),
                Some(&Line::Texture(p, at)) => texture_row(s, p, at, &kit),
                None => el().h(LINE),
            },
        );
    let list = match n {
        0 => col()
            .key("textures-filtered-out")
            .w_full()
            .grow(1.0)
            .center()
            .gap(10.0)
            .padding(16.0)
            .child(
                text(crate::tr!(
                    "No texture or mod's name holds {}",
                    format!("{:?}", t.filter.text)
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
                            Action::TexturesFilter {
                                text: String::new(),
                            },
                        )
                    })
                    .build(k)
                    .key("textures-clear-filter"),
            ),
        _ => col()
            .key("textures-lines")
            .role("listbox")
            .label(tr("Pairs of mods sharing textures"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(rows)
            .scroll_bar(k),
    };
    col()
        .key("textures-pairs-side")
        .w_frac(0.36)
        .min_w(260.0)
        .max_w(420.0)
        .h_full()
        .min_h(0.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], k.c.border_weak)
        .child(
            row()
                .w_full()
                .padding(8.0)
                .child(input.build(k).key("textures-filter").grow(1.0).min_w(0.0)),
        )
        .child(list)
}

fn pair_row(s: &App, p: usize, k: &Kit) -> El {
    let t = &s.textures;
    let Some(pair) = t.pairs().get(p) else {
        return el().h(LINE);
    };
    let open = t.pair == Some(p);
    let (earlier, later) = (name(s, pair.earlier), name(s, pair.later));
    let n = pair.textures.len();
    let kept = pair.kept_earlier();
    let mut under = tr!("over {}", earlier);
    if kept > 0 {
        under += &tr!(" · {} kept from it", kept);
    }
    let (first, then) = (format!("#{}", pair.earlier), format!("#{}", pair.later));
    let mut r = row()
        .key(format!("textures-pair-{p}"))
        .role("option")
        .label(format!(
            "{}, {}",
            tr!("{} over {}", later, earlier),
            crate::tr_n!(n, "{} texture", "{} textures")
        ))
        .a11y_selected(open)
        .expanded(open)
        .w_full()
        .h(LINE)
        .pl(8.0)
        .pr(12.0)
        .gap(6.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            icon(
                if open {
                    &lucide::CHEVRON_UP
                } else {
                    &lucide::LAYERS
                },
                14.0,
            )
            .color(k.c.icon_faint),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(later)
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong)
                        .truncate(),
                )
                .child(
                    text(under)
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .truncate(),
                ),
        )
        .child(
            text(n.to_string())
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        )
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::TexturesPair {
                    first: first.clone(),
                    then: then.clone(),
                },
            )
        });
    if !open {
        r = r.hover(k.c.hover);
    }
    r
}

fn texture_row(s: &App, p: usize, at: usize, k: &Kit) -> El {
    let sf = surfaces();
    let t = &s.textures;
    let Some(shared) = t.pairs().get(p).and_then(|pair| pair.textures.get(at)) else {
        return el().h(LINE);
    };
    let picked = t.pair == Some(p) && t.texture == Some(at);
    let badge = shared.keeps_earlier().then(|| {
        Badge::new(tr("Earlier kept"))
            .variant(BadgeVariant::Warning)
            .build(k)
    });
    let texture = shared.name.clone();
    let mut r = row()
        .key(format!("textures-texture-{p}-{at}"))
        .role("option")
        .label(match shared.keeps_earlier() {
            true => tr!("{}, the earlier mod's is kept", shared.name),
            false => shared.name.clone(),
        })
        .a11y_selected(picked)
        .w_full()
        .h(LINE)
        .pl(30.0)
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(shared.file().to_string())
                        .font(k.ty.small_medium)
                        .color(if picked {
                            k.c.text_strong
                        } else {
                            k.c.text_base
                        })
                        .truncate(),
                )
                .child(
                    text(shared.folder().to_string())
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint)
                        .truncate(),
                ),
        )
        .children(badge)
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::TexturesSelect {
                    texture: texture.clone(),
                },
            )
        });
    r = match picked {
        true => r.fill(sf.chosen),
        false => r.hover(k.c.hover),
    };
    r
}

/// The picked texture from both mods, which is used, and buttons to use the other.
fn compare(s: &App, k: &Kit) -> El {
    let sf = surfaces();
    let t = &s.textures;
    let side = col()
        .key("textures-compare")
        .role("region")
        .label(tr("The picked texture from both mods"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(sf.panel);
    let (Some(pair), Some(shared)) = (t.chosen_pair(), t.chosen()) else {
        return side.child(empty::state(
            "textures-none-picked",
            &lucide::IMAGE,
            tr("Pick a texture"),
            Some(tr("Both mods' versions show here, side by side.")),
            k,
        ));
    };
    let looks = Look::ALL
        .into_iter()
        .map(|look| {
            (
                format!("textures-look-{}", look.key()),
                tr(look.label()).to_string(),
                t.look == look,
                Action::TexturesLook { look },
            )
        })
        .collect();
    let top = row()
        .key("textures-compare-bar")
        .w_full()
        .h(40.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .child(
            text(shared.name.clone())
                .key("textures-texture-name")
                .font(k.ty.ui_medium)
                .color(k.c.text_strong)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(el().grow(1.0))
        .child(tabs("textures-looks", tr("Show"), looks, k));
    let middle = match t.look {
        Look::SideBySide => row()
            .key("textures-sides")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(12.0)
            .px(14.0)
            .pb(10.0)
            .child(side_card(s, pair, shared, true, k))
            .child(side_card(s, pair, shared, false, k)),
        Look::Difference => difference(s, pair, k),
        Look::Wipe => wipe(s, pair, shared, k),
    };
    side.child(top)
        .child(view_bar(s, k))
        .child(middle)
        .child(pair_actions(s, pair, k))
}

/// One mod's version: where it loads, whether it's used, the picture, its size, and a button
/// to use it.
fn side_card(s: &App, pair: &Pair, shared: &Shared, earlier: bool, k: &Kit) -> El {
    let uid = if earlier { pair.earlier } else { pair.later };
    let used = match earlier {
        true => shared.keeps_earlier(),
        false => !shared.keeps_earlier(),
    };
    let hidden = if earlier {
        shared.earlier_hidden
    } else {
        shared.later_hidden
    };
    let at = place(s, uid).map_or(String::new(), |n| format!(" · #{n}"));
    let order = match earlier {
        true => tr!("Loads first{}", at),
        false => tr!("Loads later{}", at),
    };
    let status = match (used, hidden) {
        (true, _) => Badge::new(tr("Used")).variant(BadgeVariant::Success),
        (false, true) => Badge::new(tr("Set aside")).variant(BadgeVariant::Neutral),
        (false, false) => Badge::new(tr("Not used")).variant(BadgeVariant::Neutral),
    };
    let pixels = source_picture(s, pair, shared, earlier)
        .and_then(|pixels| s.textures.framed(&pixels, None));
    let which = if earlier { "earlier" } else { "later" };
    let picture = match pixels {
        Some(pixels) => picture_view(
            s,
            format!("textures-picture-{which}"),
            tr!("{} from {}", shared.name, name(s, uid)),
            &pixels,
        ),
        None => missing_picture(
            format!("textures-picture-{which}"),
            tr("Preview unavailable"),
            k,
        ),
    };
    let (bytes, size) = match earlier {
        true => (shared.earlier_bytes, shared.earlier_size),
        false => (shared.later_bytes, shared.later_size),
    };
    let mut facts = Vec::new();
    if let Some((w, h)) = size {
        facts.push(format!("{w}×{h}"));
    }
    if bytes > 0 {
        facts.push(bytes_said(bytes));
    }
    let from = if earlier { Keep::Earlier } else { Keep::Later };
    let key_hint = if earlier { "1" } else { "2" };
    col()
        .key(format!("textures-side-{which}"))
        .grow(1.0)
        .w_frac(0.5)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(order)
                                .font(k.ty.text_xsmall)
                                .color(k.c.text_muted),
                        )
                        .child(
                            text(name(s, uid))
                                .font(k.ty.small_medium)
                                .color(k.c.text_strong)
                                .truncate(),
                        ),
                )
                .child(status.build(k)),
        )
        .child(picture)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(facts.join(" · "))
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    Button::new(tr!("Use this ({})", key_hint))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(used || s.textures.is_running())
                        .on_press(move |s: &mut App| {
                            act(s, Action::TexturesKeep { from, all: false })
                        })
                        .build(k)
                        .key(format!("textures-use-{which}"))
                        .help(match earlier {
                            true => tr("Use the earlier mod's: the later one's file is renamed (set aside), so it can be put back"),
                            false => tr("Use the later mod's, as the game does by itself: its file is put back"),
                        }),
                ),
        )
}

fn source_picture(s: &App, pair: &Pair, shared: &Shared, earlier: bool) -> Option<rune::Pixels> {
    if s.textures.made_up() {
        let uid = if earlier { pair.earlier } else { pair.later };
        Some(s.textures.made_up_picture(uid, &shared.name))
    } else {
        s.textures
            .preview_images
            .get(&shared.on_disk(earlier), crate::textures::PICTURE)
    }
}

/// A framed picture of the comparison: the wheel zooms it around the pointer in every look, and
/// a drag pans it once zoomed in (or, in the slider, moves the divider when grabbed near it).
fn picture_view(
    s: &App,
    key: impl Into<String>,
    label: impl Into<String>,
    pixels: &rune::Pixels,
) -> El {
    let key = key.into();
    let (w, h) = pixels.size();
    let aspect = w as f32 / h.max(1) as f32;
    let zoomed = s.textures.view.zoom > 1.0;
    let wipe = key == WIPE_PICTURE;
    let picture = el()
        .key(key.clone())
        .role("img")
        .label(label.into())
        .w_full()
        .grow(1.0)
        .min_h(80.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(surfaces().well)
        .padding(PICTURE_PAD)
        .pixels_fit(pixels, rune::SurfaceFit::Fit)
        .on_wheel(move |s: &mut App, e: WheelEvent, tx: &mut Tx| {
            wheel_zoom(s, e, tx, key.clone(), aspect)
        });
    let picture = match (wipe, zoomed) {
        (_, true) => picture.cursor(rune::Cursor::Grab),
        (true, false) => picture.cursor(rune::Cursor::ResizeColumn),
        (false, false) => return picture,
    };
    picture.on_drag(move |s: &mut App, d: &mut Drag, _| {
        if d.cancelled() || aspect <= 0.0 {
            return;
        }
        let [left, _, width, height] = fitted(d.w, d.h, aspect);
        if d.phase == Phase::Down {
            // Grabbing near the divider (or anywhere, with nothing to pan) moves it.
            let divider = left + s.textures.view.split * width;
            let near = (d.start_x - divider).abs() <= DIVIDER_GRAB;
            d.data = if wipe && (near || s.textures.view.zoom <= 1.0) {
                1.0
            } else {
                0.0
            };
            if d.data == 0.0 {
                return;
            }
        }
        if d.data == 1.0 {
            let at = ((d.x - left) / width).clamp(0.0, 1.0);
            if at != s.textures.view.split {
                act(s, Action::TexturesSplit { at });
            }
            return;
        }
        let [last_x, last_y] = d.data_xy();
        d.set_data_xy([d.dx, d.dy]);
        let (x, y) = ((d.dx - last_x) / width, (d.dy - last_y) / height);
        if x != 0.0 || y != 0.0 {
            act(s, Action::TexturesPan { x, y });
        }
    })
}

const WIPE_PICTURE: &str = "textures-wipe-picture";

/// The well's padding around a picture, which the pointer maths must leave out.
const PICTURE_PAD: f32 = 8.0;

/// How near the divider, in points, a press grabs it rather than panning.
const DIVIDER_GRAB: f32 = 14.0;

/// Where a picture of `aspect` sits when fitted into a `w` × `h` well: left, top, width, height.
fn fitted(w: f32, h: f32, aspect: f32) -> [f32; 4] {
    let (room_w, room_h) = (
        (w - 2.0 * PICTURE_PAD).max(1.0),
        (h - 2.0 * PICTURE_PAD).max(1.0),
    );
    let height = room_h.min(room_w / aspect).max(1.0);
    let width = (height * aspect).max(1.0);
    [
        PICTURE_PAD + (room_w - width) / 2.0,
        PICTURE_PAD + (room_h - height) / 2.0,
        width,
        height,
    ]
}

/// Zooms by the wheel's travel, around the spot under the pointer. The well's size isn't in the
/// event, so it's read from the laid-out element once the event is handled.
fn wheel_zoom(s: &mut App, e: WheelEvent, tx: &mut Tx, key: String, aspect: f32) -> bool {
    let along = if e.dy.abs() >= e.dx.abs() { e.dy } else { e.dx };
    if along == 0.0 || aspect <= 0.0 {
        return true;
    }
    // Wheel up (content moving down) zooms in; a notch of a mouse wheel is about 1.3×.
    let scale = s.textures.view.zoom * (along * 0.004).clamp(-1.0, 1.0).exp2();
    let (x, y) = (e.x, e.y);
    tx.read_elements(move |s: &mut App, elements, _| {
        let around = elements
            .iter()
            .find(|el| el.key.as_deref() == Some(key.as_str()))
            .map(|el| {
                let [left, top, width, height] = fitted(el.rect[2], el.rect[3], aspect);
                [(x - left) / width, (y - top) / height]
            });
        act(s, Action::TexturesZoom { scale, around });
    });
    true
}

/// Zoom, the slider's divider, a reset, and what the pointer does.
fn view_bar(s: &App, k: &Kit) -> El {
    let view = s.textures.view;
    let wipe = s.textures.look == Look::Wipe;
    let hint = match (wipe, view.zoom > 1.0) {
        (true, true) => tr("Drag the line to compare, elsewhere to pan · scroll to zoom"),
        (true, false) => tr("Drag across the picture to move the line · scroll to zoom"),
        (false, true) => tr("Drag the picture to pan · scroll to zoom"),
        (false, false) => tr("Scroll over a picture to zoom in"),
    };
    row()
        .key("textures-view-bar")
        .w_full()
        .px(14.0)
        .pb(8.0)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(
            Slider::new("textures-zoom", view.zoom)
                .range(1.0..=crate::textures::MOST_ZOOM)
                .step(0.25)
                .width(110.0)
                .label(tr("Zoom"))
                .value_text(format!("{:.2}×", view.zoom))
                .control_size(ControlSize::Small)
                .on_change(|s: &mut App, scale, _| {
                    act(
                        s,
                        Action::TexturesZoom {
                            scale,
                            around: None,
                        },
                    )
                })
                .build(k),
        )
        .children(wipe.then(|| {
            Slider::new("textures-split", view.split)
                .label(tr("Divider"))
                .value_text(tr!("{}% earlier", format!("{:.0}", view.split * 100.0)))
                .width(110.0)
                .control_size(ControlSize::Small)
                .on_change(|s: &mut App, at, _| act(s, Action::TexturesSplit { at }))
                .build(k)
        }))
        .child(
            Button::new(tr("Reset view"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(view == crate::textures::TextureView::default())
                .on_press(|s: &mut App| act(s, Action::TexturesResetView))
                .build(k)
                .key("textures-reset-view")
                .help(tr(
                    "Show the whole picture, with the slider's line in the middle",
                )),
        )
        .child(
            text(hint)
                .key("textures-view-hint")
                .font(k.ty.text_xsmall)
                .color(k.c.text_muted)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
}

fn missing_picture(key: impl Into<String>, message: &str, k: &Kit) -> El {
    col()
        .key(key.into())
        .w_full()
        .grow(1.0)
        .min_h(80.0)
        .radius(6.0)
        .fill(surfaces().well)
        .center()
        .child(text(message).font(k.ty.small).color(k.c.text_faint))
}

/// Both versions in one picture, the earlier mod's left of a line that a drag moves.
fn wipe(s: &App, pair: &Pair, shared: &Shared, k: &Kit) -> El {
    let earlier = source_picture(s, pair, shared, true);
    let later = source_picture(s, pair, shared, false);
    let line = k.c.border_focus;
    let enc = |c: f32| (rune::color::srgb_encode(c) * 255.0).round() as u8;
    let line = [enc(line.r), enc(line.g), enc(line.b), 255];
    let picture = match (earlier, later) {
        (Some(first), Some(last)) => match s.textures.framed(&last, Some((&first, line))) {
            Some(pixels) => picture_view(
                s,
                WIPE_PICTURE,
                crate::tr!(
                    "{} from {} left of the line, {} right of it",
                    shared.name,
                    name(s, pair.earlier),
                    name(s, pair.later)
                ),
                &pixels,
            ),
            None => missing_picture(WIPE_PICTURE, tr("Loading previews…"), k),
        },
        _ => missing_picture(WIPE_PICTURE, tr("Preview unavailable"), k),
    };
    let side = |uid: u32, earlier: bool| {
        let used = match earlier {
            true => shared.keeps_earlier(),
            false => !shared.keeps_earlier(),
        };
        let said = match earlier {
            true => format!("◀ {}", name(s, uid)),
            false => format!("{} ▶", name(s, uid)),
        };
        row()
            .gap(6.0)
            .center_y()
            .min_w(0.0)
            .shrink()
            .child(
                text(said)
                    .min_w(0.0)
                    .shrink()
                    .truncate()
                    .font(k.ty.small)
                    .color(k.c.text_base),
            )
            .children(used.then(|| {
                Badge::new(tr("Used"))
                    .variant(BadgeVariant::Success)
                    .build(k)
            }))
    };
    col()
        .key("textures-wipe")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0)
        .px(14.0)
        .pb(10.0)
        .child(picture)
        .child(
            row()
                .key("textures-wipe-names")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(side(pair.earlier, true))
                .child(el().grow(1.0))
                .child(side(pair.later, false)),
        )
}

fn difference(s: &App, pair: &Pair, k: &Kit) -> El {
    let sf = surfaces();
    let t = &s.textures;
    let (picture, said, bad) = match &t.difference {
        Some((_, Ok(d))) => {
            let said = match d.differing {
                0 => tr("The two pictures are the same").to_string(),
                n => crate::tr!(
                    "{} of {} pixels differ ({}%), shown as in {}{}",
                    thousands(n as usize),
                    thousands(d.total as usize),
                    format!("{:.1}", 100.0 * n as f64 / d.total.max(1) as f64),
                    name(s, pair.later),
                    if d.stretched {
                        tr("; the two are different sizes, so the first was stretched")
                    } else {
                        ""
                    }
                ),
            };
            (t.framed(&d.pixels, None), said, false)
        }
        Some((_, Err(why))) => (None, why.clone(), true),
        None => (None, tr("Working out the difference…").to_string(), false),
    };
    col()
        .key("textures-difference")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .px(14.0)
        .pb(10.0)
        .child(match picture {
            Some(pixels) => picture_view(
                s,
                "textures-difference-picture",
                tr("The pixels that differ"),
                &pixels,
            ),
            None => el()
                .w_full()
                .grow(1.0)
                .min_h(80.0)
                .radius(6.0)
                .fill(sf.well),
        })
        .child(
            text(said)
                .key("textures-difference-said")
                .font(k.ty.small)
                .color(if bad { k.c.danger.fg } else { k.c.text_muted })
                .wrap(),
        )
}

/// Every texture of the pair from one side, and the keys.
fn pair_actions(s: &App, pair: &Pair, k: &Kit) -> El {
    let (earlier, later) = (name(s, pair.earlier), name(s, pair.later));
    let kept = pair.kept_earlier();
    let n = pair.textures.len();
    let busy = s.textures.is_running();
    let all_earlier = Button::new(tr!("Use all {} of the earlier mod's", n))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(busy || kept == n)
        .on_press(|s: &mut App| {
            act(
                s,
                Action::TexturesKeep {
                    from: Keep::Earlier,
                    all: true,
                },
            )
        })
        .build(k)
        .key("textures-use-all-earlier")
        .help(tr!(
            "Sets aside {}'s copies of these textures so {}'s are used; they can be put back",
            later,
            earlier
        ));
    let put_back = (kept > 0).then(|| {
        Button::new(tr!("Put back {} of the later mod's", kept))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .disabled(busy)
            .on_press(|s: &mut App| {
                act(
                    s,
                    Action::TexturesKeep {
                        from: Keep::Later,
                        all: true,
                    },
                )
            })
            .build(k)
            .key("textures-use-all-later")
            .help(tr!(
                "Puts {}'s textures back under their own names, as the game uses them by itself",
                later
            ))
    });
    row()
        .key("textures-pair-actions")
        .w_full()
        .min_h(40.0)
        .px(14.0)
        .py(6.0)
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_weak)
        .child(all_earlier)
        .children(put_back)
        .child(el().grow(1.0))
        .child(
            text(tr("↑ ↓ next texture · 1 2 use left or right"))
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint),
        )
}

// ---------------------------------------------------------------------------------------------
// DDS files.

fn megabytes(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    bytes_said(bytes)
}

/// The state most rows on show share, when more than half do: rows in it show no badge.
fn usual(rows: &[&DdsRow]) -> Option<State> {
    let mut counts: Vec<(State, usize)> = Vec::new();
    for r in rows {
        let state = r.state();
        match counts.iter_mut().find(|(s, _)| *s == state) {
            Some((_, n)) => *n += 1,
            None => counts.push((state, 1)),
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .filter(|(_, n)| n * 2 > rows.len())
        .map(|(s, _)| s)
}

fn dds(s: &App, k: &Kit) -> El {
    let t = &s.textures;
    let side = (t.picked_row().is_some() || t.found.is_some()).then(|| dds_side(s, k));
    row()
        .key("textures-dds")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(
            col()
                .key("textures-dds-main")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .child(dds_summary(s, k))
                .child(table_head(k))
                .child(dds_rows(s, k)),
        )
        .children(side)
}

fn dds_summary(s: &App, k: &Kit) -> El {
    let t = &s.textures;
    let rows = t.rows();
    let converts = t.converts();
    let busy = t.is_running();
    let total: usize = rows.iter().map(|r| r.sum.textures).sum();
    let have = total - rows.iter().map(|r| r.sum.not_converted()).sum::<usize>();
    let png: u64 = rows.iter().map(|r| r.sum.png_bytes).sum();
    let dds: u64 = rows.iter().map(|r| r.sum.dds_bytes).sum();
    let waiting = rows.iter().filter(|r| r.waits(converts)).count();
    let stale: usize = rows
        .iter()
        .filter(|r| !r.skipped)
        .map(|r| r.sum.out_of_date)
        .sum();
    let made = rows.iter().filter(|r| r.made() > 0).count();
    let mut chips = Vec::new();
    if png > 0 {
        chips.push(
            Badge::new(tr!("{} PNG → {} DDS", bytes_said(png), bytes_said(dds)))
                .variant(BadgeVariant::Neutral)
                .build(k)
                .key("textures-sizes"),
        );
    }
    if waiting > 0 {
        chips.push(
            Badge::new(crate::tr_n!(
                waiting,
                "{} mod to convert",
                "{} mods to convert"
            ))
            .variant(BadgeVariant::Warning)
            .build(k),
        );
    }
    if stale > 0 && converts {
        chips.push(
            Badge::new(tr!("{} out of date", thousands(stale)))
                .variant(BadgeVariant::Warning)
                .build(k),
        );
    }
    let mods_tabs = [(false, tr("Active mods")), (true, tr("All mods"))]
        .into_iter()
        .map(|(on, said)| {
            (
                format!("textures-mods-{}", if on { "all" } else { "active" }),
                said.to_string(),
                t.all_mods == on,
                Action::TexturesAllMods { on },
            )
        })
        .collect();
    let mut actions = row().w_full().gap(8.0).center_y().flex_wrap();
    if converts {
        actions = actions
            .child(
                Button::new(tr("Convert remaining"))
                    .variant(if waiting > 0 {
                        ButtonVariant::Submit
                    } else {
                        ButtonVariant::Neutral
                    })
                    .control_size(ControlSize::Small)
                    .disabled(busy || waiting == 0)
                    .on_press(|s: &mut App| act(s, Action::TexturesConvert { name: None }))
                    .build(k)
                    .key("textures-convert-all")
                    .help(tr("Writes a .dds beside each .png that has none, inside each mod's own folder. The .png files are not changed.")),
            )
            .child(
                Button::new(tr("Rebuild out of date"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(busy || stale == 0)
                    .on_press(|s: &mut App| act(s, Action::TexturesRebuild))
                    .build(k)
                    .key("textures-rebuild")
                    .help(tr("Converts again where the .png changed after its .dds was made.")),
            );
    } else {
        actions = actions.child(
            Button::new(tr("Find spare DDS files"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(busy)
                .on_press(|s: &mut App| act(s, Action::TexturesFindSpare))
                .build(k)
                .key("textures-find-spare")
                .help(tr("Decodes each DDS beside a PNG in the Workshop mods and finds those that show the same picture. From 1.7 the game makes its own from the PNG, so these only take room.")),
        );
    }
    actions = actions
        .child(
            Button::new(tr("Check all mods"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(busy)
                .on_press(|s: &mut App| act(s, Action::TexturesAudit))
                .build(k)
                .key("textures-audit")
                .help(tr("Reads the header of every DDS file in the installed mods and finds those the game can't read. From 1.7 it also finds those that hide a texture the mod packed in Assets.zip.")),
        )
        .children((made > 0).then(|| {
            Button::new(tr("Remove all converted…"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .disabled(busy)
                .on_press(|s: &mut App| {
                    act(
                        s,
                        Action::TexturesAsk {
                            ask: Ask::RemoveAll,
                        },
                    )
                })
                .build(k)
                .key("textures-remove-all")
                .help(tr("Deletes the .dds files RimHub or RimStack made, inside the mods' folders. Files they didn't make are not touched."))
        }))
        .child(el().grow(1.0))
        .child(tabs("textures-mods", tr("Mods"), mods_tabs, k));
    let progress =
        converts.then(|| {
            let part = if total > 0 {
                have as f32 / total as f32
            } else {
                0.0
            };
            row()
                .key("textures-have")
                .role("progressbar")
                .label(tr!("{} of {} textures have a DDS", have, total))
                .w_full()
                .h(6.0)
                .radius(3.0)
                .fill(k.c.layer_02)
                .child(el().w_frac(part.clamp(0.0, 1.0)).h_full().radius(3.0).fill(
                    if have == total {
                        k.c.success.fg
                    } else {
                        k.c.bg_accent
                    },
                ))
        });
    col()
        .key("textures-dds-summary")
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text(tr!("{} of {}", thousands(have), thousands(total)))
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong),
                )
                .child(
                    text(tr("textures have a DDS"))
                        .font(k.ty.small)
                        .color(k.c.text_muted),
                )
                .children(chips),
        )
        .children((!converts).then(|| {
            text(NO_CONVERSION)
                .key("textures-no-conversion")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap()
        }))
        .children(progress)
        .child(actions)
        .children(converts.then(|| {
            text(tr("BC7 with transparency, DXT1 without; with mipmaps"))
                .key("textures-quality")
                .help(tr("A .dds file is written beside each .png and the game loads it instead: quicker, and less memory. The .png is not changed. Steam may delete the .dds files when it updates a mod; they then show as not converted."))
                .font(k.ty.small)
                .color(k.c.text_faint)
                .w_full()
                .wrap()
        }))
}

fn cell(t: &str, w: f32, k: &Kit) -> El {
    row().w(w).child(el().grow(1.0)).child(
        text(t.to_owned())
            .font(k.ty.text_xsmall_medium)
            .color(k.c.text_faint),
    )
}

fn table_head(k: &Kit) -> El {
    row()
        .key("textures-table-head")
        .w_full()
        .h(24.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            text(tr("Mod"))
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(cell(tr("Textures"), COUNT_W, k))
        .child(cell("PNG", SIZE_W, k))
        .child(cell("DDS", DDS_W, k))
}

fn dds_rows(s: &App, k: &Kit) -> El {
    let t = &s.textures;
    let rows = t.rows();
    if rows.is_empty() {
        return empty::state(
            "textures-no-rows",
            &lucide::IMAGE,
            match t.all_mods {
                true => tr("No mod has textures"),
                false => tr("No active mod has textures"),
            },
            None,
            k,
        )
        .children((!t.all_mods).then(|| {
            Button::new(tr("Show every mod"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::TexturesAllMods { on: true }))
                .build(k)
                .key("textures-show-all-mods")
        }));
    }
    let n = rows.len();
    let kit = k.clone();
    col()
        .key("textures-rows")
        .role("listbox")
        .label(tr("Mods with textures"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("textures-row-list")
                .w_full()
                .growth(GrowthSpec::default())
                .virtual_rows_version((
                    t.revision.wrapping_add(u64::from(t.all_mods)),
                    s.settings.prefs.language.as_deref(),
                ))
                .virtual_rows(
                    n,
                    ROW,
                    |s: &App, i| {
                        Cow::Owned(s.textures.rows().get(i).map_or_else(
                            || format!("textures-none-{i}"),
                            |r| format!("textures-row-{}", r.uid),
                        ))
                    },
                    move |s: &App, i| {
                        let rows = s.textures.rows();
                        let usual = usual(&rows);
                        match rows.get(i) {
                            Some(r) => dds_row(s, r, usual, &kit),
                            None => el().h(ROW),
                        }
                    },
                ),
        )
        .scroll_bar(k)
}

fn dds_row(s: &App, r: &DdsRow, usual: Option<State>, k: &Kit) -> El {
    let sf = surfaces();
    let t = &s.textures;
    let converts = t.converts();
    let picked = t.picked == Some(r.uid);
    let quiet = r.settled() && !picked;
    let (ink, soft) = match quiet {
        true => (k.c.text_muted, k.c.text_faint),
        false => (k.c.text_base, k.c.text_muted),
    };
    let state = r.state();
    // "Not converted" is what the DDS column already says.
    let badge = (Some(state) != usual && state != State::NotConverted).then(|| {
        let variant = match state {
            State::Converted => BadgeVariant::Success,
            State::OutOfDate => BadgeVariant::Warning,
            _ => BadgeVariant::Neutral,
        };
        Badge::new(state.label()).variant(variant).build(k)
    });
    let dds = match (r.sum.dds_bytes > 0, converts) {
        (true, _) => megabytes(r.sum.dds_bytes),
        (false, true) => tr("Not converted").into(),
        (false, false) => String::new(),
    };
    let uid = r.uid;
    let number = |said: String, w: f32| {
        row()
            .w(w)
            .child(el().grow(1.0))
            .child(text(said).font(k.ty.small).color(soft))
    };
    let mut line = row()
        .key(format!("textures-row-{uid}"))
        .role("option")
        .label(format!(
            "{}, {}, {}",
            r.name,
            crate::tr_n!(r.sum.textures, "{} texture", "{} textures"),
            state.label()
        ))
        .a11y_selected(picked)
        .w_full()
        .h(ROW)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(r.name.clone())
                        .font(k.ty.ui)
                        .color(if picked { k.c.text_strong } else { ink })
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .children(badge),
        )
        .child(number(thousands(r.sum.textures), COUNT_W))
        .child(number(megabytes(r.sum.png_bytes), SIZE_W))
        .child(number(dds, DDS_W))
        .on_press(move |s: &mut App| {
            let picked = s.textures.picked == Some(uid);
            act(
                s,
                Action::TexturesPick {
                    name: (!picked).then(|| format!("#{uid}")),
                },
            )
        });
    line = match picked {
        true => line.fill(sf.chosen),
        false => line.hover(k.c.hover),
    };
    line
}

/// The picked mod's facts and actions, then what a check or a search for spare files found.
fn dds_side(s: &App, k: &Kit) -> El {
    let sf = surfaces();
    let t = &s.textures;
    let mut side = col()
        .key("textures-dds-side")
        .role("region")
        .label(tr("The picked mod's textures"))
        .w_frac(0.32)
        .min_w(260.0)
        .max_w(360.0)
        .h_full()
        .min_h(0.0)
        .padding(14.0)
        .gap(6.0)
        .fill(sf.panel)
        .border_sides([0.0, 0.0, 0.0, 1.0], k.c.border_weak);
    if let Some(r) = t.picked_row() {
        side = side.child(picked_mod(s, r, k));
    }
    if t.found.is_some() {
        side = side.child(found(s, k).grow(1.0).min_h(0.0));
    }
    side
}

fn heading(t: &str, k: &Kit) -> El {
    text(t.to_owned())
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
        .pt(6.0)
        .wrap()
}

fn picked_mod(s: &App, r: &DdsRow, k: &Kit) -> El {
    let t = &s.textures;
    let converts = t.converts();
    let busy = t.is_running();
    let files = |n: usize| crate::tr_n!(n, "{} file", "{} files");
    let mut made = files(r.made());
    if r.sum.made_bytes > 0 {
        made += &format!(", {}", bytes_said(r.sum.made_bytes));
    }
    let facts = [
        (tr("Made by RimHub or RimStack"), made, false),
        (tr("Not made by them"), files(r.sum.shipped), false),
        (
            tr("Source PNG changed since"),
            files(r.sum.out_of_date),
            r.sum.out_of_date > 0,
        ),
        (tr("No DDS yet"), files(r.sum.not_converted()), false),
    ];
    let mut about = format!(
        "{}, {}",
        crate::tr_n!(r.sum.textures, "{} texture", "{} textures"),
        r.state().label().to_lowercase()
    );
    if !r.active {
        about += tr(", not active");
    }
    let uid = r.uid;
    let skipped = r.skipped;
    let mut buttons = row().w_full().gap(6.0).pt(6.0).flex_wrap();
    if converts {
        buttons = buttons.child(
            Button::new(if r.sum.out_of_date > 0 {
                tr("Rebuild")
            } else {
                tr("Convert")
            })
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .disabled(busy || r.sum.not_converted() + r.sum.out_of_date == 0)
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::TexturesConvert {
                        name: Some(format!("#{uid}")),
                    },
                )
            })
            .build(k)
            .key("textures-picked-convert"),
        );
    }
    buttons = buttons.child(
        Button::new(tr("Remove converted"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .disabled(busy || r.made() == 0)
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::TexturesRemove {
                        name: format!("#{uid}"),
                    },
                )
            })
            .build(k)
            .key("textures-picked-remove")
            .help(tr("Deletes only the .dds files RimHub or RimStack made that haven't changed since; they can be converted again")),
    );
    if converts {
        buttons = buttons.child(
            Button::new(if skipped {
                tr("Stop skipping")
            } else {
                tr("Skip this mod")
            })
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .disabled(busy)
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::TexturesSkip {
                        name: format!("#{uid}"),
                        on: !skipped,
                    },
                )
            })
            .build(k)
            .key("textures-picked-skip")
            .help(tr("Leaves this mod out of Convert remaining")),
        );
    }
    let facts = facts.into_iter().fold(
        col().key("textures-picked-facts").w_full().gap(2.0),
        |c, (label, value, warn)| {
            c.child(
                row()
                    .w_full()
                    .h(22.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(label)
                            .font(k.ty.small)
                            .color(if warn { k.c.warning.fg } else { k.c.text_base })
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(text(value).font(k.ty.small).color(k.c.text_muted)),
            )
        },
    );
    col()
        .key("textures-picked")
        .w_full()
        .gap(4.0)
        .child(
            text(r.name.clone())
                .key("textures-picked-name")
                .font(k.ty.body_medium)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(text(about).font(k.ty.small).color(k.c.text_muted).wrap())
        .child(heading(tr("CONVERTED FILES"), k))
        .child(facts)
        .child(buttons)
}

/// What a check or a search for spare files found, by mod, each folded until opened.
fn found(s: &App, k: &Kit) -> El {
    let t = &s.textures;
    let Some(f) = &t.found else {
        return el();
    };
    let busy = t.is_running();
    let (title, deed) = match f.kind {
        FoundKind::Refused => (
            tr("ALL MODS: DDS FILES TO SET ASIDE"),
            Button::new(tr("Set all aside…"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(busy)
                .on_press(|s: &mut App| act(s, Action::TexturesAsk { ask: Ask::SetAside }))
                .build(k)
                .key("textures-set-aside")
                .help(tr("Renames each to .dds.rimstack-bad, so the game loads the mod's own texture instead.")),
        ),
        FoundKind::Spare => (
            tr("WORKSHOP MODS: DDS FILES THAT REPEAT THEIR PNG"),
            Button::new(tr("Delete them…"))
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Small)
                .disabled(busy)
                .on_press(|s: &mut App| {
                    act(
                        s,
                        Action::TexturesAsk {
                            ask: Ask::DeleteSpare,
                        },
                    )
                })
                .build(k)
                .key("textures-delete-spare"),
        ),
    };
    let n = f.files();
    let said = match (n, f.kind) {
        (0, _) => tr("None").to_string(),
        (n, FoundKind::Spare) => format!(
            "{}, {}",
            crate::tr_n!(n, "{} file", "{} files"),
            bytes_said(f.bytes())
        ),
        (n, FoundKind::Refused) => crate::tr_n!(n, "{} file", "{} files"),
    };
    let lines = f.lines();
    let count = lines.len();
    let kit = k.clone();
    let list = col()
        .key("textures-found-rows")
        .role("tree")
        .label(tr("Files found"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("textures-found-list")
                .w_full()
                .growth(GrowthSpec::default())
                .virtual_rows_version((f.revision, s.settings.prefs.language.as_deref()))
                .virtual_rows(
                    count,
                    FILE,
                    |s: &App, i| {
                        let line = s
                            .textures
                            .found
                            .as_ref()
                            .and_then(|f| f.lines().get(i).copied());
                        Cow::Owned(match line {
                            Some(FoundLine::Group(g)) => format!("textures-found-{g}"),
                            Some(FoundLine::Item(g, i)) => format!("textures-found-{g}-{i}"),
                            None => format!("textures-found-none-{i}"),
                        })
                    },
                    move |s: &App, i| {
                        let line = s
                            .textures
                            .found
                            .as_ref()
                            .and_then(|f| f.lines().get(i).copied());
                        match line {
                            Some(line) => found_line(s, line, &kit),
                            None => el().h(FILE),
                        }
                    },
                ),
        )
        .scroll_bar(k);
    col()
        .key("textures-found")
        .w_full()
        .gap(6.0)
        .child(heading(title, k))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    text(said)
                        .key("textures-found-said")
                        .font(k.ty.small_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .children((n > 0).then_some(deed))
                .child(
                    Button::new(tr("Close"))
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| act(s, Action::TexturesCloseFound))
                        .build(k)
                        .key("textures-found-close"),
                ),
        )
        .child(list)
}

fn found_line(s: &App, line: FoundLine, k: &Kit) -> El {
    let Some(f) = &s.textures.found else {
        return el().h(FILE);
    };
    match line {
        FoundLine::Group(g) => {
            let group = &f.groups[g];
            let open = f.open.contains(&g);
            let n = group.items.len();
            let mut counted = crate::tr_n!(n, "{} file", "{} files");
            if let Some(bytes) = group.bytes {
                counted += &format!(", {}", bytes_said(bytes));
            }
            row()
                .key(format!("textures-found-{g}"))
                .role("treeitem")
                .label(tr!("{}, {}", group.name, counted))
                .expanded(open)
                .w_full()
                .h(FILE)
                .px(4.0)
                .gap(6.0)
                .radius(4.0)
                .center_y()
                .hover(k.c.hover)
                .child(
                    icon(
                        if open {
                            &lucide::CHEVRON_UP
                        } else {
                            &lucide::FOLDER
                        },
                        13.0,
                    )
                    .color(k.c.icon_faint),
                )
                .child(
                    text(group.name.clone())
                        .font(k.ty.small_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(text(counted).font(k.ty.text_xsmall).color(k.c.text_muted))
                .on_press(move |s: &mut App| act(s, Action::TexturesFold { group: g }))
        }
        FoundLine::Item(g, i) => {
            let item = &f.groups[g].items[i];
            row()
                .key(format!("textures-found-{g}-{i}"))
                .role("treeitem")
                .label(format!("{}, {}", item.shown, item.note))
                .w_full()
                .h(FILE)
                .pl(24.0)
                .pr(4.0)
                .gap(8.0)
                .center_y()
                .child(
                    // The file's name: the folders above it are in its label and tooltip.
                    text(
                        item.shown
                            .rsplit('/')
                            .next()
                            .unwrap_or(&item.shown)
                            .to_string(),
                    )
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(110.0)
                    .truncate(),
                )
                .child(
                    text(item.note.clone())
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint)
                        .shrink()
                        .min_w(0.0)
                        .max_w(190.0)
                        .truncate(),
                )
                .help(format!("{}: {}", item.shown, item.note))
        }
    }
}
