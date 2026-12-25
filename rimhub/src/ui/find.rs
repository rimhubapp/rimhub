//! The Find in files screen, in Atlas: the search and its scope across the top, then where to
//! look, the file types and the folders left out beside the matches (on a narrow window those
//! are a view of their own, with a button back to the results), the matches grouped by mod and
//! file with the lines around each, and the file around the selected match underneath.
//!
//! The results can run to tens of thousands of rows, so they're `virtual_rows` of fixed-height
//! rows in blocks of 32, keyed by the rows' revision, as the log is: landing a batch re-keys a few
//! hundred blocks, never every row.

use std::borrow::Cow;

use crate::language::tr;
use crate::{tr, tr_count, tr_n};

use rune::{El, GrowthSpec, Icon, KeyEvent, ScrollSpec, Span, Tx, col, el, icon, rich, row, text};
use rune_kit::{Badge, Checkbox, Kit, RadioItem, ScrollBar, TextInput};

use super::act;
use super::atlas::{self, Kind, Tone};
use super::lucide;
use crate::app::{Action, App};
use crate::find::{Place, RowRef, Shown, Switch};
use crate::logs::{LISTED_CHARS, cut};

/// A mod's heading, a file's row and a line of the results. Lines are dense on purpose: a code
/// line at 24 points is what a search result is.
const MOD: f32 = 44.0;
const FILE: f32 = 36.0;
const LINE: f32 = 24.0;
/// Rows in one virtual row of the results.
const BLOCK: usize = 32;
/// The side's width when the window has room for it beside the results.
const SIDE: f32 = 280.0;
/// The mods with matches listed at the side; the rest are counted.
const MODS_LISTED: usize = 200;

/// The panel header's count (only shown when the screen is split).
pub fn count(s: &App) -> Option<String> {
    let n = s.find.results.mods_found();
    (s.find.searched.is_some()).then(|| tr_n!(n, "{} mod", "{} mods"))
}

fn height(at: RowRef) -> f32 {
    match (at.is_mod(), at.is_file()) {
        (true, _) => MOD,
        (_, true) => FILE,
        _ => LINE,
    }
}

/// Brings the selected row, or the preview's marked line, into view; moves the caret into the
/// box after Ctrl+Shift+F. Runs from `poll`, which has the window's `Tx`.
pub fn reveal(s: &mut App, tx: &mut Tx) -> bool {
    let mut did = false;
    if std::mem::take(&mut s.find.focus) {
        tx.focus("find-query", true);
        did = true;
    }
    if std::mem::take(&mut s.find.reveal)
        && let Some(row) = s.find.current_row()
    {
        let key = format!("{}/find-row-{row}", block_key(s, row / BLOCK));
        tx.scroll_center_unless_visible_in_instant("find-rows", key);
        did = true;
    }
    if std::mem::take(&mut s.find.reveal_preview)
        && let Some(p) = &s.find.preview
        && let Some(at) = s.find.preview_line()
    {
        // A new file's preview always centres its line, so the lines after it show too.
        tx.scroll_center_in_instant(
            "find-preview-lines",
            format!("find-preview-line-{}", p.first_line + at),
        );
        did = true;
    }
    did
}

/// The screen's keys once nothing else claimed them: Up/Down step through matches, Left/Right
/// fold and unfold the selected match's file, Return opens it, Ctrl+C copies its line.
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if tx.text_focused() || s.find.rows.is_empty() {
        return false;
    }
    if ev.is_command('c') {
        super::lists::act_copying(s, Action::FindCopyLine, tx);
        return true;
    }
    match ev.key {
        Key::Up | Key::Down => {
            let by = if ev.key == Key::Up { -1 } else { 1 };
            act(s, Action::FindStep { by });
        }
        Key::Left | Key::Right => {
            let how = if ev.key == Key::Left { -1 } else { 1 };
            if let Some(row) = crate::find::fold_row(s, how) {
                act(s, Action::FindFold { row });
                s.find.reveal = true;
            }
        }
        Key::Enter => act(s, Action::FindOpenResult),
        _ => return false,
    }
    true
}

