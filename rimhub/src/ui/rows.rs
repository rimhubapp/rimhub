//! The two mod lists, as RimStack draws them: Inactive one line a mod (a category glyph, the
//! name, the game version when it's old), the load order a table (position, a small preview or
//! the category glyph, name, author, version) under a column header, with a banner for version
//! advisories. Both scroll as virtual rows, headings slimmer than the mods under them.

use crate::language::tr;
use crate::{tr, tr_count, tr_n};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rimstack_core::mods::list::{Category, Mod};
use rune::{Color, El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar};

use super::panels::hue;
use super::{act, empty, icons, lucide, surfaces};
use crate::app::{Action, App};
use crate::columns::Fit;
use crate::deps::{DepGraph, DepPrompt, MinimapTick, ModDeps, Relation, ReqStatus, TickTone};
use crate::model::{Row, Side};
use crate::workbench::DetailsTab;

/// An inactive mod's row: one line, about RimStack's pitch.
pub const INACTIVE_ROW: f32 = 25.0;
/// A load-order row: room for a 52×30 RimStack-style preview tile beside the name.
pub const ACTIVE_ROW: f32 = 38.0;
/// A category heading: slim, bold, with a continuous 3px category rail on its left.
pub const HEADING: f32 = 25.0;
/// A tag's heading inside a category: a little slimmer than the category's.
pub const TAG_HEADING: f32 = 22.0;
/// The load order's column header and the inset advisory banner.
pub const COLUMNS: f32 = 24.0;
/// The load order's preview: 52×30 landscape thumbnail, like RimStack's 64×40 scaled for dense rows.
pub const THUMB: (f32, f32) = (52.0, 30.0);
pub const PLACE_W: f32 = 26.0;
pub const CAT_ICON_W: f32 = 13.0;
const DEP_W: f32 = 48.0;
/// Left relation gutter slot shared across rows so selection pips never cause horizontal shift.
const GUTTER_W: f32 = 10.0;
/// The author column's share of the room the name and author columns split.
pub const AUTHOR_FRAC: f32 = 0.24;
/// The least the name column keeps (a few letters and the version pill): in a narrow load order
/// the author column gives way first, so the pill never lands on the author.
pub const NAME_MIN_W: f32 = 72.0;

/// The payload a mod row carries while it is dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModDrag(pub u32);

fn row_height(s: &App, side: Side, r: Option<&Row>) -> f32 {
    let extra = s.settings.prefs.mod_rows.extra_height();
    match (r, side) {
        (Some(Row::Header { .. }), _) => HEADING,
        (Some(Row::Sub { .. }), _) => TAG_HEADING,
        (_, Side::Active) => ACTIVE_ROW + extra,
        (_, Side::Inactive) => INACTIVE_ROW + extra,
    }
}

/// The selected row's fill: RimStack's `chosen` surface, preserving >= 4.5:1 contrast.
pub fn selected_fill(_k: &Kit) -> Color {
    surfaces().chosen
}

/// A mod's secondary text (author, version): crisp on selected rows, muted at rest, never faint.
pub fn secondary(k: &Kit, selected: bool) -> Color {
    if selected {
        k.c.text_base
    } else {
        k.c.text_muted
    }
}

/// Precomputed dependency/issue context shared across virtual list rows.
struct ListCtx<'a> {
    /// Every mod selected, the leading one with the rest.
    chosen: &'a HashSet<u32>,
    errors: &'a HashSet<u32>,
    order_errors: &'a HashSet<u32>,
    rels: &'a HashMap<u32, Relation>,
    suppress_wash: bool,
    deps: &'a DepGraph,
    /// The load order's columns, fitted to its width.
    fit: &'a Fit,
    /// The longest load time of an active mod, which the load bars are measured against.
    slowest: u32,
    now: u64,
    k: &'a Kit,
}

struct FrameStyle<'a> {
    selected: bool,
    h: f32,
    rail_w: f32,
    rail_color: Color,
    rel: Option<Relation>,
    a11y: String,
    k: &'a Kit,
}

