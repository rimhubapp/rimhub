//! The Textures screen, in Atlas: its header and parts (Conflicts | Replaces the game's | DDS
//! files), then the chosen part.
//!
//! - Conflicts: the pairs of active mods that ship the same texture on the left, the picked
//!   pair's textures under it, and the picked texture from both mods on the right. The two
//!   pictures are inspected in step (one zoom and one pan for both), with their pixels and sizes,
//!   which mod wins by load order, the conflict path, and the buttons that choose which one the
//!   game uses.
//! - Replaces the game's: each active mod's textures that replace one of the game's own, grouped
//!   by mod and folder, beside the game's picture and the mod's in the same looks, with buttons to
//!   keep either and a Boost opacity toggle for faint ones. Before 1.7 it says it needs 1.7.
//! - DDS files: RimStack's table of every mod's textures (count, PNG and DDS sizes, state), what
//!   can be done to all of them above it, and the picked mod, or what a check found, beside it.
//!
//! The logic is in `crate::textures`; this only builds actions. Every list is `virtual_rows` of
//! one fixed height. On a narrow window the two halves stack instead of sitting side by side.

use crate::language::tr;
use crate::tr;
use std::borrow::Cow;

use rimstack_core::mods::textures::State;
use rune::{Drag, El, GrowthSpec, Phase, ScrollSpec, Tx, WheelEvent, col, el, icon, row, text};
use rune_kit::{ControlSize, Kit, ScrollBar, Slider, TextInput};

use super::atlas::{self, Kind, Tone};
use super::{act, lucide};
use crate::app::{Action, App};
use crate::textures::{
    Ask, DdsRow, FoundKind, FoundLine, Keep, Line, Look, NO_CONVERSION, Pair, Part, ReplaceLine,
    Replaced, Shared, bytes_said,
};

/// A conflicts row: a pair, or one of its textures.
const LINE: f32 = 56.0;
/// A folder row in the Replaces tree: one line, so it stays compact beside the texture rows.
const REPLACE_FOLDER: f32 = 30.0;
/// A DDS table row.
const ROW: f32 = 56.0;
/// A found file's row, and a found group's.
const FILE: f32 = 40.0;
/// The DDS table's number columns.
const COUNT_W: f32 = 72.0;
const SIZE_W: f32 = 84.0;
const DDS_W: f32 = 104.0;
/// The pairs list's height, and the picked mod's, when the window is too narrow for them beside
/// the picture or the table.
const STACKED_PAIRS: f32 = 240.0;
const STACKED_SIDE: f32 = 320.0;