pub fn body(s: &App, k: &Kit) -> El {
    let narrow = atlas::narrow(s);
    let mut main = row().key("find-main").w_full().grow(1.0).min_h(0.0);
    if !narrow || s.find.side_open {
        main = main.child(side(s, k, narrow));
    }
    if !narrow || !s.find.side_open {
        main = main.child(right(s, k));
    }
    atlas::page("find")
        .child(atlas::header(
            s,
            "find",
            tr("Find in files"),
            Some(tr("Text in your mods' files, grouped by mod and file").into()),
            Vec::new(),
        ))
        .child(query_bar(s, k))
        .children(progress(s))
        .child(main)
}

/// The query, its Search or Stop, the scope button on a narrow window, Recent, and what the
/// search says: a problem with the pattern, the progress, or the summary.
fn query_bar(s: &App, k: &Kit) -> El {
    let f = &s.find;
    let narrow = atlas::narrow(s);
    let mut query = TextInput::new(&f.query)
        .placeholder(tr("Text to find in mods' files (Ctrl+Shift+F)"))
        .label(tr("Text to find in mods' files"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .height(atlas::control_height())
        .invalid(f.problem.is_some())
        .on_edit(|s: &mut App| &mut s.find.query)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.find.query.text.clone();
            act(s, Action::FindQuery { text });
        })
        .on_submit(|s: &mut App, _: &mut Tx| act(s, Action::FindStart { text: None }));
    if !f.query.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        query = query.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::FindQuery {
                    text: String::new(),
                },
            )
        });
    }
    let running = f.is_running();
    let go = match running {
        true => atlas::button("find-stop", tr("Stop"), Kind::Secondary, Some(&lucide::X))
            .on_press(|s: &mut App| act(s, Action::FindCancel))
            .help(tr("Stop searching; what was found stays")),
        false => atlas::when(
            atlas::button(
                "find-search",
                tr("Search"),
                Kind::Primary,
                Some(&lucide::SEARCH),
            )
            .help(tr(
                "Search the files of the mods chosen at the left (Return)",
            )),
            !f.query.text.trim().is_empty() && f.problem.is_none(),
            |s: &mut App| act(s, Action::FindStart { text: None }),
        ),
    };
    let scope = narrow.then(|| {
        let open = f.side_open;
        atlas::button(
            "find-scope",
            if open { tr("Results") } else { tr("Scope") },
            Kind::Secondary,
            Some(&lucide::PANEL_LEFT),
        )
        .on_press(move |s: &mut App| act(s, Action::FindSide { on: !open }))
        .help(tr("Show the search scope or the results"))
    });
    let recent = (!f.recent.all().is_empty()).then(|| {
        let button = atlas::button(
            "find-recent",
            tr("Recent"),
            Kind::Secondary,
            Some(&lucide::CLOCK),
        )
        .on_press(|s: &mut App| super::menus::toggle(s, super::menus::RECENT))
        .help(tr(
            "The searches made before, to run again with their options",
        ));
        super::menus::trigger(s, super::menus::RECENT, button, k)
    });
    let (said, tone) = match (&f.problem, f.status()) {
        (Some(why), _) => (why.clone(), Tone::Error),
        (None, Some(status)) if running => (status, Tone::Accent),
        (None, Some(status)) if f.results.matches_shown() > 0 => (status, Tone::Ready),
        (None, Some(status)) => (status, Tone::Neutral),
        (None, None) => (String::new(), Tone::Neutral),
    };
    let capped = f.results.capped().then(|| {
        Badge::new(tr("Results capped"))
            .build(k)
            .key("find-capped")
            .help(tr(
                "There are more matches than are kept: narrow the search to see them",
            ))
    });
    col()
        .key("find-bar")
        .w_full()
        .px(atlas::gutter(s))
        .pb(12.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    query
                        .build(k)
                        .key("find-query")
                        .grow(1.0)
                        .shrink()
                        .min_w(220.0),
                )
                .child(go)
                .children(scope)
                .children(recent),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .children(
                    (!said.is_empty())
                        .then(|| atlas::status("find-status", tone, said).min_w(0.0).shrink()),
                )
                .children(capped),
        )
}