pub fn list(s: &App, side: Side, k: &Kit) -> El {
    let n = s.mods.rows(side).len();
    let kit = k.clone();
    // Worked out once per build, never inside virtual row callbacks. Call `s.issues()` before
    // borrowing `s.deps()` so the RefCell borrow never overlaps.
    let (errors, order_errors) = {
        let issues = s.issues().0;
        let errs: HashSet<u32> = issues
            .iter()
            .filter(|p| !matches!(p.kind, "order" | "dep_order" | "your_order"))
            .map(|p| p.uid)
            .collect();
        let ord: HashSet<u32> = issues
            .iter()
            .filter(|p| matches!(p.kind, "order" | "dep_order" | "your_order"))
            .map(|p| p.uid)
            .collect();
        (Rc::new(errs), Rc::new(ord))
    };
    let (suppress_wash, rels, deps_snap, minimap_ticks) = {
        let g = s.deps();
        let suppress_wash = s
            .selected
            .is_some_and(|sel| g.suppress_downstream_wash(sel));
        let rels: Rc<HashMap<u32, Relation>> = Rc::new(
            s.selected
                .map(|sel| g.relations_of(&s.mods, sel))
                .unwrap_or_default(),
        );
        let minimap_ticks = g.minimap_ticks(&s.mods, side, s.selected);
        let deps_snap: Rc<DepGraph> = Rc::new(g.clone());
        (suppress_wash, rels, deps_snap, minimap_ticks)
    };
    let fit = Rc::new(crate::columns::shown(s, side));
    let slowest = s
        .mods
        .list(Side::Active)
        .iter()
        .filter_map(|&u| s.mods.get(u)?.load_micros)
        .max()
        .unwrap_or(0);
    let now = crate::columns::now(s);
    let layout_mark: Vec<(crate::prefs::ModColumn, Option<u16>)> = fit
        .shown
        .iter()
        .map(|&(c, w)| (c, w.map(|w| w.round() as u16)))
        .collect();
    let header = super::columns::header(s, side, &fit, k);
    let chosen = Rc::new(crate::selection::chosen_set(s));
    // Rows rebuild when the selection changes, not only the leading mod.
    let chosen_mark = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        crate::selection::chosen(s).hash(&mut h);
        h.finish()
    };
    let rows = col()
        .key(format!("list-{}-rows", side.key()))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((
            s.settings.prefs.language.as_deref(),
            s.mods.revision(),
            s.selected,
            chosen_mark,
            s.sort.is_some(),
            (
                s.settings.prefs.ignored_version.is_some(),
                s.settings.prefs.version_warnings_off,
            ),
            s.settings.prefs.mod_rows,
            (layout_mark, s.columns.known()),
            s.notes.colour_revision,
        ))
        .virtual_rows(
            n,
            row_height(s, side, None),
            move |s: &App, i| Cow::Owned(row_key(s, side, i)),
            move |s: &App, i| {
                let ctx = ListCtx {
                    chosen: &chosen,
                    errors: &errors,
                    order_errors: &order_errors,
                    rels: &rels,
                    suppress_wash,
                    deps: &deps_snap,
                    fit: &fit,
                    slowest,
                    now,
                    k: &kit,
                };
                list_row(s, side, i, &ctx)
            },
        )
        .virtual_row_heights(move |s: &App, i| row_height(s, side, s.mods.rows(side).get(i)))
        .virtual_row_heights_version((s.mods.revision(), s.settings.prefs.mod_rows));
    let viewport = col()
        .key(format!("list-{}", side.key()))
        .role("listbox")
        .label(tr(match side {
            Side::Active => tr("Load order"),
            Side::Inactive => tr("Inactive mods"),
        }))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        // A dragged mod held near the list's top or bottom edge scrolls it, as RimStack's does:
        // a 40-point band, quickening to the edge.
        .scroll_drag_auto_scroll(rune::DragAutoScroll::new(40.0, 900.0))
        .child(rows)
        .scroll_bar(k);
    let viewport_row = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        // Faded while the filter matches none of this list, as RimStack shows it.
        .child(match s.mods.dimmed(side) {
            true => viewport.opacity(0.5),
            false => viewport,
        })
        .children(minimap(side, &minimap_ticks, k));
    let empty = (n == 0).then(|| match s.mods.filter().is_empty() {
        true => empty::state(
            &format!("list-{}-empty", side.key()),
            &lucide::PACKAGE,
            tr("Nothing here yet"),
            None,
            k,
        ),
        false => empty::state(
            &format!("list-{}-empty", side.key()),
            &lucide::SEARCH,
            tr("No mod matches the filter"),
            Some(tr("Clear the filter to see every mod.")),
            k,
        ),
    });
    let body = col()
        .key(format!("list-{}-drop", side.key()))
        .w_full()
        .h_full()
        .min_h(0.0)
        .children((side == Side::Active).then(|| banner(s, k)).flatten())
        .children(
            (side == Side::Active)
                .then(|| super::columns::sorted_bar(s, k))
                .flatten(),
        )
        .child(header)
        .child(viewport_row)
        .children(empty)
        .children(
            (side == Side::Active)
                .then(|| dep_prompt_bar(s, k))
                .flatten(),
        )
        .children(super::selection::bar(s, side, k));
    // Dropping a mod from the other list onto this one moves it across.
    body.accepts_payload(move |s: &App, d: &rune::DragPayload| {
        d.downcast_ref::<ModDrag>()
            .is_some_and(|m| s.mods.place(m.0).is_some_and(|(at, _)| at != side))
    })
    .on_payload_drop_as(move |s: &mut App, d: &ModDrag, _, _: &mut Tx| {
        let carried = carried_with(s, d.0);
        if carried.len() > 1 {
            let mods = crate::selection::names(&carried);
            act(
                s,
                if side == Side::Active {
                    Action::ActivateMods { mods }
                } else {
                    Action::DeactivateMods { mods }
                },
            );
            return;
        }
        if let Some(name) = s.mods.get(d.0).map(|m| m.name.clone()) {
            act(
                s,
                if side == Side::Active {
                    Action::Activate { name }
                } else {
                    Action::Deactivate { name }
                },
            );
        }
    })
}

/// The mods a drag of `uid` carries: the whole selection when `uid` is one of several selected.
fn carried_with(s: &App, uid: u32) -> Vec<u32> {
    let chosen = crate::selection::chosen(s);
    if chosen.len() > 1 && chosen.contains(&uid) {
        chosen
    } else {
        vec![uid]
    }
}