/// The panel header's count (only shown when Textures shares a screen with other panels).
pub fn count(s: &App) -> Option<String> {
    let t = &s.textures;
    let scan = t.scan.as_ref()?;
    Some(match t.part {
        Part::Conflicts => {
            let n = scan.pairs.len();
            crate::tr_n!(n, "{} pair", "{} pairs")
        }
        Part::Replaces => {
            let n = scan.replaces.len();
            crate::tr_n!(n, "{} texture", "{} textures")
        }
        Part::Dds => {
            let n = scan.rows.len();
            crate::tr_n!(n, "{} mod", "{} mods")
        }
    })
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
        Part::Replaces => {
            let t = &s.textures;
            let Some(at) = t.replace_picked else {
                return false;
            };
            let Some(line) = t
                .replace_lines
                .iter()
                .find(|line| matches!(line, ReplaceLine::Texture { at: a, .. } if *a == at))
            else {
                return false;
            };
            tx.scroll_center_unless_visible_in_instant(
                "textures-replace-lines",
                replace_line_key(line),
            );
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

/// Keys on the Textures screen. Conflicts and Replaces: Up/Down step through the textures, 1
/// and 2 use the left or the right one (the game's or the mod's), Ctrl+F filters. DDS: Up/Down
/// pick a mod. Text fields keep their own keys.
pub fn on_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if ev.is_command('f') && matches!(s.textures.part, Part::Conflicts | Part::Replaces) {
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
        Key::Text(ref t)
            if matches!(s.textures.part, Part::Conflicts | Part::Replaces)
                && (t == "1" || t == "2") =>
        {
            let from = if t == "1" { Keep::Earlier } else { Keep::Later };
            act(s, Action::TexturesKeep { from, all: false });
            return true;
        }
        _ => return false,
    };
    match s.textures.part {
        Part::Conflicts | Part::Replaces => act(s, Action::TexturesStep { by }),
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
    let page = atlas::page("textures").child(header(s));
    if t.scan.is_none() {
        let state = match t.progress_said() {
            Some(said) => atlas::empty(
                "textures-empty",
                &lucide::IMAGE,
                said,
                String::new(),
                Some(stop_button()),
            ),
            None => atlas::empty(
                "textures-empty",
                &lucide::IMAGE,
                tr("The textures aren't read yet"),
                tr(
                    "Every mod's textures are counted, and the ones two active mods both ship are found.",
                ),
                Some(read_button(s, Kind::Primary)),
            ),
        };
        return page.child(state.grow(1.0));
    }
    let narrow = atlas::narrow(s);
    let main = match t.part {
        Part::Conflicts => conflicts(s, k, narrow),
        Part::Replaces => replaces(s, k, narrow),
        Part::Dds => dds(s, k, narrow),
    };
    page.child(toolbar(s))
        .children(problem(s, k))
        .child(main.grow(1.0).min_h(0.0))
}

fn header(s: &App) -> El {
    let actions = match s.textures.scan.is_some() {
        true => vec![read_button(s, Kind::Secondary)],
        false => Vec::new(),
    };
    atlas::header(
        s,
        "textures",
        tr("Textures"),
        Some(
            tr("Where two active mods ship the same texture, the game's textures mods replace, and the DDS files each mod has")
                .into(),
        ),
        actions,
    )
}

fn read_button(s: &App, kind: Kind) -> El {
    atlas::when(
        atlas::button(
            "textures-read",
            tr("Read again"),
            kind,
            Some(&lucide::REFRESH),
        )
        .help(tr(
            "Count every mod's textures again, after mods changed outside RimHub",
        )),
        !s.textures.is_running(),
        |s: &mut App| act(s, Action::TexturesRead),
    )
}

fn stop_button() -> El {
    atlas::button(
        "textures-stop",
        tr("Stop"),
        Kind::Secondary,
        Some(&lucide::X),
    )
    .on_press(|s: &mut App| act(s, Action::TexturesStop))
    .help(tr(
        "Stops after the current mod; what is already done is kept",
    ))
}

/// The part tabs, the summary of what's on show, and the job running.
fn toolbar(s: &App) -> El {
    let t = &s.textures;
    let parts = Part::ALL
        .into_iter()
        .map(|part| {
            atlas::tab(
                &format!("textures-part-{}", part.key()),
                tr(part.label()),
                t.part == part,
            )
            .on_press(move |s: &mut App| act(s, Action::TexturesPart { part }))
        })
        .collect::<Vec<El>>();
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
        Part::Replaces => {
            if t.converts() {
                tr("Needs RimWorld 1.7 to compare the game's textures").to_string()
            } else {
                let n = t.replacements().len();
                match n {
                    0 => tr("No active mod replaces a game texture").to_string(),
                    n => crate::tr_n!(
                        n,
                        "{} texture replaces the game's",
                        "{} textures replace the game's"
                    ),
                }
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
    let stopped = t
        .scan
        .as_ref()
        .is_some_and(|scan| scan.stopped)
        .then(|| atlas::pill("textures-stopped", Tone::Warning, tr("Stopped early")));
    let running = t.progress_said().map(|said| {
        row()
            .gap(8.0)
            .center_y()
            .child(atlas::status("textures-progress", Tone::Accent, said).role("status"))
            .child(stop_button())
    });
    row()
        .key("textures-toolbar")
        .w_full()
        .px(atlas::gutter(s))
        .pb(10.0)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(atlas::tabs("textures-parts", tr("Textures"), parts))
        .child(
            atlas::meta(summary)
                .key("textures-summary")
                .min_w(0.0)
                .shrink(),
        )
        .children(stopped)
        .child(el().grow(1.0))
        .children(running)
}

/// What the last job said went wrong, or what waits to be confirmed.
fn problem(s: &App, k: &Kit) -> Option<El> {
    let t = &s.textures;
    if let Some(ask) = t.ask {
        return Some(confirm(s, ask, k));
    }
    let said = t.problem.clone()?;
    let tokens = atlas::t();
    Some(
        row()
            .key("textures-problem")
            .role("alert")
            .w_full()
            .px(atlas::gutter(s))
            .py(10.0)
            .gap(10.0)
            .center_y()
            .fill(tokens.error.alpha(0.10))
            .border_sides([0.0, 0.0, 1.0, 0.0], tokens.error.alpha(0.45))
            .child(icon(&lucide::CIRCLE_ALERT, 16.0).color(tokens.error))
            .child(
                text(said)
                    .font(k.ty.small_medium)
                    .color(tokens.ink)
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
            ),
    )
}

/// RimStack's confirmation: what will change, the first file, Cancel, and the deed.
fn confirm(s: &App, ask: Ask, k: &Kit) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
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
        true => tokens.error,
        false => tokens.warn,
    };
    row()
        .key("textures-confirm")
        .role("alertdialog")
        .label(said.clone())
        .w_full()
        .px(atlas::gutter(s))
        .py(10.0)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .fill(tone.alpha(0.10))
        .border_sides([0.0, 0.0, 1.0, 0.0], tone.alpha(0.45))
        .child(icon(&lucide::ALERT, 16.0).color(tone))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(said).font(k.ty.small_medium).color(tokens.ink).wrap())
                .children(first.map(|f| {
                    text(tr!("The first of them: {}", f))
                        .font(k.ty.text_xsmall)
                        .color(tokens.sub)
                        .truncate()
                })),
        )
        .child(
            atlas::button("textures-confirm-cancel", tr("Cancel"), Kind::Quiet, None)
                .on_press(|s: &mut App| act(s, Action::TexturesCancelAsk)),
        )
        .child(
            atlas::button(
                "textures-confirm-do",
                deed,
                if danger {
                    Kind::Danger
                } else {
                    Kind::Secondary
                },
                None,
            )
            .on_press(|s: &mut App| act(s, Action::TexturesConfirm)),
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

fn conflicts(s: &App, k: &Kit, narrow: bool) -> El {
    let t = &s.textures;
    if t.pairs().is_empty() {
        return atlas::empty(
            "textures-no-conflicts",
            &lucide::CHECK,
            tr("No two active mods ship the same texture"),
            tr("When two do, the game uses the one from the mod that loads later. They'd be listed here, side by side."),
            Some(
                atlas::button(
                    "textures-to-dds",
                    tr("Show DDS files"),
                    Kind::Secondary,
                    None,
                )
                .on_press(|s: &mut App| act(s, Action::TexturesPart { part: Part::Dds })),
            ),
        )
        .grow(1.0);
    }
    let pairs = pair_list(s, k, narrow);
    match narrow {
        true => col()
            .key("textures-conflicts")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(pairs)
            .child(compare(s, k, true)),
        false => row()
            .key("textures-conflicts")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(pairs)
            .child(compare(s, k, false)),
    }
}

fn pair_list(s: &App, k: &Kit, narrow: bool) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
    let mut input = TextInput::new(&t.filter)
        .placeholder(tr("Filter textures and mods"))
        .label(tr("Filter the conflicting textures by name or mod"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .height(atlas::control_height())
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
                Some(&Line::Pair(p)) => pair_row(s, p),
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
            .gap(12.0)
            .padding(16.0)
            .child(
                text(crate::tr!(
                    "No texture or mod's name holds {}",
                    format!("{:?}", t.filter.text)
                ))
                .font(k.ty.ui)
                .color(tokens.sub)
                .wrap(),
            )
            .child(
                atlas::button(
                    "textures-clear-filter",
                    tr("Clear filter"),
                    Kind::Secondary,
                    None,
                )
                .on_press(|s: &mut App| {
                    act(
                        s,
                        Action::TexturesFilter {
                            text: String::new(),
                        },
                    )
                }),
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
    let frame = col().key("textures-pairs-side").min_w(0.0).min_h(0.0);
    let frame = match narrow {
        true => frame
            .w_full()
            .h(STACKED_PAIRS)
            .border_sides([0.0, 0.0, 1.0, 0.0], tokens.line),
        false => frame
            .w_frac(0.36)
            .min_w(260.0)
            .max_w(420.0)
            .h_full()
            .border_sides([0.0, 1.0, 0.0, 0.0], tokens.line),
    };
    frame
        .child(
            row()
                .w_full()
                .padding(12.0)
                .child(input.build(k).key("textures-filter").grow(1.0).min_w(0.0)),
        )
        .child(list)
}

fn pair_row(s: &App, p: usize) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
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
    let label = format!(
        "{}, {}",
        tr!("{} over {}", later, earlier),
        crate::tr_n!(n, "{} texture", "{} textures")
    );
    let (first, then) = (format!("#{}", pair.earlier), format!("#{}", pair.later));
    atlas::item(&format!("textures-pair-{p}"), label, open)
        .py(4.0)
        .child(
            icon(
                if open {
                    &lucide::CHEVRON_UP
                } else {
                    &lucide::LAYERS
                },
                14.0,
            )
            .color(tokens.faint),
        )
        .child(atlas::item_text(later, under))
        .child(atlas::meta(n.to_string()).key(format!("textures-pair-count-{p}")))
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::TexturesPair {
                    first: first.clone(),
                    then: then.clone(),
                },
            )
        })
}

fn texture_row(s: &App, p: usize, at: usize, k: &Kit) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
    let Some(shared) = t.pairs().get(p).and_then(|pair| pair.textures.get(at)) else {
        return el().h(LINE);
    };
    let picked = t.pair == Some(p) && t.texture == Some(at);
    let texture = shared.name.clone();
    let label = match shared.keeps_earlier() {
        true => tr!("{}, the earlier mod's is kept", shared.name),
        false => shared.name.clone(),
    };
    let mut r = atlas::item(&format!("textures-texture-{p}-{at}"), label, picked)
        .pl(36.0)
        .py(4.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(shared.file().to_string())
                        .font(k.ty.small_medium)
                        .color(if picked { tokens.ink } else { tokens.sub })
                        .truncate(),
                )
                .child(
                    text(shared.folder().to_string())
                        .font(k.ty.text_xsmall)
                        .color(tokens.faint)
                        .truncate(),
                ),
        );
    if shared.keeps_earlier() {
        r = r.child(atlas::pill(
            &format!("textures-kept-{p}-{at}"),
            Tone::Warning,
            tr("Earlier kept"),
        ));
    }
    r.on_press(move |s: &mut App| {
        act(
            s,
            Action::TexturesSelect {
                texture: texture.clone(),
            },
        )
    })
}