/// A hairline under the search that fills as mods are searched.
fn progress(s: &App) -> Option<El> {
    let f = &s.find;
    if !f.is_running() {
        return None;
    }
    let t = atlas::t();
    let total = f.progress.total.max(1) as f32;
    let done = f.progress.done as f32;
    Some(
        row()
            .key("find-progress")
            .role("progressbar")
            .label(tr!(
                "Mods searched: {} of {}",
                f.progress.done,
                f.progress.total
            ))
            .w_full()
            .h(4.0)
            .fill(t.ctl)
            .child(el().grow(done.max(0.001)).h_full().fill(t.accent))
            .child(el().grow((total - done).max(0.001)).h_full()),
    )
}

/// A group of the side: its label, then what it holds.
fn group(title: impl Into<String>, body: El) -> El {
    col()
        .w_full()
        .gap(8.0)
        .pt(16.0)
        .child(row().px(12.0).child(atlas::label(title)))
        .child(body)
}

/// Where to look, the match options, the file types and the folders left out; with the mods that
/// have matches below. On a narrow window it takes the whole width until the results come back.
fn side(s: &App, k: &Kit, narrow: bool) -> El {
    let f = &s.find;
    let t = atlas::t();
    let selected_name = s
        .selected
        .and_then(|u| s.mods.get(u))
        .map(|m| m.name.clone());
    let places =
        Place::ALL
            .into_iter()
            .fold(col().w_full().gap(2.0).pl(12.0).pr(12.0), |c, place| {
                let label = match (place, &selected_name) {
                    (Place::Selected, Some(name)) => tr!("Only {}", name),
                    _ => tr(place.label()).to_string(),
                };
                let mut item = RadioItem::new(label, f.options.place == place)
                    .on_select(move |s: &mut App| act(s, Action::FindWhere { place }));
                if place == Place::Selected && selected_name.is_none() {
                    item = item.disabled(true);
                }
                c.child(item.build(k).key(format!("find-where-{}", place.key())))
            });
    let check = |switch: Switch| {
        Checkbox::new(f.options.is_on(switch))
            .label(tr(switch.label()))
            .on_toggle(move |s: &mut App| act(s, Action::FindSwitch { switch, on: None }))
            .build(k)
            .key(format!("find-switch-{}", switch.key()))
    };
    // The checkbox puts its label 4 points further from its box than a radio does, so the
    // boxes sit 4 points left of the radios' circles to bring both labels to one indent; each
    // one fills a 22-point line, the radios' stride (20 and a 2-point gap).
    let line = |w: Switch| row().min_h(k.text_size(24.0)).center_y().child(check(w));
    let switches = Switch::MATCH
        .into_iter()
        .fold(col().w_full().pl(8.0).pr(12.0), |c, w| c.child(line(w)));
    let leave = Switch::LEAVE_OUT.into_iter().fold(
        row().w_full().pl(8.0).pr(12.0).gaps(0.0, 14.0).flex_wrap(),
        |r, w| r.child(line(w)),
    );
    let types = TextInput::new(&f.types)
        .placeholder(tr("xml, cs  or  ."))
        .label(tr("File types to read"))
        .width(None)
        .height(atlas::control_height())
        .on_edit(|s: &mut App| &mut s.find.types)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.find.types.text.clone();
            act(s, Action::FindTypes { text });
        })
        .build(k)
        .key("find-types");
    let offers = f.type_offers().into_iter().take(6).fold(
        row().key("find-type-offers").gap(6.0).flex_wrap(),
        |r, offer| {
            let label = if offer.ext == "." {
                tr("Every text file").into()
            } else {
                format!("{} · {}", offer.ext, offer.count)
            };
            let key = format!("find-type-{}", offer.ext);
            r.child(
                atlas::chip(&key, label, false).on_press(move |s: &mut App| {
                    let text = rimstack_core::mods::find::complete(&s.find.types.text, &offer.ext);
                    act(s, Action::FindTypes { text });
                }),
            )
        },
    );
    let frame = col()
        .key("find-side")
        .role("region")
        .label(tr("Where to look"))
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec::default());
    let frame = match narrow {
        true => frame.w_full(),
        false => frame
            .w(SIDE)
            .shrink_by(0.0)
            .border_sides([0.0, 1.0, 0.0, 0.0], t.line),
    };
    frame
        .child(group(tr("Look in"), places))
        .child(group(tr("Match"), switches))
        .child(group(
            tr("File types"),
            col()
                .w_full()
                .px(12.0)
                .gap(6.0)
                .child(types)
                .child(offers)
                .child(atlas::meta(tr(
                    "Extensions like xml, cs; . reads every text file",
                ))),
        ))
        .child(group(tr("Leave out folders"), leave))
        .children(found_mods(s, k))
        .child(el().h(12.0))
}