/// "N mods don't list RimWorld 1.x": an inset RimStack notice card with a 2px information stripe,
/// the count, Show and Ignore buttons.
fn banner(s: &App, k: &Kit) -> Option<El> {
    let (_, advisories) = s.issues();
    if advisories.is_empty() {
        return None;
    }
    let n = advisories.len();
    let game = s.mods.current_game();
    let tone = k.c.info.fg;
    Some(
        el().w_full()
            .px(10.0)
            .py(5.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
            .child(
                row()
                    .key("active-advisories")
                    .role("status")
                    .w_full()
                    .h(32.0)
                    .pl(10.0)
                    .pr(6.0)
                    .gap(8.0)
                    .center_y()
                    .radius(4.0)
                    .fill(tone.alpha(0.08))
                    .border_sides([0.0, 0.0, 0.0, 2.0], tone)
                    .child(icon(&lucide::INFO, 14.0).color(tone))
                    .child(
                        text(tr_n!(
                            n,
                            "{} mod does not list RimWorld {}",
                            "{} mods do not list RimWorld {}",
                            game
                        ))
                        .font(k.ty.small_medium)
                        .color(k.c.text_base)
                        .shrink()
                        .truncate(),
                    )
                    .child(el().grow(1.0))
                    .child(
                        Button::new(tr("Show"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut App| {
                                act(
                                    s,
                                    Action::Inspect {
                                        view: crate::workbench::Inspector::Issues,
                                    },
                                )
                            })
                            .build(k)
                            .key("advisories-show")
                            .help(tr("List them in the inspector")),
                    )
                    .child(
                        Button::new(tr!("Ignore for {}", game))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut App| act(s, Action::IgnoreAdvisories { on: true }))
                            .build(k)
                            .key("advisories-ignore")
                            .help(tr("Stop showing these until the next game version")),
                    ),
            ),
    )
}

/// A heading's key: its category, and where a category's mods are split in two (a load order
/// out of order), its row too, so no two rows share a key.
fn row_key(s: &App, side: Side, i: usize) -> String {
    let rows = s.mods.rows(side);
    match rows.get(i) {
        Some(Row::Header { category, .. }) => {
            let again = rows[..i]
                .iter()
                .any(|r| matches!(r, Row::Header { category: c, .. } if c == category));
            match again {
                false => format!("{}-h-{}", side.key(), category.key()),
                true => format!("{}-h-{}-{i}", side.key(), category.key()),
            }
        }
        // A mod is under one heading of its tag at a time, so its first mod names it.
        Some(Row::Sub { first, .. }) => format!("{}-tag-{first}", side.key()),
        Some(Row::Mod(uid)) => format!("mod-{uid}"),
        None => format!("{}-gone-{i}", side.key()),
    }
}

fn list_row(s: &App, side: Side, i: usize, ctx: &ListCtx<'_>) -> El {
    match s.mods.rows(side).get(i).copied() {
        Some(Row::Header {
            category,
            count,
            collapsed,
        }) => heading(s, side, i, category, count, collapsed, ctx.k),
        Some(Row::Sub {
            first,
            count,
            collapsed,
        }) => tag_heading(s, side, i, first, count, collapsed, ctx.k),
        Some(Row::Mod(uid)) => match s.mods.get(uid) {
            Some(m) if side == Side::Active => active_row(s, uid, m, ctx),
            Some(m) => inactive_row(s, uid, m, ctx),
            None => el().h(row_height(s, side, None)),
        },
        None => el().h(row_height(s, side, None)),
    }
}

fn heading(
    s: &App,
    side: Side,
    i: usize,
    category: Category,
    count: usize,
    collapsed: bool,
    k: &Kit,
) -> El {
    row()
        .key(row_key(s, side, i))
        .role("button")
        .label(format!("{} ({count})", tr(category.label())))
        .expanded(!collapsed)
        .w_full()
        .h(HEADING)
        .pl(2.0)
        .center_y()
        .child(el().w(3.0).h_full().radius(1.5).fill(hue(category)))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .ml(GUTTER_W)
                .mr(4.0)
                .pl(if side == Side::Active { 2.0 } else { 4.0 })
                .gap(6.0)
                .radius(4.0)
                .center_y()
                .hover(k.c.hover)
                .child(
                    icon(
                        if collapsed {
                            &icons::CHEVRON
                        } else {
                            &icons::CHEVRON_DOWN
                        },
                        10.0,
                    )
                    .color(k.c.icon_muted),
                )
                .child(icon(icons::category(category), 12.0).color(hue(category)))
                .child(
                    text(tr(category.label()))
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong),
                )
                .child(
                    text(count.to_string())
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint),
                ),
        )
        .on_press(move |s: &mut App| s.mods.toggle_category(side, category))
}

/// A tag's heading: its name and how many mods it holds, pressed to fold them; right-click for
/// the tag's menu.
fn tag_heading(
    s: &App,
    side: Side,
    i: usize,
    first: u32,
    count: usize,
    collapsed: bool,
    k: &Kit,
) -> El {
    let Some(m) = s.mods.get(first) else {
        return el().h(TAG_HEADING);
    };
    let tag = m.sub.clone();
    let category = m.category;
    row()
        .key(row_key(s, side, i))
        .role("button")
        .label(format!("{tag} ({count})"))
        .expanded(!collapsed)
        .w_full()
        .h(TAG_HEADING)
        .pl(2.0)
        .center_y()
        .child(el().w(3.0).h_full().radius(1.5).fill(hue(category)))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .ml(GUTTER_W)
                .mr(4.0)
                .pl(if side == Side::Active { 14.0 } else { 16.0 })
                .gap(6.0)
                .radius(4.0)
                .center_y()
                .hover(k.c.hover)
                .child(
                    icon(
                        if collapsed {
                            &icons::CHEVRON
                        } else {
                            &icons::CHEVRON_DOWN
                        },
                        9.0,
                    )
                    .color(k.c.icon_muted),
                )
                .child(icon(&lucide::TAG, 11.0).color(k.c.icon_muted))
                .child(
                    text(tag)
                        .font(k.ty.small)
                        .color(k.c.text_base)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(count.to_string())
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint),
                ),
        )
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::TagFold {
                    side,
                    name: format!("#{first}"),
                },
            )
        })
        .on_secondary_press(move |s: &mut App, press, tx| {
            super::menus::tag_context(s, side, first, press, tx);
        })
}

fn is_outdated_shown(s: &App, m: &Mod) -> bool {
    s.mods.is_advisory(m) && !s.settings.prefs.hides_advisories(&s.mods.current_game())
}

/// The game version a mod lists, when it's older than the game: amber (RimStack's outdated chip)
/// when nothing says it works, green when the community's works-on list says it does.
fn version_pill(s: &App, uid: u32, m: &Mod, k: &Kit) -> Option<El> {
    let game = s.mods.current_game();
    // Players' figure outranks the lists (works-on.md section 7).
    if let Some(pill) = super::cards::players_pill(uid, &s.mods.version_claim(m), &game, k) {
        return Some(pill);
    }
    let (tone, help) = if is_outdated_shown(s, m) {
        (
            k.c.warning.fg,
            tr!(
                "Lists RimWorld {} at most: not confirmed on {}",
                m.latest_game.clone(),
                game
            ),
        )
    } else if s.mods.works_anyway(m) {
        (
            k.c.success.fg,
            tr!(
                "Lists RimWorld {} at most, but the community's works-on list says it works on {}",
                m.latest_game.clone(),
                game
            ),
        )
    } else {
        return None;
    };
    Some(
        el().px(5.0)
            .py(1.0)
            .radius(4.0)
            .fill(tone.alpha(0.15))
            .border(1.0, tone.alpha(0.32))
            .child(
                text(m.latest_game.clone())
                    .font(k.ty.text_xsmall_medium)
                    .color(tone),
            )
            .help(help),
    )
}