/// The picked texture from both mods: which one the game uses, the conflict path, the views,
/// and the buttons that use the other.
fn compare(s: &App, k: &Kit, stacked: bool) -> El {
    let t = &s.textures;
    let side = col()
        .key("textures-compare")
        .role("region")
        .label(tr("The picked texture from both mods"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0);
    let side = match stacked {
        true => side,
        false => side.h_full(),
    };
    let (Some(pair), Some(shared)) = (t.chosen_pair(), t.chosen()) else {
        return side.child(atlas::empty(
            "textures-none-picked",
            &lucide::IMAGE,
            tr("Pick a texture"),
            tr("Both mods' versions show here, side by side."),
            None,
        ));
    };
    let looks = Look::ALL
        .into_iter()
        .map(|look| {
            atlas::tab(
                &format!("textures-look-{}", look.key()),
                tr(look.label()),
                t.look == look,
            )
            .on_press(move |s: &mut App| act(s, Action::TexturesLook { look }))
        })
        .collect::<Vec<El>>();
    let winner = match shared.keeps_earlier() {
        true => name(s, pair.earlier),
        false => name(s, pair.later),
    };
    let top = row()
        .key("textures-compare-bar")
        .w_full()
        .px(atlas::gutter(s))
        .pt(12.0)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(
            atlas::heading("textures-texture-name", shared.name.clone())
                .min_w(0.0)
                .shrink(),
        )
        .child(el().grow(1.0))
        .child(atlas::tabs("textures-looks", tr("Show"), looks));
    let path = row()
        .w_full()
        .px(atlas::gutter(s))
        .gap(8.0)
        .center_y()
        .child(
            atlas::meta(tr!(
                "Conflict path: Textures/{}.png · {} wins by load order",
                shared.name,
                winner
            ))
            .key("textures-conflict-path")
            .min_w(0.0)
            .shrink(),
        );
    let middle = match t.look {
        Look::SideBySide => {
            let cards = [
                side_card(s, pair, shared, true, k),
                side_card(s, pair, shared, false, k),
            ];
            match stacked {
                true => col()
                    .key("textures-sides")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(12.0)
                    .px(atlas::gutter(s))
                    .pb(10.0)
                    .children(cards),
                false => row()
                    .key("textures-sides")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(12.0)
                    .px(atlas::gutter(s))
                    .pb(10.0)
                    .children(cards),
            }
        }
        Look::Difference => difference(s, pair, k),
        Look::Wipe => wipe(s, pair, shared, k),
    };
    // A short window (or a large UI scale) can't share its height with the pictures: they keep
    // a usable size and the column scrolls, so no button lands on another.
    if atlas::window().1 < 700.0 {
        return side.child(
            col()
                .key("textures-compare-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(top)
                .child(path)
                .child(view_bar(s, k))
                .child(
                    col()
                        .w_full()
                        .h(k.text_size(280.0))
                        .shrink_by(0.0)
                        .child(middle),
                )
                .child(pair_actions(s, pair)),
        );
    }
    side.child(top)
        .child(path)
        .child(view_bar(s, k))
        .child(middle)
        .child(pair_actions(s, pair))
}

/// One mod's version: where it loads, whether it wins, the picture, its size, and a button to
/// use it. Both cards read the same zoom and pan, so the two are inspected in step.
fn side_card(s: &App, pair: &Pair, shared: &Shared, earlier: bool, k: &Kit) -> El {
    let tokens = atlas::t();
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
    let which = if earlier { "earlier" } else { "later" };
    let at = place(s, uid).map_or(String::new(), |n| format!(" · #{n}"));
    let order = match earlier {
        true => tr!("Loads first{}", at),
        false => tr!("Loads later{}", at),
    };
    let status = match (used, hidden) {
        (true, _) => atlas::pill(&format!("textures-status-{which}"), Tone::Ready, tr("Used")),
        (false, true) => atlas::pill(
            &format!("textures-status-{which}"),
            Tone::Neutral,
            tr("Set aside"),
        ),
        (false, false) => atlas::pill(
            &format!("textures-status-{which}"),
            Tone::Neutral,
            tr("Not used"),
        ),
    };
    let pixels = source_picture(s, pair, shared, earlier)
        .and_then(|pixels| s.textures.framed(&pixels, None));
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
    let usable = !used && !s.textures.is_running();
    let help = match earlier {
        true => tr(
            "Use the earlier mod's: the later one's file is renamed (set aside), so it can be put back",
        ),
        false => tr("Use the later mod's, as the game does by itself: its file is put back"),
    };
    col()
        .key(format!("textures-side-{which}"))
        .grow(1.0)
        .w_frac(0.5)
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(atlas::label(order))
                        .child(
                            text(name(s, uid))
                                .font(k.ty.ui_medium)
                                .color(tokens.ink)
                                .truncate(),
                        ),
                )
                .child(status),
        )
        .child(picture)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text(facts.join(" · "))
                        .font(k.ty.text_xsmall)
                        .color(tokens.faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(atlas::when(
                    atlas::button(
                        &format!("textures-use-{which}"),
                        tr!("Use this ({})", key_hint),
                        Kind::Secondary,
                        None,
                    )
                    .help(help),
                    usable,
                    move |s: &mut App| act(s, Action::TexturesKeep { from, all: false }),
                )),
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
        .fill(atlas::t().well)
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

/// Zoom (shared by both pictures), the slider's divider, a reset, and what the pointer does.
fn view_bar(s: &App, k: &Kit) -> El {
    let view = s.textures.view;
    let wipe = s.textures.look == Look::Wipe;
    let hint = match (wipe, view.zoom > 1.0) {
        (true, true) => tr("Drag the line to compare, elsewhere to pan · scroll to zoom"),
        (true, false) => tr("Drag across the picture to move the line · scroll to zoom"),
        (false, true) => tr("Drag the picture to pan · scroll to zoom"),
        (false, false) => tr("Scroll to zoom. Both images stay aligned."),
    };
    row()
        .key("textures-view-bar")
        .w_full()
        .px(atlas::gutter(s))
        .pt(8.0)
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
                .control_size(ControlSize::Large)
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
                .control_size(ControlSize::Large)
                .on_change(|s: &mut App, at, _| act(s, Action::TexturesSplit { at }))
                .build(k)
        }))
        .child(atlas::when(
            atlas::button("textures-reset-view", tr("Reset view"), Kind::Quiet, None).help(tr(
                "Show the whole picture, with the slider's line in the middle",
            )),
            view != crate::textures::TextureView::default(),
            |s: &mut App| act(s, Action::TexturesResetView),
        ))
        .child(
            atlas::meta(hint)
                .key("textures-view-hint")
                .min_w(0.0)
                .shrink(),
        )
}

fn missing_picture(key: impl Into<String>, message: &str, k: &Kit) -> El {
    let tokens = atlas::t();
    col()
        .key(key.into())
        .w_full()
        .grow(1.0)
        .min_h(80.0)
        .radius(6.0)
        .fill(tokens.well)
        .center()
        .child(text(message).font(k.ty.small).color(tokens.faint))
}

/// Both versions in one picture, the earlier mod's left of a line that a drag moves.
fn wipe(s: &App, pair: &Pair, shared: &Shared, k: &Kit) -> El {
    let tokens = atlas::t();
    let earlier = source_picture(s, pair, shared, true);
    let later = source_picture(s, pair, shared, false);
    let line = tokens.focus;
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
                    .color(tokens.ink),
            )
            .children(used.then(|| {
                atlas::pill(
                    if earlier {
                        "textures-wipe-used-earlier"
                    } else {
                        "textures-wipe-used-later"
                    },
                    Tone::Ready,
                    tr("Used"),
                )
            }))
    };
    col()
        .key("textures-wipe")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .px(atlas::gutter(s))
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
    let t = &s.textures;
    let tokens = atlas::t();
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
        .px(atlas::gutter(s))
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
                .fill(tokens.well),
        })
        .child(
            text(said)
                .key("textures-difference-said")
                .font(k.ty.small)
                .color(if bad { tokens.error } else { tokens.sub })
                .wrap(),
        )
}