/// The mods with matches: pick one to see only its matches.
fn found_mods(s: &App, k: &Kit) -> Option<El> {
    let f = &s.find;
    let t = atlas::t();
    f.searched.as_ref()?;
    let found = f.results.found_mods();
    if found.is_empty() {
        return None;
    }
    let all: usize = found.iter().map(|m| m.matches).sum();
    let item = |key: String, name: String, n: usize, chosen: bool, pick: Option<String>| {
        let says = tr_count!(n, "{}: {} match", "{}: {} matches", name.clone(), n);
        atlas::item(&key, says, chosen)
            .min_h(atlas::control_height())
            .child(
                text(name)
                    .font(if chosen {
                        k.ty.small_medium
                    } else {
                        k.ty.small
                    })
                    .color(t.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                text(super::logs::thousands(n))
                    .font(k.ty.text_xsmall)
                    .color(t.faint),
            )
            .on_press(move |s: &mut App| act(s, Action::FindPick { name: pick.clone() }))
    };
    let picked = f.results.picked();
    let mut list = col()
        .key("find-mods")
        .role("listbox")
        .label(tr("Mods with matches"))
        .w_full()
        .child(item(
            "find-mod-all".into(),
            tr("All mods").into(),
            all,
            picked.is_none(),
            None,
        ));
    for m in found.iter().take(MODS_LISTED) {
        list = list.child(item(
            format!("find-mod-{}", m.at),
            m.name.clone(),
            m.matches,
            m.chosen,
            Some(m.name.clone()),
        ));
    }
    let more = found.len().saturating_sub(MODS_LISTED);
    Some(
        col()
            .w_full()
            .gap(8.0)
            .pt(16.0)
            .child(
                row()
                    .px(12.0)
                    .child(atlas::label(tr!("Mods with matches · {}", found.len()))),
            )
            .child(list)
            .children(
                (more > 0)
                    .then(|| atlas::meta(tr!("and {} more: filter to narrow them", more)).px(12.0)),
            ),
    )
}

/// The right: the results' filter, the matches, and the file around the selected one.
fn right(s: &App, k: &Kit) -> El {
    col()
        .key("find-right")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .children(filter_bar(s, k))
        .child(results(s, k))
        .children(preview(s, k))
}

fn filter_bar(s: &App, k: &Kit) -> Option<El> {
    let f = &s.find;
    let t = atlas::t();
    if f.searched.is_none() || (f.results.mods_found() == 0 && f.filter.text.is_empty()) {
        return None;
    }
    let mut input = TextInput::new(&f.filter)
        .placeholder(tr("Filter these results"))
        .label(tr("Filter these results"))
        .leading_icon(&lucide::FUNNEL)
        .width(Some(280.0))
        .height(atlas::control_height())
        .on_edit(|s: &mut App| &mut s.find.filter)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.find.filter.text.clone();
            act(s, Action::FindFilter { text });
        });
    if !f.filter.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::FindFilter {
                    text: String::new(),
                },
            )
        });
    }
    let n = f.results.matches_shown();
    let mods = f.results.uids().len();
    let show = (mods > 0 && !f.is_running()).then(|| {
        atlas::button(
            "find-show-mods",
            match mods {
                1 => tr("Show this mod in the list").to_string(),
                n => tr!("Show these {} mods in the list", n),
            },
            Kind::Secondary,
            Some(&lucide::LIST),
        )
        .on_press(|s: &mut App| act(s, Action::FindShowMods))
        .help(tr(
            "Goes to Mods and keeps only the mods with matches (in:search)",
        ))
    });
    Some(
        row()
            .key("find-filter-bar")
            .w_full()
            .px(12.0)
            .py(8.0)
            .gap(12.0)
            .center_y()
            .flex_wrap()
            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(input.build(k).key("find-filter").shrink().min_w(120.0))
            .child(
                atlas::meta(tr_count!(
                    n,
                    "{} match shown",
                    "{} matches shown",
                    super::logs::thousands(n)
                ))
                .key("find-shown"),
            )
            .child(el().grow(1.0))
            .child(
                atlas::meta(tr(
                    "↑ ↓ step · ← → fold · Enter opens · Ctrl+C copies the line",
                ))
                .key("find-keys"),
            )
            .children(show),
    )
}