fn relation_pip(rel: Relation, k: &Kit) -> (&'static rune::Icon, Color) {
    match rel {
        Relation::Upstream => (&icons::ARROW_UP, k.c.info.fg),
        Relation::UpstreamInactiveInactiveSel => (&icons::ARROW_UP, k.c.info.fg),
        Relation::UpstreamInactiveActiveSel => (&icons::ARROW_UP, k.c.danger.fg),
        Relation::UpstreamOutOfOrder | Relation::DownstreamOutOfOrder | Relation::BrokenRule => {
            (&lucide::SORT, k.c.warning.fg)
        }
        Relation::Downstream => (&icons::ARROW_DOWN, k.c.text_muted),
        Relation::Incompatible => (&icons::BAN, k.c.danger.fg),
    }
}

/// What every mod row shares: its key, selection, relation micro-pip gutter, press, double-press, drag, and left rail.
fn mod_frame(s: &App, uid: u32, m: &Mod, frame: FrameStyle<'_>) -> El {
    let selected = frame.selected;
    let name = m.name.clone();
    // Dragging one of several selected mods carries them all.
    let carried = match selected && crate::selection::is_many(s) {
        true => crate::selection::chosen(s).len(),
        false => 1,
    };
    let drag_label = match carried {
        1 => m.name.clone(),
        n => tr_n!(n, "{} mod", "{} mods"),
    };
    let pip = match frame.rel {
        Some(r) => {
            let (glyph, tint) = relation_pip(r, frame.k);
            row()
                .key(format!("mod-{uid}-rel"))
                .role("img")
                .label(format!("{} — {}", m.name, r.label()))
                .w(GUTTER_W)
                .h_full()
                .center()
                .child(icon(glyph, 9.5).color(tint))
                .help(r.label())
        }
        None => el().w(GUTTER_W).h_full(),
    };
    let rail_pad = (3.0 - frame.rail_w).max(0.0);
    row()
        .key(format!("mod-{uid}"))
        .role("option")
        .label(frame.a11y)
        .a11y_selected(selected)
        .w_full()
        .h(frame.h)
        .pl(2.0 + rail_pad)
        .center_y()
        .child(
            el().w(frame.rail_w)
                .h_full()
                .radius(1.5)
                .fill(frame.rail_color),
        )
        .child(pip)
        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
            // Picking the other mod of a rule of your own: the click makes the rule.
            if crate::yours::picked(s, uid) {
                return;
            }
            let held = tx.mods();
            let how = if held.shift {
                crate::selection::How::Range
            } else if held.cmd || held.ctrl {
                crate::selection::How::Toggle
            } else {
                return crate::selection::select_only(s, uid);
            };
            let mods = vec![format!("#{uid}")];
            act(s, Action::SelectMods { mods, how });
        })
        .on_double_press(move |s: &mut App| act(s, Action::Toggle { name: name.clone() }))
        .on_secondary_press(move |s: &mut App, press, tx| {
            super::menus::mod_context(s, uid, press, tx);
        })
        .drag_payload(ModDrag(uid))
        .drag_preview_label(drag_label)
}

fn dep_help_active(s: &App, m: &Mod, place: usize, d: &ModDeps) -> String {
    let mut lines = vec![format!("{} (#{})", m.name, place)];
    let append = |out: &mut Vec<String>, items: Vec<String>| {
        for item in items.iter().take(5) {
            out.push(item.clone());
        }
        if items.len() > 5 {
            out.push(tr!("…and {} more", items.len() - 5));
        }
    };
    let reqs: Vec<String> = d
        .requires
        .iter()
        .filter(|r| !matches!(r.status, ReqStatus::ActiveOk))
        .map(|r| match r.status {
            // The Workshop's name when its database knows the mod, as Issues says it.
            ReqStatus::NotInstalled => tr!(
                "Missing: {} (not installed)",
                s.mods
                    .workshop_name(&r.package_id)
                    .map_or(r.name.as_str(), |w| w.name.as_str())
            ),
            ReqStatus::Inactive => tr!("Missing: {} (inactive)", r.name.clone()),
            ReqStatus::OutOfOrder { at } => tr!("Order: {} loads at #{}", r.name.clone(), at + 1),
            ReqStatus::ActiveOk => String::new(),
        })
        .collect();
    append(&mut lines, reqs);
    let clashes: Vec<String> = d
        .incompatible_active
        .iter()
        .filter_map(|&u| {
            s.mods
                .get(u)
                .map(|o| tr!("Incompatible: {}", o.name.clone()))
        })
        .collect();
    append(&mut lines, clashes);
    if !d.required_by_active.is_empty() {
        lines.push(tr_n!(
            d.required_by_active.len(),
            "Required by {} active mod",
            "Required by {} active mods"
        ));
    }
    if d.has_blocker() || d.has_order_warning() {
        lines.push(tr("Click badge to open Load order tab").into());
    }
    lines.join("\n")
}