/// Every texture of the pair from one side, and the keys.
fn pair_actions(s: &App, pair: &Pair) -> El {
    let tokens = atlas::t();
    let (earlier, later) = (name(s, pair.earlier), name(s, pair.later));
    let kept = pair.kept_earlier();
    let n = pair.textures.len();
    let busy = s.textures.is_running();
    let all_earlier = atlas::when(
        atlas::button(
            "textures-use-all-earlier",
            tr!("Use all {} of the earlier mod's", n),
            Kind::Secondary,
            None,
        )
        .help(tr!(
            "Sets aside {}'s copies of these textures so {}'s are used; they can be put back",
            later,
            earlier
        )),
        !busy && kept != n,
        |s: &mut App| {
            act(
                s,
                Action::TexturesKeep {
                    from: Keep::Earlier,
                    all: true,
                },
            )
        },
    );
    let put_back = (kept > 0).then(|| {
        atlas::when(
            atlas::button(
                "textures-use-all-later",
                tr!("Put back {} of the later mod's", kept),
                Kind::Secondary,
                None,
            )
            .help(tr!(
                "Puts {}'s textures back under their own names, as the game uses them by itself",
                later
            )),
            !busy,
            |s: &mut App| {
                act(
                    s,
                    Action::TexturesKeep {
                        from: Keep::Later,
                        all: true,
                    },
                )
            },
        )
    });
    row()
        .key("textures-pair-actions")
        .w_full()
        .min_h(atlas::control_height() + 12.0)
        .px(atlas::gutter(s))
        .py(6.0)
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .border_sides([1.0, 0.0, 0.0, 0.0], tokens.line)
        .child(all_earlier)
        .children(put_back)
        .child(el().grow(1.0))
        .child(atlas::meta(tr("↑ ↓ next texture · 1 2 use left or right")).key("textures-keys"))
}

// ---------------------------------------------------------------------------------------------
// Replaces the game's.

fn replace_line_key(line: &ReplaceLine) -> String {
    match line {
        ReplaceLine::Mod { uid, .. } => format!("textures-replace-mod-{uid}"),
        ReplaceLine::Folder { uid, path, .. } => {
            format!("textures-replace-folder-{uid}-{}", path.replace('/', "-"))
        }
        ReplaceLine::Texture { at, .. } => format!("textures-replace-texture-{at}"),
    }
}

fn replaces(s: &App, k: &Kit, narrow: bool) -> El {
    let t = &s.textures;
    if t.converts() {
        return atlas::empty(
            "textures-replaces-needs-1-7",
            &lucide::IMAGE,
            tr("This needs RimWorld 1.7"),
            tr("Before 1.7 the game keeps its textures in its own files, so RimHub can't compare them with a mod's."),
            None,
        )
        .grow(1.0);
    }
    if t.replacements().is_empty() {
        return atlas::empty(
            "textures-replaces-empty",
            &lucide::CHECK,
            tr("No active mod replaces a game texture"),
            tr("When a mod ships its own version of a texture the game has, it's listed here beside the game's."),
            None,
        )
        .grow(1.0);
    }
    let list = replace_list(s, k, narrow);
    let compare = replace_compare(s, k, narrow);
    match narrow {
        true => col()
            .key("textures-replaces")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(list)
            .child(compare),
        false => row()
            .key("textures-replaces")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(list)
            .child(compare),
    }
}

fn replace_list(s: &App, k: &Kit, narrow: bool) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
    let mut input = TextInput::new(&t.filter)
        .placeholder(tr("Filter textures and mods"))
        .label(tr("Filter the game's replaced textures by name or mod"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .height(atlas::control_height())
        .on_edit(|s: &mut App| &mut s.textures.filter)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.textures.filter.text.clone();
            act(s, Action::TexturesFilter { text });
        });
    if !t.filter.text.is_empty() {
        input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::TexturesFilter {
                    text: String::new(),
                },
            )
        });
    }
    let n = t.replace_lines.len();
    let kit = k.clone();
    let version = (t.revision, s.settings.prefs.language.as_deref());
    let rows = col()
        .key("textures-replace-line-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version(version)
        .virtual_row_heights(|s: &App, i| match s.textures.replace_lines.get(i) {
            Some(ReplaceLine::Folder { .. }) => REPLACE_FOLDER,
            _ => LINE,
        })
        .virtual_row_heights_version(version)
        .virtual_rows(
            n,
            LINE,
            |s: &App, i| {
                Cow::Owned(
                    s.textures
                        .replace_lines
                        .get(i)
                        .map_or_else(|| format!("textures-replace-none-{i}"), replace_line_key),
                )
            },
            move |s: &App, i| match s.textures.replace_lines.get(i) {
                Some(line) => replace_row(s, line, &kit),
                None => el().h(LINE),
            },
        );
    let list = match n {
        0 => col()
            .key("textures-replace-filtered-out")
            .w_full()
            .grow(1.0)
            .center()
            .gap(12.0)
            .padding(16.0)
            .child(
                text(crate::tr!(
                    "No texture or mod's name holds {}",
                    format!("{:?}", t.filter.text)
                ))
                .font(k.ty.ui)
                .color(tokens.sub)
                .wrap(),
            )
            .child(
                atlas::button(
                    "textures-replace-clear-filter",
                    tr("Clear filter"),
                    Kind::Secondary,
                    None,
                )
                .on_press(|s: &mut App| {
                    act(
                        s,
                        Action::TexturesFilter {
                            text: String::new(),
                        },
                    )
                }),
            ),
        _ => col()
            .key("textures-replace-lines")
            .role("listbox")
            .label(tr("The game's textures replaced by mods"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(rows)
            .scroll_bar(k),
    };
    let frame = col().key("textures-replace-side").min_w(0.0).min_h(0.0);
    let frame = match narrow {
        true => frame
            .w_full()
            .h(STACKED_PAIRS)
            .border_sides([0.0, 0.0, 1.0, 0.0], tokens.line),
        false => frame
            .w_frac(0.36)
            .min_w(260.0)
            .max_w(420.0)
            .h_full()
            .border_sides([0.0, 1.0, 0.0, 0.0], tokens.line),
    };
    frame
        .child(
            row()
                .w_full()
                .padding(12.0)
                .child(input.build(k).key("textures-filter").grow(1.0).min_w(0.0)),
        )
        .child(list)
}

fn replace_row(s: &App, line: &ReplaceLine, k: &Kit) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
    match line {
        ReplaceLine::Mod { uid, textures } => {
            let count = crate::tr_n!(*textures, "{} texture", "{} textures");
            row()
                .key(replace_line_key(line))
                .role("heading")
                .label(format!("{}, {}", name(s, *uid), count))
                .w_full()
                .h(LINE)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .child(icon(&lucide::LAYERS, 14.0).color(tokens.faint))
                .child(
                    text(name(s, *uid))
                        .font(k.ty.small_medium)
                        .color(tokens.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(atlas::meta(count))
        }
        ReplaceLine::Folder {
            uid,
            path,
            name: folder,
            depth,
            textures,
            open,
        } => {
            let count = crate::tr_n!(*textures, "{} texture", "{} textures");
            let mod_id = format!("#{uid}");
            let folder_path = path.clone();
            row()
                .key(replace_line_key(line))
                .role("button")
                .label(format!("{folder}, {count}"))
                .w_full()
                .h(REPLACE_FOLDER)
                .pl(12.0 + *depth as f32 * 14.0)
                .pr(12.0)
                .gap(8.0)
                .center_y()
                .radius(k.radius.lg)
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .press_scale(0.98)
                .focus_ring(2.0, 2.0, tokens.focus)
                .hover_fill(tokens.hover)
                .press_fill(tokens.pressed)
                .child(
                    icon(
                        if *open {
                            &lucide::CHEVRON_DOWN
                        } else {
                            &lucide::CHEVRON_RIGHT
                        },
                        14.0,
                    )
                    .color(tokens.faint),
                )
                .child(icon(&lucide::FOLDER, 14.0).color(tokens.faint))
                .child(
                    text(folder.clone())
                        .font(k.ty.small_medium)
                        .color(tokens.sub)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(atlas::meta(count))
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::TexturesReplaceFold {
                            name: mod_id.clone(),
                            folder: folder_path.clone(),
                        },
                    )
                })
        }
        ReplaceLine::Texture { at, depth } => {
            let Some(repl) = t.replacements().get(*at) else {
                return el().h(LINE);
            };
            let picked = t.replace_picked == Some(*at);
            let mod_name = name(s, repl.uid);
            let game_used = t.game_used(repl);
            let losing = t.loses_to(repl);
            let label = match (game_used, repl.hidden, &losing) {
                (true, _, _) => tr!("{}, the game's is kept", repl.name),
                (false, true, _) => crate::tr!("{}, {}'s copy is set aside", repl.name, mod_name),
                (false, false, Some(winner)) => crate::tr!(
                    "{}, replaced by {} ({} loads later)",
                    repl.name,
                    mod_name,
                    name(s, winner.uid)
                ),
                (false, false, None) => tr!("{}, replaced by {}", repl.name, mod_name),
            };
            let texture = repl.name.clone();
            let uid = repl.uid;
            let mut row = atlas::item(&replace_line_key(line), label, picked)
                .pl(12.0 + *depth as f32 * 14.0)
                .py(4.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(repl.file().to_string())
                                .font(k.ty.small_medium)
                                .color(if picked { tokens.ink } else { tokens.sub })
                                .truncate(),
                        )
                        .child(
                            text(repl.folder().to_string())
                                .font(k.ty.text_xsmall)
                                .color(tokens.faint)
                                .truncate(),
                        ),
                );
            if game_used {
                row = row.child(atlas::pill(
                    &format!("textures-replace-kept-{at}"),
                    Tone::Warning,
                    tr("Game's kept"),
                ));
            } else if losing.is_some() {
                // Short, so the row keeps its path; the card says which mod wins.
                row = row.child(atlas::pill(
                    &format!("textures-replace-loser-{at}"),
                    Tone::Neutral,
                    tr("Not used"),
                ));
            } else if repl.hidden {
                row = row.child(atlas::pill(
                    &format!("textures-replace-aside-{at}"),
                    Tone::Neutral,
                    tr("Set aside"),
                ));
            }
            row.on_press(move |s: &mut App| {
                act(
                    s,
                    Action::TexturesReplacePick {
                        texture: texture.clone(),
                        name: Some(format!("#{uid}")),
                    },
                )
            })
        }
    }
}