fn block_rows(s: &App, b: usize) -> std::ops::Range<usize> {
    let n = s.find.rows.len();
    (b * BLOCK).min(n)..((b + 1) * BLOCK).min(n)
}

fn block_key(s: &App, b: usize) -> String {
    format!("find-block-{}-{b}", s.find.revision)
}

fn results(s: &App, k: &Kit) -> El {
    let f = &s.find;
    if f.searched.is_none() {
        return atlas::empty(
            "find-empty",
            &lucide::TYPE,
            tr("Find text in your mods' files"),
            tr(
                "Finds a word or a pattern in the files of the mods, grouped by mod and file. Choose where to look at the left; Ctrl+Shift+F comes here from anywhere.",
            ),
            None,
        );
    }
    if f.rows.is_empty() {
        if f.is_running() {
            return atlas::loading("find-none", tr("Searching…"));
        }
        if f.filter.text.is_empty() {
            return atlas::empty(
                "find-none",
                &lucide::SEARCH,
                tr("No matches"),
                tr(
                    "Nothing in these files matches. Try other words, more file types, or look in more places.",
                ),
                None,
            );
        }
        return atlas::empty(
            "find-none",
            &lucide::SEARCH,
            tr("No result holds the filter's text"),
            String::new(),
            Some(
                atlas::button(
                    "find-clear-filter",
                    tr("Clear filter"),
                    Kind::Secondary,
                    None,
                )
                .on_press(|s: &mut App| {
                    act(
                        s,
                        Action::FindFilter {
                            text: String::new(),
                        },
                    )
                }),
            ),
        );
    }
    let kit = k.clone();
    let list = col()
        .key("find-rows-list")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((f.revision, s.settings.prefs.language.as_deref()))
        .virtual_row_heights(|s: &App, b| {
            block_rows(s, b)
                .map(|r| height(s.find.rows[r]))
                .sum::<f32>()
        })
        .virtual_row_heights_version(f.revision)
        .virtual_rows(
            f.rows.len().div_ceil(BLOCK),
            BLOCK as f32 * LINE,
            |s: &App, b| Cow::Owned(block_key(s, b)),
            move |s: &App, b| block(s, b, &kit),
        );
    col()
        .key("find-rows")
        .role("listbox")
        .label(tr("Matches"))
        .w_full()
        .grow(1.0)
        // On a short window the preview gives way first: the matches are what's searched for.
        .min_h(180.0)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar(k)
}

fn block(s: &App, b: usize, k: &Kit) -> El {
    block_rows(s, b).fold(col().w_full(), |c, r| c.child(result_row(s, r, k)))
}