/// What the Inactive list is ordered by, beside each name, as RimStack shows it.
fn ordered_by(s: &App, m: &Mod, ctx: &ListCtx<'_>, selected: bool) -> Option<El> {
    use crate::prefs::ModColumn;
    use rimstack_core::mods::list::SortKey;
    let k = ctx.k;
    let said = match s.mods.inactive_by()?.0 {
        SortKey::PackageId => m.id.clone(),
        key => {
            let column = ModColumn::ALL
                .into_iter()
                .find(|c| c.sort_key() == Some(key))?;
            if ctx.fit.shown.iter().any(|&(c, _)| c == column) {
                return None;
            }
            crate::columns::said(s, m, column, ctx.now)
        }
    };
    Some(
        text(said)
            .font(k.ty.text_xsmall)
            .font_features([(*b"tnum", 1)])
            .color(secondary(k, selected))
            // Never squeezed: when the row is short it is the name that is cut, so the date
            // (what the list is ordered by) is always read whole.
            .max_w(110.0)
            .shrink_by(0.0),
    )
}

fn inactive_row(s: &App, uid: u32, m: &Mod, ctx: &ListCtx<'_>) -> El {
    use crate::prefs::ModColumn;
    let k = ctx.k;
    let d = ctx.deps.of(uid);
    let rel = ctx.rels.get(&uid).copied();
    let sf = surfaces();
    let selected = ctx.chosen.contains(&uid);
    let dep_column = ctx
        .fit
        .shown
        .iter()
        .any(|&(c, _)| c == ModColumn::Dependencies);
    let name = row()
        .w(0.0)
        .grow(super::columns::name_grow(ctx.fit))
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .child(
            text(m.name.clone())
                .font(k.ty.ui)
                .color(if selected {
                    k.c.text_strong
                } else {
                    k.c.text_base
                })
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .children(version_pill(s, uid, m, k))
        .children(super::marks::marks(s, uid, k))
        .children(super::inactive::row_marks(s, uid, k))
        .child(el().grow(1.0).min_w(0.0))
        .children(ordered_by(s, m, ctx, selected))
        .children(
            (!dep_column)
                .then(|| inactive_dep_cue(s, uid, d, selected, k))
                .flatten(),
        );
    let mut inner = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .mr(4.0)
        .pl(4.0)
        .pr(6.0)
        .gap(8.0)
        .radius(4.0)
        .center_y()
        .child(icon(icons::category(m.category), CAT_ICON_W).color(hue(m.category)))
        .child(name)
        .children(ctx.fit.shown.iter().map(|&(column, width)| {
            if column == ModColumn::Dependencies {
                row()
                    .w(width.unwrap_or(0.0))
                    .justify_end()
                    .center_y()
                    .children(inactive_dep_cue(s, uid, d, selected, k))
            } else {
                super::columns::cell(s, uid, m, column, width, selected, ctx.slowest, ctx.now, k)
            }
        }));

    inner = if selected {
        inner.fill(sf.chosen)
    } else {
        match rel {
            Some(Relation::UpstreamInactiveActiveSel | Relation::Incompatible) => {
                inner.fill(k.c.danger.bg)
            }
            Some(Relation::Upstream | Relation::UpstreamInactiveInactiveSel) => {
                inner.fill(k.c.info.bg)
            }
            _ => inner.hover(k.c.hover),
        }
    };
    let (rail_w, rail) = if selected {
        (3.0, sf.focus)
    } else {
        match rel {
            Some(Relation::UpstreamInactiveActiveSel | Relation::Incompatible) => {
                (2.0, k.c.danger.fg)
            }
            Some(Relation::Upstream | Relation::UpstreamInactiveInactiveSel) => (2.0, k.c.info.fg),
            _ => (3.0, hue(s.mod_colour(m).unwrap_or(m.category))),
        }
    };
    let a11y = if !d.incompatible_active.is_empty() {
        tr!("{}, inactive, clashes with active mod", m.name.clone())
    } else if d.missing_count > 0 {
        tr!(
            "{}, inactive, {} missing requirements",
            m.name.clone(),
            d.missing_count
        )
    } else if !d.inactive_pull_in.is_empty() {
        tr!(
            "{}, inactive, activating needs {} inactive mods",
            m.name.clone(),
            d.inactive_pull_in.len()
        )
    } else {
        m.name.clone()
    };
    mod_frame(
        s,
        uid,
        m,
        FrameStyle {
            selected,
            h: row_height(s, Side::Inactive, None),
            rail_w,
            rail_color: rail,
            rel,
            a11y,
            k,
        },
    )
    .child(inner)
}

fn inactive_dep_cue(s: &App, uid: u32, d: &ModDeps, selected: bool, k: &Kit) -> Option<El> {
    let names_of = |uids: &[u32]| {
        uids.iter()
            .filter_map(|&u| s.mods.get(u).map(|m| m.name.clone()))
            .collect::<Vec<_>>()
    };
    let chip = if !d.incompatible_active.is_empty() {
        let clashes = names_of(&d.incompatible_active).join(", ");
        row()
            .key(format!("mod-{uid}-dep"))
            .role("status")
            .label(tr!("Incompatible with active mod {}", clashes.clone()))
            .px(3.0)
            .center_y()
            .child(icon(&icons::BAN, 12.0).color(k.c.danger.fg))
            .help(tr!("Incompatible with active: {}", clashes))
    } else if d.missing_count > 0 {
        let missing: Vec<String> = d
            .requires
            .iter()
            .filter(|r| r.status == ReqStatus::NotInstalled)
            .map(|r| r.name.clone())
            .collect();
        row()
            .key(format!("mod-{uid}-dep"))
            .role("status")
            .label(tr!("Missing {} requirement", d.missing_count))
            .px(3.0)
            .center_y()
            .child(icon(&lucide::CIRCLE_ALERT, 12.0).color(k.c.danger.fg))
            .help(tr!(
                "Not installed: {}",
                missing.into_iter().take(5).collect::<Vec<_>>().join(", ")
            ))
    } else if !d.inactive_pull_in.is_empty() {
        let n = d.inactive_pull_in.len();
        let list = names_of(&d.inactive_pull_in).join(", ");
        el().key(format!("mod-{uid}-dep"))
            .role("status")
            .label(tr!("Activating also needs {} inactive mods", n))
            .px(5.0)
            .py(1.0)
            .radius(4.0)
            .fill(k.c.layer_02)
            .border(1.0, k.c.border_weak)
            .child(
                text(format!("+{n}"))
                    .font(k.ty.text_xsmall_medium)
                    .color(if selected {
                        k.c.text_accent
                    } else {
                        k.c.text_muted
                    }),
            )
            .help(tr!("Activating also needs {}: {}", n, list))
    } else {
        return None;
    };
    Some(chip)
}

fn active_row(s: &App, uid: u32, m: &Mod, ctx: &ListCtx<'_>) -> El {
    let k = ctx.k;
    let error = ctx.errors.contains(&uid);
    let legacy_order_err = ctx.order_errors.contains(&uid);
    let rel = ctx.rels.get(&uid).copied();
    let d = ctx.deps.of(uid);
    let sf = surfaces();
    let selected = ctx.chosen.contains(&uid);
    let outdated = is_outdated_shown(s, m);
    let place = s.mods.place(uid).map_or(0, |(_, at)| at + 1);
    let pending = s
        .sort
        .as_ref()
        .and_then(|p| p.moves.iter().find(|mv| mv.uid == uid))
        .map(|mv| mv.to);
    let move_chip = pending.map(|to| {
        el().key(format!("mod-{uid}-moves"))
            .px(6.0)
            .py(1.0)
            .radius(4.0)
            .fill(sf.moved.alpha(0.16))
            .border(1.0, sf.moved.alpha(0.35))
            .child(
                text(format!("→ {to}"))
                    .font(k.ty.text_xsmall_medium)
                    .color(sf.moved),
            )
    });
    // Name and author split what's left by share, here and in the header alike, so the columns
    // stay aligned at every width.
    let name = row()
        .w(0.0)
        .grow(super::columns::name_grow(ctx.fit))
        .min_w(NAME_MIN_W)
        .gap(6.0)
        .center_y()
        .child(
            text(m.name.clone())
                .font(k.ty.ui)
                .color(if selected {
                    k.c.text_strong
                } else {
                    k.c.text_base
                })
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .children(version_pill(s, uid, m, k))
        .children(super::marks::marks(s, uid, k))
        .children(move_chip);
    let pixels = s
        .preview_of(uid)
        .and_then(|p| s.images.get(&p, crate::images::THUMB));
    let cat_cell = match &pixels {
        Some(_) => icon(icons::category(m.category), CAT_ICON_W).color(hue(m.category)),
        None => el().w(CAT_ICON_W),
    };
    let has_blocker = d.has_blocker() || error;
    let has_order_warn = d.has_order_warning() || legacy_order_err;
    let mut inner = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .mr(4.0)
        .pl(2.0)
        .pr(10.0)
        .gap(8.0)
        .radius(4.0)
        .center_y()
        .child(
            row().w(PLACE_W).justify_end().child(
                text(place.to_string())
                    .font(k.ty.text_xsmall)
                    .color(secondary(k, selected)),
            ),
        )
        .child(cat_cell)
        .child(thumbnail(pixels, uid, m, k))
        .child(name)
        .children(ctx.fit.shown.iter().map(|&(column, width)| {
            if column == crate::prefs::ModColumn::Dependencies {
                let w = width.unwrap_or(0.0);
                active_dep_slot(s, uid, m, place, d, error, legacy_order_err, k).w(w)
            } else {
                super::columns::cell(s, uid, m, column, width, selected, ctx.slowest, ctx.now, k)
            }
        }));
    inner = if selected {
        inner.fill(sf.chosen)
    } else if has_blocker
        || matches!(
            rel,
            Some(Relation::Incompatible | Relation::UpstreamInactiveActiveSel)
        )
    {
        inner.fill(k.c.danger.fg.alpha(0.10))
    } else if pending.is_some() {
        inner.fill(sf.moved.alpha(0.10))
    } else if has_order_warn
        || matches!(
            rel,
            Some(
                Relation::UpstreamOutOfOrder
                    | Relation::DownstreamOutOfOrder
                    | Relation::BrokenRule
            )
        )
    {
        inner.fill(k.c.warning.fg.alpha(0.10))
    } else if matches!(rel, Some(Relation::Upstream)) {
        inner.fill(k.c.info.bg)
    } else if rel == Some(Relation::Downstream) {
        if !ctx.suppress_wash {
            inner.fill(k.c.layer_01)
        } else {
            inner.hover(k.c.hover)
        }
    } else if outdated {
        inner.fill(k.c.warning.fg.alpha(0.06))
    } else {
        inner.hover(k.c.hover)
    };
    let (rail_w, rail) = if selected {
        (3.0, sf.focus)
    } else if has_blocker
        || matches!(
            rel,
            Some(Relation::Incompatible | Relation::UpstreamInactiveActiveSel)
        )
    {
        (2.0, k.c.danger.fg)
    } else if pending.is_some() {
        (2.0, sf.moved)
    } else if has_order_warn
        || matches!(
            rel,
            Some(
                Relation::UpstreamOutOfOrder
                    | Relation::DownstreamOutOfOrder
                    | Relation::BrokenRule
            )
        )
    {
        (2.0, k.c.warning.fg)
    } else if matches!(rel, Some(Relation::Upstream)) {
        (2.0, k.c.info.fg)
    } else if rel == Some(Relation::Downstream) {
        (2.0, k.c.border_base)
    } else if outdated {
        (2.0, k.c.warning.fg)
    } else {
        (3.0, hue(s.mod_colour(m).unwrap_or(m.category)))
    };
    let mut a11y = format!("{}, #{place}", m.name);
    if !d.incompatible_active.is_empty() {
        a11y.push_str(&format!(", {}", tr("incompatible")));
    }
    let unmet = d.missing_count + d.inactive_req_count;
    if unmet > 0 {
        a11y.push_str(&format!(", {}", tr_n!(unmet, "{} error", "{} errors")));
    }
    if has_order_warn {
        a11y.push_str(&format!(", {}", tr("out of order")));
    }
    if !d.required_by_active.is_empty() {
        a11y.push_str(&tr_n!(
            d.required_by_active.len(),
            ", required by {} mod",
            ", required by {} mods"
        ));
    }
    let mut r = mod_frame(
        s,
        uid,
        m,
        FrameStyle {
            selected,
            h: row_height(s, Side::Active, None),
            rail_w,
            rail_color: rail,
            rel,
            a11y,
            k,
        },
    )
    .child(inner);
    // Dropping a mod on a load-order row puts it just above that row.
    r = r.on_payload_drop_as(move |s: &mut App, d: &ModDrag, _, _: &mut Tx| {
        let carried = carried_with(s, d.0);
        // Shown by a column, a row says nothing about where to load: a mod from the other list
        // is only activated, and a move within this one is refused (and said so).
        let inactive = |s: &App, u: u32| {
            s.mods
                .place(u)
                .is_some_and(|(side, _)| side == Side::Inactive)
        };
        if s.mods.active_by().is_some() && carried.iter().all(|&u| inactive(s, u)) {
            let mods = crate::selection::names(&carried);
            act(s, Action::ActivateMods { mods });
            return;
        }
        if carried.len() > 1 {
            if !carried.contains(&uid) {
                let mods = crate::selection::names(&carried);
                act(
                    s,
                    Action::MoveModsBefore {
                        mods,
                        before: format!("#{uid}"),
                    },
                );
            }
            return;
        }
        let (Some(a), Some(b)) = (s.mods.get(d.0), s.mods.get(uid)) else {
            return;
        };
        let (name, before) = (a.name.clone(), b.name.clone());
        if d.0 != uid {
            act(s, Action::MoveBefore { name, before });
        }
    });
    r
}

#[allow(clippy::too_many_arguments)]
fn active_dep_slot(
    s: &App,
    uid: u32,
    m: &Mod,
    place: usize,
    d: &ModDeps,
    legacy_blocker: bool,
    legacy_order: bool,
    k: &Kit,
) -> El {
    let mut items: Vec<El> = Vec::new();
    if !d.incompatible_active.is_empty() {
        items.push(icon(&icons::BAN, 12.0).color(k.c.danger.fg));
    }
    let unmet = d.missing_count + d.inactive_req_count;
    if unmet > 0 || (legacy_blocker && d.incompatible_active.is_empty()) {
        let mut badge = row()
            .gap(2.0)
            .center_y()
            .child(icon(&lucide::CIRCLE_ALERT, 12.0).color(k.c.danger.fg));
        if unmet > 1 {
            badge = badge.child(
                text(unmet.to_string())
                    .font(k.ty.text_xsmall_medium)
                    .color(k.c.danger.fg),
            );
        }
        items.push(badge);
    }
    if items.len() < 2 && (d.has_order_warning() || legacy_order) {
        items.push(icon(&lucide::SORT, 12.0).color(k.c.warning.fg));
    }
    if items.len() < 2 && !d.required_by_active.is_empty() {
        let count = d.required_by_active.len();
        items.push(
            row()
                .gap(2.0)
                .center_y()
                .child(icon(&icons::CORNER_DOWN_RIGHT, 10.0).color(k.c.text_faint))
                .child(
                    text(count.to_string())
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint),
                ),
        );
    }
    if items.is_empty() {
        return el().w(DEP_W);
    }
    let mut slot = row()
        .key(format!("mod-{uid}-dep"))
        .w(DEP_W)
        .justify_end()
        .gap(5.0)
        .center_y()
        .children(items)
        .help(dep_help_active(s, m, place, d));
    if d.has_blocker() || d.has_order_warning() || legacy_blocker || legacy_order {
        slot = slot
            .role("button")
            .label(tr!("Inspect dependencies for {}", m.name.clone()))
            .on_press(move |s: &mut App| {
                s.selected = Some(uid);
                act(
                    s,
                    Action::DetailsTab {
                        tab: DetailsTab::Order,
                    },
                );
            });
    }
    slot
}

fn minimap(side: Side, ticks: &[MinimapTick], k: &Kit) -> Option<El> {
    if ticks.is_empty() {
        return None;
    }
    let mut track = col()
        .key(format!("list-{}-minimap", side.key()))
        .w(5.0)
        .h_full()
        .py(2.0);
    let mut prev = 0.0f32;
    for (i, t) in ticks.iter().enumerate() {
        let color = match t.tone {
            TickTone::Danger => k.c.danger.fg,
            TickTone::Warning => k.c.warning.fg,
            TickTone::Info => k.c.info.fg,
            TickTone::Muted => k.c.border_strong,
        };
        let gap = (t.frac - prev).max(0.001);
        track = track.child(el().grow(gap).min_h(0.0)).child(
            el().key(format!("list-{}-tick-{i}", side.key()))
                .w(4.0)
                .h(2.5)
                .radius(1.0)
                .fill(color),
        );
        prev = t.frac;
    }
    let tail = (1.0 - prev).max(0.001);
    Some(track.child(el().grow(tail).min_h(0.0)))
}

fn dep_prompt_bar(s: &App, k: &Kit) -> Option<El> {
    let prompt = s.dep_prompt.as_ref()?;
    let mod_name = |u: u32| {
        s.mods
            .get(u)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("#{u}"))
    };
    let sample_list = |uids: &[u32]| -> String {
        let shown: Vec<String> = uids.iter().take(2).copied().map(&mod_name).collect();
        if uids.len() > 2 {
            format!("{}, +{}", shown.join(", "), uids.len() - 2)
        } else {
            shown.join(", ")
        }
    };

    let (tone, bg, summary, primary, secondary, dismiss_label) = match prompt {
        DepPrompt::NeedsInactive { target, needed } => {
            let t = *target;
            let n = needed.len();
            let summary = tr_count!(
                n,
                "{} needs {} inactive mod ({})",
                "{} needs {} inactive mods ({})",
                mod_name(t),
                n,
                sample_list(needed)
            );
            let p = Button::new(tr!("+ Activate {} needed", n))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::ActivateWithRequirements {
                            name: format!("#{t}"),
                        },
                    )
                })
                .build(k)
                .key("dep-prompt-primary");
            let sec = Button::new(tr("Undo"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::Undo))
                .build(k)
                .key("dep-prompt-secondary");
            (
                k.c.info.fg,
                k.c.info.bg,
                summary,
                Some(p),
                Some(sec),
                tr("Dismiss"),
            )
        }
        DepPrompt::GuardDeactivate { target, dependents } => {
            let t = *target;
            let k_n = dependents.len();
            let full = mod_name(t);
            let summary = tr_count!(
                k_n,
                "{} is required by {} active mod ({})",
                "{} is required by {} active mods ({})",
                full,
                k_n,
                sample_list(dependents)
            );
            let p = Button::new(tr!("Deactivate all {}", k_n + 1))
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::DeactivateWithDependents {
                            name: format!("#{t}"),
                        },
                    )
                })
                .build(k)
                .key("dep-prompt-primary");
            let sec = Button::new(tr("Only this mod"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::DeactivateForce {
                            name: format!("#{t}"),
                        },
                    )
                })
                .build(k)
                .key("dep-prompt-secondary");
            (
                k.c.warning.fg,
                k.c.warning.bg,
                summary,
                Some(p),
                Some(sec),
                tr("Cancel"),
            )
        }
        DepPrompt::MissingDep { target, missing } => {
            let first = missing.first().cloned().unwrap_or_default();
            let extra = if missing.len() > 1 {
                format!(" ({})", tr!("+{} more", missing.len() - 1))
            } else {
                String::new()
            };
            let summary = format!(
                "{}{extra}",
                tr!("{} needs missing {}", mod_name(*target), first.clone())
            );
            let pkg = first;
            let p = Button::new(tr("Find"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::FindDependency {
                            package_id: pkg.clone(),
                        },
                    )
                })
                .build(k)
                .key("dep-prompt-primary");
            let sec = Button::new(tr("Undo"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::Undo))
                .build(k)
                .key("dep-prompt-secondary");
            (
                k.c.danger.fg,
                k.c.danger.bg,
                summary,
                Some(p),
                Some(sec),
                tr("Dismiss"),
            )
        }
        DepPrompt::ActiveClash { target, clashes } => {
            let clash = clashes[0];
            let summary = tr!(
                "{} is incompatible with active {}",
                mod_name(*target),
                mod_name(clash)
            );
            let p = Button::new(tr!("Deactivate {}", mod_name(clash)))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::Deactivate {
                            name: format!("#{clash}"),
                        },
                    )
                })
                .build(k)
                .key("dep-prompt-primary");
            let sec = Button::new(tr("Undo"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::Undo))
                .build(k)
                .key("dep-prompt-secondary");
            (
                k.c.danger.fg,
                k.c.danger.bg,
                summary,
                Some(p),
                Some(sec),
                tr("Dismiss"),
            )
        }
        DepPrompt::PlayBlocked { count, first } => {
            let u = *first;
            let summary = tr_n!(
                *count,
                "{} blocking issue in the load order before launching RimWorld",
                "{} blocking issues in the load order before launching RimWorld"
            );
            let p = Button::new(tr("Launch anyway"))
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::PlayForce))
                .build(k)
                .key("dep-prompt-primary");
            let sec = Button::new(tr("Inspect"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    super::go(
                        s,
                        Action::Select {
                            name: format!("#{u}"),
                        },
                        tx,
                    )
                })
                .build(k)
                .key("dep-prompt-secondary");
            (
                k.c.danger.fg,
                k.c.danger.bg,
                summary,
                Some(p),
                Some(sec),
                tr("Dismiss"),
            )
        }
    };

    Some(
        el().w_full()
            .px(10.0)
            .py(6.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_weak)
            .child(
                row()
                    .key("dep-prompt")
                    .role("status")
                    .label(summary.clone())
                    .w_full()
                    .min_h(34.0)
                    .pl(10.0)
                    .pr(6.0)
                    .py(4.0)
                    .gap(8.0)
                    .center_y()
                    .radius(4.0)
                    .fill(bg)
                    .border_sides([0.0, 0.0, 0.0, 2.0], tone)
                    .child(icon(&lucide::INFO, 14.0).color(tone))
                    .child(
                        text(summary)
                            .font(k.ty.small_medium)
                            .color(k.c.text_base)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .children(primary)
                    .children(secondary)
                    .child(
                        IconButton::new(&icons::CLOSE)
                            .variant(IconButtonVariant::GhostMuted)
                            .control_size(ControlSize::Small)
                            .label(tr(dismiss_label))
                            .on_press(|s: &mut App| act(s, Action::DismissPrompt))
                            .build(k)
                            .key("dep-prompt-dismiss"),
                    ),
            ),
    )
}

/// A mod's preview, cut to fill a 52×30 RimStack tile. Without an image, draws a crisp framed
/// category-tinted tile so the load order reads cleanly with or without Workshop previews.
fn thumbnail(pixels: Option<rune::Pixels>, uid: u32, m: &Mod, k: &Kit) -> El {
    let sf = surfaces();
    let frame = el().key(format!("mod-{uid}-thumb")).size(THUMB.0, THUMB.1);
    match pixels {
        Some(pixels) => frame
            .radius(4.0)
            .clip_rounded(4.0)
            .border(1.0, k.c.border_weak)
            .fill(sf.ctl)
            .pixels_fit(&pixels, rune::SurfaceFit::Fill),
        None => {
            let c = hue(m.category);
            frame
                .radius(4.0)
                .fill(sf.ctl)
                .border(1.0, c.alpha(0.32))
                .child(
                    el().w_full()
                        .h_full()
                        .radius(4.0)
                        .fill(c.alpha(0.15))
                        .center()
                        .child(icon(icons::category(m.category), 15.0).color(c)),
                )
        }
    }
}