fn replace_compare(s: &App, k: &Kit, stacked: bool) -> El {
    let t = &s.textures;
    let side = col()
        .key("textures-replace-compare")
        .role("region")
        .label(tr("The picked texture from the game and the mod"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0);
    let side = match stacked {
        true => side,
        false => side.h_full(),
    };
    let Some(repl) = t.picked_replacement() else {
        return side.child(atlas::empty(
            "textures-replace-none-picked",
            &lucide::IMAGE,
            tr("Pick a texture"),
            tr("The game's version and the mod's show here, side by side."),
            None,
        ));
    };
    let looks = Look::ALL
        .into_iter()
        .map(|look| {
            atlas::tab(
                &format!("textures-look-{}", look.key()),
                tr(look.label()),
                t.look == look,
            )
            .on_press(move |s: &mut App| act(s, Action::TexturesLook { look }))
        })
        .collect::<Vec<El>>();
    let top = row()
        .key("textures-replace-bar")
        .w_full()
        .px(atlas::gutter(s))
        .pt(12.0)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(
            atlas::heading("textures-replace-name", repl.name.clone())
                .min_w(0.0)
                .shrink(),
        )
        .child(el().grow(1.0))
        .child(atlas::tabs("textures-looks", tr("Show"), looks));
    let path = row()
        .w_full()
        .px(atlas::gutter(s))
        .gap(8.0)
        .center_y()
        .child(
            atlas::meta(tr!(
                "{} replaces the game's Textures/{}.png",
                name(s, repl.uid),
                repl.name
            ))
            .key("textures-replace-path")
            .min_w(0.0)
            .shrink(),
        );
    let middle = match t.look {
        Look::SideBySide => {
            let cards = [
                replace_card(s, repl, true, k),
                replace_card(s, repl, false, k),
            ];
            match stacked {
                true => col()
                    .key("textures-replace-sides")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(12.0)
                    .px(atlas::gutter(s))
                    .pb(10.0)
                    .children(cards),
                false => row()
                    .key("textures-replace-sides")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(12.0)
                    .px(atlas::gutter(s))
                    .pb(10.0)
                    .children(cards),
            }
        }
        Look::Difference => replace_difference(s, repl, k),
        Look::Wipe => replace_wipe(s, repl, k),
    };
    if atlas::window().1 < 700.0 {
        return side.child(
            col()
                .key("textures-replace-compare-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(top)
                .child(path)
                .child(view_bar(s, k))
                .child(
                    col()
                        .w_full()
                        .h(k.text_size(280.0))
                        .shrink_by(0.0)
                        .child(middle),
                )
                .child(replace_actions(s, repl)),
        );
    }
    side.child(top)
        .child(path)
        .child(view_bar(s, k))
        .child(middle)
        .child(replace_actions(s, repl))
}

fn replace_source_picture(s: &App, repl: &Replaced, earlier: bool) -> Option<rune::Pixels> {
    if s.textures.made_up() {
        return Some(
            s.textures
                .made_up_replaced_picture(repl, earlier, s.textures.boost),
        );
    }
    let prepared = s.textures.prepared_for(repl);
    let opacity = prepared.and_then(|p| match earlier {
        true => p.game_opacity.as_ref(),
        false => p.mod_opacity.as_ref(),
    });
    let raised = match (s.textures.boost, opacity.and_then(|o| o.raised.as_ref())) {
        (true, Some(path)) if !path.as_os_str().is_empty() => Some(path.clone()),
        _ => None,
    };
    let path = match (raised, earlier) {
        (Some(path), _) => path,
        (None, true) => prepared?.game_file.clone()?,
        (None, false) => repl.on_disk(),
    };
    s.textures
        .preview_images
        .get(&path, crate::textures::PICTURE)
}

fn replace_card(s: &App, repl: &Replaced, earlier: bool, k: &Kit) -> El {
    let tokens = atlas::t();
    let game_used = s.textures.game_used(repl);
    let used = match earlier {
        true => game_used,
        false => s.textures.replacement_used(repl),
    };
    let losing = match earlier {
        true => None,
        false if !used => s.textures.loses_to(repl),
        false => None,
    };
    let which = if earlier { "game" } else { "mod" };
    let order = match earlier {
        true => tr("The game's own").to_string(),
        false => match place(s, repl.uid) {
            Some(n) => tr!("Loads at #{}", n),
            None => tr("Replaces it").to_string(),
        },
    };
    let status = match (used, repl.hidden, losing) {
        (true, _, _) => atlas::pill(
            &format!("textures-replace-status-{which}"),
            Tone::Ready,
            tr("Used"),
        ),
        (false, _, Some(winner)) => atlas::pill(
            &format!("textures-replace-status-{which}"),
            Tone::Neutral,
            crate::tr!("Not used ({} loads later)", name(s, winner.uid)),
        ),
        (false, true, None) if !earlier => atlas::pill(
            &format!("textures-replace-status-{which}"),
            Tone::Neutral,
            tr("Set aside"),
        ),
        (false, _, None) => atlas::pill(
            &format!("textures-replace-status-{which}"),
            Tone::Neutral,
            tr("Not used"),
        ),
    };
    let pixels = replace_source_picture(s, repl, earlier)
        .and_then(|pixels| s.textures.framed(&pixels, None));
    let picture = match pixels {
        Some(pixels) => picture_view(
            s,
            format!("textures-replace-picture-{which}"),
            match earlier {
                true => tr!("{} from the game", repl.name),
                false => tr!("{} from {}", repl.name, name(s, repl.uid)),
            },
            &pixels,
        ),
        None => missing_picture(
            format!("textures-replace-picture-{which}"),
            match earlier && s.textures.preparing(repl) {
                true => tr("Loading the game's texture."),
                false => tr("Preview unavailable"),
            },
            k,
        ),
    };
    let prepared = s.textures.prepared_for(repl);
    let (bytes, size) = match earlier {
        true => (
            repl.game_bytes,
            prepared.and_then(|p| p.game_size).or(repl.game_size),
        ),
        false => (repl.bytes, repl.size),
    };
    let mut facts = Vec::new();
    if let Some((w, h)) = size {
        facts.push(format!("{w}x{h}"));
    }
    if bytes > 0 {
        facts.push(bytes_said(bytes));
    }
    let from = if earlier { Keep::Earlier } else { Keep::Later };
    let usable = !used && !s.textures.is_running();
    let (label, help, button_key) = match earlier {
        true => (
            tr("Keep the game's"),
            tr(
                "Uses the game's texture (1): the mod's file is renamed (set aside), so it can be put back",
            ),
            "textures-replace-keep-game",
        ),
        false => (
            tr("Keep the mod's"),
            tr("Uses the mod's texture (2): its file is put back under its own name"),
            "textures-replace-keep-mod",
        ),
    };
    let display = match earlier {
        true => tr("The game's texture").to_string(),
        false => name(s, repl.uid),
    };
    col()
        .key(format!("textures-replace-side-{which}"))
        .grow(1.0)
        .w_frac(0.5)
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(atlas::label(order))
                        .child(
                            text(display)
                                .font(k.ty.ui_medium)
                                .color(tokens.ink)
                                .truncate(),
                        ),
                )
                .child(status),
        )
        .child(picture)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text(facts.join(" - "))
                        .font(k.ty.text_xsmall)
                        .color(tokens.faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(atlas::when(
                    atlas::button(button_key, label, Kind::Secondary, None).help(help),
                    usable,
                    move |s: &mut App| act(s, Action::TexturesKeep { from, all: false }),
                )),
        )
}