fn chevron(collapsed: bool) -> El {
    icon(
        if collapsed {
            &lucide::CHEVRON_RIGHT
        } else {
            &lucide::CHEVRON_DOWN
        },
        14.0,
    )
    .color(atlas::t().faint)
}

/// A line's text with its matches marked, cut before it reaches the shaper.
fn marked(line: &str, marks: &[std::ops::Range<usize>]) -> El {
    let t = atlas::t();
    let shown = cut(line, LISTED_CHARS);
    let len = shown.len();
    let spans = marks
        .iter()
        .filter(|m| m.start < len && line.is_char_boundary(m.start))
        .map(|m| {
            let end = (m.end.min(len)..=len)
                .find(|&e| shown.is_char_boundary(e))
                .unwrap_or(len);
            Span::new(m.start, end)
                .bold()
                .color(t.ink)
                .bg(t.accent.alpha(0.28), 1.0)
        })
        .collect();
    rich(shown.replace('\t', " "), spans)
}

fn result_row(s: &App, r: usize, k: &Kit) -> El {
    let t = atlas::t();
    let Some(&at) = s.find.rows.get(r) else {
        return el().h(LINE);
    };
    let Some(shown) = s.find.results.shown(at) else {
        return el().h(height(at));
    };
    let selected = s.find.current == Some(at);
    let base = row()
        .key(format!("find-row-{r}"))
        .w_full()
        .center_y()
        .hover(t.hover);
    let built = match shown {
        Shown::Mod {
            name,
            matches,
            files,
            collapsed,
        } => base
            .role("treeitem")
            .label(tr!(
                "{} · {} · {}",
                name,
                tr_n!(matches, "{} match", "{} matches"),
                tr_n!(files, "{} file", "{} files")
            ))
            .h(MOD)
            .px(12.0)
            .gap(8.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            .child(chevron(collapsed))
            .child(
                text(name)
                    .font(k.ty.ui_medium)
                    .color(t.ink)
                    .shrink()
                    .min_w(0.0)
                    .truncate(),
            )
            .child(el().grow(1.0))
            .child(
                text(tr!(
                    "{} · {}",
                    tr_n!(matches, "{} match", "{} matches"),
                    tr_n!(files, "{} file", "{} files")
                ))
                .font(k.ty.small)
                .color(t.sub),
            )
            .on_press(move |s: &mut App| act(s, Action::FindFold { row: r })),
        Shown::File {
            path,
            matches,
            collapsed,
        } => base
            .role("treeitem")
            .label(path.clone())
            .a11y_selected(selected)
            .h(FILE)
            .pl(28.0)
            .pr(12.0)
            .gap(8.0)
            .child(
                row()
                    .key(format!("find-fold-{r}"))
                    .role("button")
                    .label(if collapsed { tr("Unfold") } else { tr("Fold") })
                    .size(22.0, 22.0)
                    .center()
                    .radius(4.0)
                    .hover(t.hover)
                    .child(chevron(collapsed))
                    .on_press(move |s: &mut App| act(s, Action::FindFold { row: r })),
            )
            .child(
                text(path)
                    .font(k.ty.mono)
                    .color(t.ink)
                    .shrink()
                    .min_w(0.0)
                    .truncate_middle(),
            )
            .child(el().grow(1.0))
            .child(
                text(format!("{matches}"))
                    .font(k.ty.text_xsmall)
                    .color(t.faint),
            )
            .on_press(move |s: &mut App| act(s, Action::FindSelect { row: r })),
        Shown::Line {
            number,
            matched,
            gap,
            text: line,
            marks,
        } => {
            let number_text = if gap {
                String::new()
            } else {
                number.to_string()
            };
            let content = if gap {
                text("…").font(k.ty.mono).color(t.faint)
            } else {
                marked(&line, &marks)
                    .font(k.ty.mono)
                    .color(if matched { t.ink } else { t.faint })
                    .shrink()
                    .min_w(0.0)
                    .truncate()
            };
            let mut r_el = base
                .role("treeitem")
                .label(match gap {
                    true => tr("Lines left out").to_string(),
                    false => tr!("Line {}: {}", number, cut(&line, 120)),
                })
                .a11y_selected(selected)
                .h(LINE)
                .pl(56.0)
                .pr(12.0)
                .gap(10.0)
                .child(
                    row()
                        .w(44.0)
                        .justify_end()
                        .child(text(number_text).font(k.ty.mono).color(t.faint)),
                )
                .child(content);
            if !gap {
                r_el = r_el.on_press(move |s: &mut App| act(s, Action::FindSelect { row: r }));
            }
            r_el
        }
    };
    if selected {
        built.fill(t.accent_soft)
    } else {
        built
    }
}

/// One of the preview's ways out: a button that runs `action`, copying what it hands over.
fn tool(
    key: &str,
    says: String,
    glyph: &'static Icon,
    kind: Kind,
    help: String,
    action: Action,
) -> El {
    atlas::button(key, says, kind, Some(glyph))
        .help(help)
        .on_press_tx(move |s: &mut App, tx: &mut Tx| match &action {
            Action::FindShowInMods => super::go(s, action.clone(), tx),
            _ => super::lists::act_copying(s, action.clone(), tx),
        })
}

/// The selected match's file around it, with the ways out: to its mod, to the file, to its folder.
fn preview(s: &App, k: &Kit) -> Option<El> {
    let f = &s.find;
    let t = atlas::t();
    let at = f.located()?;
    let mut actions = row()
        .key("find-preview-actions")
        .gap(6.0)
        .center_y()
        .flex_wrap();
    if at.uid.is_some() {
        actions = actions.child(tool(
            "find-show-in-mods",
            tr!("Show {} in Mods", cut(&at.name, 28)),
            &lucide::PACKAGE,
            Kind::Quiet,
            tr("Select this mod on the Mods screen").to_string(),
            Action::FindShowInMods,
        ));
    }
    if !f.made_up {
        actions = actions
            .child(tool(
                "find-open",
                tr("Open file").to_string(),
                &lucide::EXTERNAL,
                Kind::Secondary,
                tr("Open the file with the program the system uses for it (Return)").to_string(),
                Action::FindOpenResult,
            ))
            .child(tool(
                "find-open-folder",
                tr("Open folder").to_string(),
                &lucide::FOLDER,
                Kind::Quiet,
                tr("Open the folder the file is in").to_string(),
                Action::FindOpenFolder,
            ));
    }
    actions = actions
        .child(tool(
            "find-copy-path",
            tr("Copy path").to_string(),
            &lucide::COPY,
            Kind::Quiet,
            tr("Copy the file's path").to_string(),
            Action::FindCopyPath,
        ))
        .child(tool(
            "find-copy-line",
            tr("Copy line").to_string(),
            &lucide::COPY,
            Kind::Quiet,
            tr("Copy the line (Ctrl+C)").to_string(),
            Action::FindCopyLine,
        ));
    let about = row().grow(1.0).min_w(0.0).gap(8.0).center_y().child(
        text(tr!("{} · {} · line {}", at.name, at.shown, at.line))
            .key("find-preview-about")
            .font(k.ty.small_medium)
            .color(t.ink)
            .shrink()
            .min_w(0.0)
            .truncate(),
    );
    let head = row()
        .w_full()
        .px(12.0)
        .pt(8.0)
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(about)
        .child(actions);
    let input = TextInput::new(&f.preview_query)
        .placeholder(tr("Search preview"))
        .label(tr("Search the loaded preview"))
        .width(None)
        .height(atlas::control_height())
        .clear_button()
        .on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::FindPreviewQuery {
                    text: String::new(),
                },
            )
        })
        .on_edit(|s: &mut App| &mut s.find.preview_query)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.find.preview_query.text.clone();
            act(s, Action::FindPreviewQuery { text });
        })
        .build(k)
        .key("find-preview-query")
        .grow(1.0)
        .shrink()
        .min_w(0.0);
    let mut matches = 0;
    let mut ready = false;
    let lines =
        match f.preview.as_ref().filter(|p| p.at == at) {
            None => col().child(atlas::meta(tr("Reading the file…"))),
            Some(p) => match &p.problem {
                Some(why) => col().child(atlas::status(
                    "find-preview-problem",
                    Tone::Error,
                    why.clone(),
                )),
                None => {
                    ready = true;
                    let marked_at = f.preview_line();
                    p.lines
                        .iter()
                        .enumerate()
                        .fold(col().w_full(), |c, (i, line)| {
                            let mut marks = Vec::new();
                            if let Some(pattern) = &f.preview_pattern {
                                marks.extend(pattern.find_in(line));
                                if marks.is_empty() {
                                    return c;
                                }
                                matches += 1;
                            }
                            let display = match marks.first() {
                                None => text(cut(line, LISTED_CHARS).replace('\t', "    ")),
                                // Wrapped lines show whole, so nothing is trimmed to reach a match.
                                Some(_) if f.preview_wrap => marked(line, &marks),
                                Some(first) => {
                                    // Keep a little context when a match falls far into a long line.
                                    let start = line[..first.start]
                                        .char_indices()
                                        .rev()
                                        .nth(16)
                                        .map_or(0, |(at, _)| at);
                                    for mark in &mut marks {
                                        *mark = mark.start - start..mark.end - start;
                                    }
                                    marked(&line[start..], &marks)
                                }
                            };
                            let number = p.first_line + i;
                            let here = marked_at == Some(i);
                            let mut r =
                                row()
                                    .key(format!("find-preview-line-{number}"))
                                    .w_full()
                                    .min_h(LINE)
                                    .gap(10.0)
                                    .center_y()
                                    .child(row().w(44.0).justify_end().child(
                                        text(number.to_string()).font(k.ty.mono).color(t.faint),
                                    ))
                                    .child({
                                        let line = display
                                            .font(k.ty.mono)
                                            .color(if here { t.ink } else { t.sub })
                                            .shrink();
                                        if f.preview_wrap {
                                            line.min_w(0.0).wrap()
                                        } else {
                                            line.truncate()
                                        }
                                    });
                            if here {
                                r = r.fill(t.accent_soft);
                            }
                            c.child(r)
                        })
                }
            },
        };
    let mut search = row()
        .w_full()
        .px(12.0)
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(input);
    if ready && f.preview_pattern.is_some() {
        let label = if matches == 0 {
            tr("No matching lines").into()
        } else {
            tr_n!(matches, "{} matching line", "{} matching lines")
        };
        search = search.child(atlas::meta(label).key("find-preview-count").min_w(0.0));
    }
    let step = |key: &str, says: &str, name: &str, by: isize| {
        atlas::when(
            atlas::button(key, says.to_owned(), Kind::Secondary, None)
                .label(name.to_owned())
                .help(name.to_owned()),
            ready && !f.preview_matches().is_empty(),
            move |s: &mut App| act(s, Action::FindPreviewStep { by }),
        )
    };
    let wrap = f.preview_wrap;
    search = search
        .child(step("find-preview-previous", "‹", tr("Previous match"), -1))
        .child(step("find-preview-next", "›", tr("Next match"), 1))
        .child(
            atlas::chip("find-preview-wrap", tr("Wrap lines"), wrap)
                .on_press(move |s: &mut App| act(s, Action::FindPreviewWrap { on: !wrap })),
        );
    Some(
        col()
            .key("find-preview")
            .role("region")
            .label(tr("The file around the match"))
            .w_full()
            .h(240.0)
            .shrink()
            .min_h(140.0)
            .fill(t.raised)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            .child(head)
            .child(search)
            .child(
                col()
                    .key("find-preview-lines")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .pb(6.0)
                    .scroll(ScrollSpec::default())
                    .child(lines)
                    .scroll_bar(k),
            ),
    )
}