fn replace_wipe(s: &App, repl: &Replaced, k: &Kit) -> El {
    let tokens = atlas::t();
    let earlier = replace_source_picture(s, repl, true);
    let later = replace_source_picture(s, repl, false);
    let line = tokens.focus;
    let enc = |c: f32| (rune::color::srgb_encode(c) * 255.0).round() as u8;
    let line = [enc(line.r), enc(line.g), enc(line.b), 255];
    let picture = match (earlier, later) {
        (Some(first), Some(last)) => match s.textures.framed(&last, Some((&first, line))) {
            Some(pixels) => picture_view(
                s,
                WIPE_PICTURE,
                crate::tr!(
                    "{} from the game left of the line, {} right of it",
                    repl.name,
                    name(s, repl.uid)
                ),
                &pixels,
            ),
            None => missing_picture(WIPE_PICTURE, tr("Loading previews."), k),
        },
        _ => missing_picture(WIPE_PICTURE, tr("Preview unavailable"), k),
    };
    let side = |said: String, used: bool, key: &str| {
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
                    .color(tokens.ink),
            )
            .children(used.then(|| atlas::pill(key, Tone::Ready, tr("Used"))))
    };
    let game_used = s.textures.game_used(repl);
    let mod_used = s.textures.replacement_used(repl);
    col()
        .key("textures-replace-wipe")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .px(atlas::gutter(s))
        .pb(10.0)
        .child(picture)
        .child(
            row()
                .key("textures-replace-wipe-names")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(side(
                    format!("? {}", tr("The game")),
                    game_used,
                    "textures-replace-wipe-used-game",
                ))
                .child(el().grow(1.0))
                .child(side(
                    format!("{} ?", name(s, repl.uid)),
                    mod_used,
                    "textures-replace-wipe-used-mod",
                )),
        )
}

fn replace_difference(s: &App, repl: &Replaced, k: &Kit) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
    let (picture, said, bad) = match &t.difference {
        Some((_, Ok(d))) => {
            let said = match d.differing {
                0 => tr("The two pictures are the same").to_string(),
                n => crate::tr!(
                    "{} of {} pixels differ ({}%), shown as in {}{}",
                    thousands(n as usize),
                    thousands(d.total as usize),
                    format!("{:.1}", 100.0 * n as f64 / d.total.max(1) as f64),
                    name(s, repl.uid),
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
        None => (None, tr("Working out the difference.").to_string(), false),
    };
    col()
        .key("textures-replace-difference")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .px(atlas::gutter(s))
        .pb(10.0)
        .child(match picture {
            Some(pixels) => picture_view(
                s,
                "textures-replace-difference-picture",
                tr("The pixels that differ"),
                &pixels,
            ),
            None => el()
                .w_full()
                .grow(1.0)
                .min_h(80.0)
                .radius(6.0)
                .fill(tokens.well),
        })
        .child(
            text(said)
                .key("textures-replace-difference-said")
                .font(k.ty.small)
                .color(if bad { tokens.error } else { tokens.sub })
                .wrap(),
        )
}

fn replace_actions(s: &App, repl: &Replaced) -> El {
    let tokens = atlas::t();
    let busy = s.textures.is_running();
    let all: Vec<&Replaced> = s
        .textures
        .replacements()
        .iter()
        .filter(|r| r.uid == repl.uid)
        .collect();
    let n = all.len();
    let kept = all.iter().filter(|r| s.textures.game_used(r)).count();
    let faint = s.textures.look != Look::Difference
        && s.textures.prepared_for(repl).is_some_and(|p| {
            p.game_opacity.as_ref().is_some_and(|o| o.raised.is_some())
                || p.mod_opacity.as_ref().is_some_and(|o| o.raised.is_some())
        });
    let all_game = atlas::when(
        atlas::button(
            "textures-replace-keep-all-game",
            tr("Keep the game's for all"),
            Kind::Secondary,
            None,
        )
        .help(tr!(
            "Sets aside all {} of {}'s copies of these textures; they can be put back",
            n,
            name(s, repl.uid)
        )),
        !busy && kept != n,
        |s: &mut App| {
            act(
                s,
                Action::TexturesKeep {
                    from: Keep::Earlier,
                    all: true,
                },
            )
        },
    );
    let put_back = (kept > 0).then(|| {
        atlas::when(
            atlas::button(
                "textures-replace-keep-all-mod",
                tr("Keep the mod's for all"),
                Kind::Secondary,
                None,
            )
            .help(tr!(
                "Puts {}'s textures back under their own names",
                name(s, repl.uid)
            )),
            !busy,
            |s: &mut App| {
                act(
                    s,
                    Action::TexturesKeep {
                        from: Keep::Later,
                        all: true,
                    },
                )
            },
        )
    });
    let boost = faint.then(|| {
        atlas::button(
            "textures-replace-boost",
            tr("Boost opacity"),
            match s.textures.boost {
                true => Kind::Primary,
                false => Kind::Secondary,
            },
            None,
        )
        .help(tr(
            "Shows faint textures at full strength. The files are not changed.",
        ))
        .on_press(|s: &mut App| {
            act(
                s,
                Action::TexturesBoost {
                    on: !s.textures.boost,
                },
            )
        })
    });
    row()
        .key("textures-replace-actions")
        .w_full()
        .min_h(atlas::control_height() + 12.0)
        .px(atlas::gutter(s))
        .py(6.0)
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .border_sides([1.0, 0.0, 0.0, 0.0], tokens.line)
        .child(all_game)
        .children(put_back)
        .child(el().grow(1.0))
        .child(atlas::meta(tr!(
            "Up and Down next texture - 1 2 keep the game's or the mod's"
        )))
        .children(boost)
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

fn dds(s: &App, k: &Kit, narrow: bool) -> El {
    let t = &s.textures;
    let side = (t.picked_row().is_some() || t.found.is_some()).then(|| dds_side(s, k, narrow));
    let main = col()
        .key("textures-dds-main")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(dds_summary(s))
        .child(table_head(k))
        .child(dds_rows(s, k));
    let main = match narrow {
        true => main,
        false => main.h_full(),
    };
    let base = match narrow {
        true => col(),
        false => row(),
    };
    base.key("textures-dds")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(main)
        .children(side)
}

fn dds_summary(s: &App) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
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
        chips.push(atlas::pill(
            "textures-sizes",
            Tone::Neutral,
            tr!("{} PNG → {} DDS", bytes_said(png), bytes_said(dds)),
        ));
    }
    if waiting > 0 {
        chips.push(atlas::pill(
            "textures-waiting",
            Tone::Warning,
            crate::tr_n!(waiting, "{} mod to convert", "{} mods to convert"),
        ));
    }
    if stale > 0 && converts {
        chips.push(atlas::pill(
            "textures-stale",
            Tone::Warning,
            tr!("{} out of date", thousands(stale)),
        ));
    }
    let mut actions = row().w_full().gap(8.0).center_y().flex_wrap();
    if converts {
        actions = actions
            .child(atlas::when(
                atlas::button(
                    "textures-convert-all",
                    tr("Convert remaining"),
                    match waiting {
                        0 => Kind::Secondary,
                        _ => Kind::Primary,
                    },
                    None,
                )
                .help(tr("Writes a .dds beside each .png that has none, inside each mod's own folder. The .png files are not changed.")),
                !busy && waiting > 0,
                |s: &mut App| act(s, Action::TexturesConvert { name: None }),
            ))
            .child(atlas::when(
                atlas::button(
                    "textures-rebuild",
                    tr("Rebuild out of date"),
                    Kind::Secondary,
                    None,
                )
                .help(tr("Converts again where the .png changed after its .dds was made.")),
                !busy && stale > 0,
                |s: &mut App| act(s, Action::TexturesRebuild),
            ));
    } else {
        actions = actions.child(atlas::when(
            atlas::button(
                "textures-find-spare",
                tr("Find spare DDS files"),
                Kind::Secondary,
                None,
            )
            .help(tr("Decodes each DDS beside a PNG in the Workshop mods and finds those that show the same picture. From 1.7 the game makes its own from the PNG, so these only take room.")),
            !busy,
            |s: &mut App| act(s, Action::TexturesFindSpare),
        ));
    }
    actions = actions.child(atlas::when(
        atlas::button(
            "textures-audit",
            tr("Check all mods"),
            Kind::Secondary,
            None,
        )
        .help(tr("Reads the header of every DDS file in the installed mods and finds those the game can't read. From 1.7 it also finds those that hide a texture the mod packed in Assets.zip.")),
        !busy,
        |s: &mut App| act(s, Action::TexturesAudit),
    ));
    if made > 0 {
        actions = actions.child(atlas::when(
            atlas::button(
                "textures-remove-all",
                tr("Remove all converted…"),
                Kind::Danger,
                None,
            )
            .help(tr("Deletes the .dds files RimHub or RimStack made, inside the mods' folders. Files they didn't make are not touched.")),
            !busy,
            |s: &mut App| {
                act(
                    s,
                    Action::TexturesAsk {
                        ask: Ask::RemoveAll,
                    },
                )
            },
        ));
    }
    actions = actions.child(el().grow(1.0)).child(atlas::tabs(
        "textures-mods",
        tr("Mods"),
        vec![
            atlas::tab("textures-mods-active", tr("Active mods"), !t.all_mods)
                .on_press(|s: &mut App| act(s, Action::TexturesAllMods { on: false })),
            atlas::tab("textures-mods-all", tr("All mods"), t.all_mods)
                .on_press(|s: &mut App| act(s, Action::TexturesAllMods { on: true })),
        ],
    ));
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
                .fill(tokens.ctl)
                .child(el().w_frac(part.clamp(0.0, 1.0)).h_full().radius(3.0).fill(
                    if have == total {
                        tokens.ready
                    } else {
                        tokens.accent
                    },
                ))
        });
    col()
        .key("textures-dds-summary")
        .w_full()
        .px(atlas::gutter(s))
        .pt(12.0)
        .pb(10.0)
        .gap(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], tokens.line)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .flex_wrap()
                .child(atlas::heading(
                    "textures-dds-count",
                    tr!(
                        "{} of {} textures have a DDS",
                        thousands(have),
                        thousands(total)
                    ),
                ))
                .children(chips),
        )
        .children((!converts).then(|| {
            atlas::meta(NO_CONVERSION)
                .key("textures-no-conversion")
                .w_full()
                .wrap()
        }))
        .children(progress)
        .child(actions)
        .children(converts.then(|| {
            atlas::meta(tr("BC7 with transparency, DXT1 without; with mipmaps"))
                .key("textures-quality")
                .help(tr("A .dds file is written beside each .png and the game loads it instead: quicker, and less memory. The .png is not changed. Steam may delete the .dds files when it updates a mod; they then show as not converted."))
                .w_full()
                .wrap()
        }))
}

fn cell(said: &str, w: f32, k: &Kit) -> El {
    row().w(w).child(el().grow(1.0)).child(
        text(said.to_owned())
            .font(k.ty.text_xsmall_medium)
            .color(atlas::t().faint),
    )
}

fn table_head(k: &Kit) -> El {
    row()
        .key("textures-table-head")
        .w_full()
        .h(28.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], atlas::t().line)
        .child(
            text(tr("Mod"))
                .font(k.ty.text_xsmall_medium)
                .color(atlas::t().faint)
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
        return atlas::empty(
            "textures-no-rows",
            &lucide::IMAGE,
            match t.all_mods {
                true => tr("No mod has textures"),
                false => tr("No active mod has textures"),
            },
            String::new(),
            (!t.all_mods).then(|| {
                atlas::button(
                    "textures-show-all-mods",
                    tr("Show every mod"),
                    Kind::Secondary,
                    None,
                )
                .on_press(|s: &mut App| act(s, Action::TexturesAllMods { on: true }))
            }),
        )
        .grow(1.0);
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
    let t = &s.textures;
    let tokens = atlas::t();
    let converts = t.converts();
    let picked = t.picked == Some(r.uid);
    let quiet = r.settled() && !picked;
    let (ink, soft) = match quiet {
        true => (tokens.sub, tokens.faint),
        false => (tokens.ink, tokens.sub),
    };
    let state = r.state();
    let badge = (Some(state) != usual && state != State::NotConverted).then(|| {
        let tone = match state {
            State::Converted => Tone::Ready,
            State::OutOfDate => Tone::Warning,
            _ => Tone::Neutral,
        };
        atlas::pill(&format!("textures-state-{}", r.uid), tone, state.label())
    });
    // "Not converted" is what the DDS column already says.
    let dds = match (r.sum.dds_bytes > 0, converts) {
        (true, _) => megabytes(r.sum.dds_bytes),
        (false, true) => tr("Not converted").into(),
        (false, false) => String::new(),
    };
    let uid = r.uid;
    let number = |said: String, w: f32| {
        row()
            .w(w)
            .justify_end()
            .child(text(said).font(k.ty.small).color(soft))
    };
    atlas::item(
        &format!("textures-row-{uid}"),
        format!(
            "{}, {}, {}",
            r.name,
            crate::tr_n!(r.sum.textures, "{} texture", "{} textures"),
            state.label()
        ),
        picked,
    )
    .py(4.0)
    .child(
        row()
            .grow(1.0)
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(
                text(r.name.clone())
                    .font(k.ty.ui)
                    .color(if picked { tokens.ink } else { ink })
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
    })
}

/// The picked mod's facts and actions, then what a check or a search for spare files found.
fn dds_side(s: &App, k: &Kit, narrow: bool) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
    let side = col()
        .key("textures-dds-side")
        .role("region")
        .label(tr("The picked mod's textures"))
        .min_h(0.0)
        .gap(12.0)
        .padding(16.0)
        .fill(tokens.raised);
    let side = match narrow {
        true => side
            .w_full()
            .h(STACKED_SIDE)
            .border_sides([0.0, 0.0, 1.0, 0.0], tokens.line),
        false => side
            .w_frac(0.32)
            .min_w(260.0)
            .max_w(360.0)
            .h_full()
            .border_sides([0.0, 0.0, 0.0, 1.0], tokens.line),
    };
    let side = match t.picked_row() {
        Some(r) => side.child(picked_mod(s, r, k)),
        None => side,
    };
    match t.found.is_some() {
        true => side.child(found(s, k).grow(1.0).min_h(0.0)),
        false => side,
    }
}

fn picked_mod(s: &App, r: &DdsRow, k: &Kit) -> El {
    let t = &s.textures;
    let tokens = atlas::t();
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
    let mut buttons = row().w_full().gap(8.0).pt(4.0).flex_wrap();
    if converts {
        let said = match r.sum.out_of_date > 0 {
            true => tr("Rebuild"),
            false => tr("Convert"),
        };
        buttons = buttons.child(atlas::when(
            atlas::button("textures-picked-convert", said, Kind::Secondary, None),
            !busy && r.sum.not_converted() + r.sum.out_of_date > 0,
            move |s: &mut App| {
                act(
                    s,
                    Action::TexturesConvert {
                        name: Some(format!("#{uid}")),
                    },
                )
            },
        ));
    }
    buttons = buttons.child(atlas::when(
        atlas::button(
            "textures-picked-remove",
            tr("Remove converted"),
            Kind::Secondary,
            None,
        )
        .help(tr("Deletes only the .dds files RimHub or RimStack made that haven't changed since; they can be converted again")),
        !busy && r.made() > 0,
        move |s: &mut App| {
            act(
                s,
                Action::TexturesRemove {
                    name: format!("#{uid}"),
                },
            )
        },
    ));
    if converts {
        let said = match skipped {
            true => tr("Stop skipping"),
            false => tr("Skip this mod"),
        };
        buttons = buttons.child(atlas::when(
            atlas::button("textures-picked-skip", said, Kind::Secondary, None)
                .help(tr("Leaves this mod out of Convert remaining")),
            !busy,
            move |s: &mut App| {
                act(
                    s,
                    Action::TexturesSkip {
                        name: format!("#{uid}"),
                        on: !skipped,
                    },
                )
            },
        ));
    }
    let facts = facts.into_iter().fold(
        col().key("textures-picked-facts").w_full().gap(2.0),
        |c, (label, value, warn)| {
            c.child(
                row()
                    .w_full()
                    .h(24.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(label)
                            .font(k.ty.small)
                            .color(if warn { tokens.warn } else { tokens.sub })
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(text(value).font(k.ty.small).color(tokens.sub)),
            )
        },
    );
    col()
        .key("textures-picked")
        .w_full()
        .gap(6.0)
        .child(
            atlas::heading("textures-picked-name", r.name.clone())
                .min_w(0.0)
                .shrink(),
        )
        .child(atlas::meta(about).min_w(0.0))
        .child(row().pt(8.0).child(atlas::label(tr("Converted files"))))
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
            tr("All mods: DDS files to set aside"),
            atlas::when(
                atlas::button(
                    "textures-set-aside",
                    tr("Set all aside…"),
                    Kind::Secondary,
                    None,
                )
                .help(tr("Renames each to .dds.rimstack-bad, so the game loads the mod's own texture instead.")),
                !busy,
                |s: &mut App| act(s, Action::TexturesAsk { ask: Ask::SetAside }),
            ),
        ),
        FoundKind::Spare => (
            tr("Workshop mods: DDS files that repeat their PNG"),
            atlas::when(
                atlas::button(
                    "textures-delete-spare",
                    tr("Delete them…"),
                    Kind::Danger,
                    None,
                ),
                !busy,
                |s: &mut App| {
                    act(
                        s,
                        Action::TexturesAsk {
                            ask: Ask::DeleteSpare,
                        },
                    )
                },
            ),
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
    let count = f.lines().len();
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
        .gap(8.0)
        .child(row().pt(8.0).child(atlas::label(title)))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    atlas::meta(said)
                        .key("textures-found-said")
                        .grow(1.0)
                        .min_w(0.0),
                )
                .children((n > 0).then_some(deed))
                .child(
                    atlas::button("textures-found-close", tr("Close"), Kind::Quiet, None)
                        .on_press(|s: &mut App| act(s, Action::TexturesCloseFound)),
                ),
        )
        .child(list)
}

fn found_line(s: &App, line: FoundLine, k: &Kit) -> El {
    let tokens = atlas::t();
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
            atlas::item(
                &format!("textures-found-{g}"),
                tr!("{}, {}", group.name, counted),
                open,
            )
            .min_h(FILE)
            .px(8.0)
            .gap(8.0)
            .child(
                icon(
                    if open {
                        &lucide::CHEVRON_UP
                    } else {
                        &lucide::FOLDER
                    },
                    14.0,
                )
                .color(tokens.faint),
            )
            .child(
                text(group.name.clone())
                    .font(k.ty.small_medium)
                    .color(tokens.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(atlas::meta(counted))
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
                .pl(28.0)
                .pr(8.0)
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
                    .color(tokens.ink)
                    .grow(1.0)
                    .min_w(110.0)
                    .truncate(),
                )
                .child(
                    text(item.note.clone())
                        .font(k.ty.text_xsmall)
                        .color(tokens.faint)
                        .shrink()
                        .min_w(0.0)
                        .max_w(190.0)
                        .truncate(),
                )
                .help(format!("{}: {}", item.shown, item.note))
        }
    }
}
