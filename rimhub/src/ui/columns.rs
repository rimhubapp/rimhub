//! The load order's column headings, cells and menus. A heading orders the view when pressed and
//! moves its column when dragged; dragging its left edge sizes it. The logic is in
//! `crate::columns`; this only builds actions.

use crate::language::tr;
use crate::tr;
use rimstack_core::mods::columns as kept;
use rimstack_core::mods::list::{Mod, SortKey};
use rune::{Cursor, Drag, El, Icon, Phase, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Menu, MenuItem,
};

use super::rows::{AUTHOR_FRAC, CAT_ICON_W, COLUMNS, NAME_MIN_W, PLACE_W, THUMB, secondary};
use super::{act, lucide, menus};
use crate::app::{Action, App};
use crate::columns::{self, Fit, KEYS};
use crate::inactive;
use crate::model::Side;
use crate::prefs::ModColumn;

/// Lucide's columns-3, for the columns menu.
static COLUMNS_ICON: Icon = Icon {
    name: "lucide-columns-3",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="M15 3v18"/></g>"#,
};

/// A heading being dragged to another place.
#[derive(Clone, Copy, Debug)]
struct ColumnDrag(ModColumn);

/// How far an arrow key sizes a column.
const STEP: u16 = 8;

/// The name's share of the free room: all of it unless the author column splits it.
pub fn name_grow(fit: &Fit) -> f32 {
    let shares = fit.shown.contains(&(ModColumn::Author, None));
    if shares { 1.0 - AUTHOR_FRAC } else { 1.0 }
}

/// A column's box, the same in the heading and in every row.
fn sized(el: El, width: Option<f32>) -> El {
    match width {
        Some(w) => el.w(w),
        None => el
            .w(0.0)
            .grow(AUTHOR_FRAC)
            .min_w(crate::columns::AUTHOR_MIN),
    }
}

fn numeric(column: ModColumn) -> bool {
    matches!(
        column,
        ModColumn::Load | ModColumn::Size | ModColumn::Dependencies
    )
}

pub(super) fn short(column: ModColumn) -> &'static str {
    match column {
        ModColumn::Load => tr("Load"),
        ModColumn::Dependencies => tr("Deps"),
        other => tr(other.label()),
    }
}

/// A row's cell for `column`. `slowest` is the longest load time on show, which the bars under
/// load times are measured against.
#[allow(clippy::too_many_arguments)]
pub fn cell(
    s: &App,
    uid: u32,
    m: &Mod,
    column: ModColumn,
    width: Option<f32>,
    selected: bool,
    slowest: u32,
    now: u64,
    k: &Kit,
) -> El {
    let said = columns::said(s, m, column, now);
    let key = format!("mod-{uid}-{}", column.key());
    let number = |said: String| {
        text(said)
            .font(k.ty.small)
            .font_features([(*b"tnum", 1)])
            .color(secondary(k, selected))
    };
    if column == ModColumn::Tags {
        return sized(tag_chips(m, selected, k), width).key(key);
    }
    if !numeric(column) {
        let cell = number(said).truncate().key(key);
        return sized(cell, width);
    }
    let w = width.unwrap_or(0.0);
    let mut cell = col()
        .key(key)
        .w(w)
        .items_end()
        .gap(1.0)
        .child(number(said.clone()));
    if column == ModColumn::Load
        && let Some(t) = m.load_micros.filter(|_| slowest > 0)
    {
        let part = t as f32 / slowest as f32;
        cell = cell.help(tr!("{} at the game's last start", said)).child(
            el().w((w * part).max(2.0))
                .h(2.0)
                .radius(1.0)
                .fill(k.c.text_muted.alpha(0.55)),
        );
    }
    cell
}

/// A mod's tags as small chips in one line: the first (cut short if it must be) and "+N" for
/// the rest, which the tooltip lists.
fn tag_chips(m: &Mod, selected: bool, k: &Kit) -> El {
    let Some(first) = m.tags.first() else {
        return row()
            .center_y()
            .child(text("—").font(k.ty.small).color(secondary(k, selected)));
    };
    let chip = el()
        .px(6.0)
        .py(1.0)
        .radius(4.0)
        .fill(k.c.hover)
        .shrink()
        .min_w(0.0)
        .child(
            text(first.clone())
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_muted)
                .truncate(),
        );
    let more = m.tags.len() - 1;
    row()
        .gap(4.0)
        .center_y()
        .label(m.tags.join(", "))
        .help(m.tags.join(", "))
        .child(chip)
        .children((more > 0).then(|| {
            text(format!("+{more}"))
                .font(k.ty.text_xsmall)
                .color(secondary(k, selected))
        }))
}

fn arrow(down: bool, k: &Kit) -> El {
    let glyph = if down {
        &lucide::CHEVRON_DOWN
    } else {
        &lucide::CHEVRON_UP
    };
    icon(glyph, 10.0).color(k.c.text_base)
}

/// A heading that orders the view by `key` when pressed.
fn heading(s: &App, side: Side, label: &str, key: SortKey, end: bool, k: &Kit) -> El {
    let now = match side {
        Side::Active => s.mods.active_by(),
        Side::Inactive => s.mods.inactive_by(),
    };
    let on = now.filter(|(by, _)| *by == key);
    let then = kept::kept(columns::pressed(now, key));
    let name = text(label.to_owned())
        .font(k.ty.text_xsmall)
        .color(if on.is_some() {
            k.c.text_base
        } else {
            k.c.text_muted
        })
        .shrink()
        .min_w(0.0)
        .truncate();
    let mut said = tr!("Order by {}", label);
    if on.is_some() {
        said = format!("{label}, {}", inactive::said(now));
    }
    let mut cell = row()
        .h_full()
        .gap(2.0)
        .center_y()
        .role("columnheader")
        .label(said)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| {
            let by = then.clone();
            act(
                s,
                match side {
                    Side::Active => Action::ActiveOrder { by },
                    Side::Inactive => Action::InactiveOrder { by },
                },
            );
        });
    if end {
        cell = cell.justify_end();
    }
    cell.child(name)
        .children(on.map(|(_, down)| arrow(down, k)))
}

/// An optional column's heading and the edge that sizes it.
fn column_heading(s: &App, side: Side, column: ModColumn, width: Option<f32>, k: &Kit) -> El {
    let key = format!("{}-column-{}", side.key(), column.key());
    let end = numeric(column);
    let cell = match column
        .sort_key()
        .filter(|by| side == Side::Active || inactive::KEYS.contains(by))
    {
        Some(by) => heading(s, side, short(column), by, end, k),
        None => {
            let mut cell = row()
                .h_full()
                .center_y()
                .role("columnheader")
                .label(tr(column.label()))
                .focusable(true)
                .child(
                    text(short(column))
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_muted)
                        .truncate(),
                );
            if end {
                cell = cell.justify_end();
            }
            cell
        }
    };
    let cell = cell
        .key(key.clone())
        .w_full()
        .help(tr(
            "Press to order the list by this column, drag to move it (or Ctrl+Left, Ctrl+Right), right-click to choose columns",
        ))
        .drag_payload(ColumnDrag(column))
        .drag_preview_label(tr(column.label()))
        .accepts_payload(move |_: &App, d: &rune::DragPayload| {
            d.downcast_ref::<ColumnDrag>()
                .is_some_and(|c| c.0 != column)
        })
        .on_payload_drop_as(move |s: &mut App, d: &ColumnDrag, _, _: &mut Tx| {
            // From where the dragged column is to where this one is, counting those on show.
            let order = s.settings.prefs.shown_columns();
            let at = |c: ModColumn| order.iter().position(|&o| o == c);
            if let (Some(from), Some(to)) = (at(d.0), at(column)) {
                let by = to as i32 - from as i32;
                act(s, Action::ModColumnMove { column: d.0, by });
            }
        })
        .on_secondary_press(move |s: &mut App, _, _: &mut Tx| s.menu = Some(columns_key(side)))
        .on_key(move |s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| {
            let by = match ev.key {
                rune::Key::Left => -1,
                rune::Key::Right => 1,
                _ => return false,
            };
            if !(ev.mods.ctrl || ev.mods.cmd) {
                return false;
            }
            act(s, Action::ModColumnMove { column, by });
            true
        });
    sized(el(), width)
        .key(format!("{key}-box"))
        .h_full()
        .on_layout(move |s: &mut App, rect: [f32; 4]| {
            s.columns.drawn.insert((side, column), rect[2]);
        })
        .child(cell)
        .child(edge(side, column, k))
}

fn drawn(s: &App, side: Side, column: ModColumn) -> u16 {
    s.columns
        .drawn
        .get(&(side, column))
        .copied()
        .unwrap_or(0.0)
        .round() as u16
}

/// Over the gap before a column: dragged left it grows, the name giving up the room; clicked
/// twice it takes its usual width again.
fn edge(side: Side, column: ModColumn, k: &Kit) -> El {
    let focus = k.c.text_muted;
    el().key(format!("{}-column-{}-edge", side.key(), column.key()))
        .absolute(-8.0, 0.0)
        .w(8.0)
        .h(COLUMNS)
        .role("separator")
        .label(tr!("Size the {} column", tr(column.label())))
        .help(tr(
            "Drag to size the column; double-click for its usual width",
        ))
        .focusable(true)
        .cursor(Cursor::ResizeColumn)
        .child(
            el().absolute(3.0, 5.0)
                .w(1.0)
                .h(COLUMNS - 10.0)
                .fill(k.c.border_weak)
                .hover(focus),
        )
        .on_drag(move |s: &mut App, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                d.data = f32::from(drawn(s, side, column));
                return;
            }
            if d.data <= 0.0 || d.dx.abs() < 1.0 {
                return;
            }
            let to = if d.cancelled() { d.data } else { d.data - d.dx };
            let width = Some(to.max(0.0).round() as u16);
            act(s, Action::ModColumnWidth { column, width });
        })
        .on_double_press(move |s: &mut App| {
            act(
                s,
                Action::ModColumnWidth {
                    column,
                    width: None,
                },
            )
        })
        .on_key(move |s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| {
            let width = match ev.key {
                rune::Key::Left => drawn(s, side, column).saturating_add(STEP),
                rune::Key::Right => drawn(s, side, column).saturating_sub(STEP),
                _ => return false,
            };
            act(
                s,
                Action::ModColumnWidth {
                    column,
                    width: Some(width),
                },
            );
            true
        })
}

/// The column headings, aligned with the rows' cells.
pub fn header(s: &App, side: Side, fit: &Fit, k: &Kit) -> El {
    let active = side == Side::Active;
    let sorted = s.mods.active_by().is_some();
    let place = row()
        .key("active-column-place")
        .w(PLACE_W)
        .h_full()
        .justify_end()
        .center_y()
        .role("columnheader")
        .label(tr("Load order"))
        .help(tr("The load order itself"))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut App| act(s, Action::ActiveOrder { by: String::new() }))
        .child(text("#").font(k.ty.text_xsmall).color(if sorted {
            k.c.text_muted
        } else {
            k.c.text_base
        }));
    row()
        .key(format!("{}-columns", side.key()))
        .w_full()
        .h(COLUMNS)
        .pl(if active { 17.0 } else { 19.0 })
        .pr(if active { 14.0 } else { 10.0 })
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .on_layout(move |s: &mut App, rect: [f32; 4]| s.columns.room[side.index()] = rect[2])
        .children(active.then_some(place))
        .child(el().w(CAT_ICON_W))
        .children(active.then(|| el().w(THUMB.0)))
        // The menus sit in the name's heading, the one box with room at any width, so they
        // never push a column or the panel's own buttons off the edge.
        .child(
            row()
                .w(0.0)
                .grow(name_grow(fit))
                .min_w(NAME_MIN_W)
                .h_full()
                .center_y()
                .child(
                    heading(s, side, tr("Name"), SortKey::Name, false, k)
                        .key(format!("{}-column-name", side.key()))
                        .shrink()
                        .min_w(0.0),
                )
                .child(el().grow(1.0).min_w(0.0))
                .children(active.then(|| order_trigger(s, k)))
                .child(columns_trigger(s, side, k)),
        )
        .children(
            fit.shown
                .iter()
                .map(|&(column, width)| column_heading(s, side, column, width, k)),
        )
}

/// While the list is shown by a column: says so, and that the order is as it was, with the way
/// back.
pub fn sorted_bar(s: &App, k: &Kit) -> Option<El> {
    let by = s.mods.active_by()?;
    Some(
        row()
            .key("active-sorted")
            .role("status")
            .w_full()
            .min_h(30.0)
            .py(3.0)
            .pl(12.0)
            .pr(8.0)
            .gap(8.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
            .child(
                text(tr!(
                    "Shown by {}. The load order is unchanged.",
                    inactive::said(Some(by)).to_lowercase()
                ))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
            )
            .child(
                Button::new(tr("Back to load order"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::ActiveOrder { by: String::new() }))
                    .build(k)
                    .key("active-order-reset"),
            ),
    )
}

fn order_trigger(s: &App, k: &Kit) -> El {
    let now = s.mods.active_by();
    let said = match now {
        Some(_) => inactive::said(now),
        None => tr("Load order").into(),
    };
    let button = IconButton::new(&super::inactive::ORDER)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr!("Show the load order by: {}", said))
        .help(tr!("Order: {}", said))
        .pressed(now.is_some())
        .expanded(s.menu == Some(menus::ACTIVE_ORDER))
        .on_press(|s: &mut App| menus::toggle(s, menus::ACTIVE_ORDER))
        .build(k);
    menus::trigger(s, menus::ACTIVE_ORDER, button, k)
}

pub fn order_menu(s: &App, m: Menu) -> Menu {
    let now = s.mods.active_by();
    let m = m.group_label(tr("Show the load order by"));
    std::iter::once(None)
        .chain(KEYS.into_iter().map(Some))
        .fold(m, |m, key| {
            let on = now.map(|(k, _)| k) == key;
            // Picking the key on show again turns it round; the load order has its own line.
            let then = key.map_or_else(String::new, |key| {
                kept::kept(columns::pressed(now, key).or_else(|| columns::pressed(None, key)))
            });
            let label = match key {
                None => tr("Load order"),
                Some(SortKey::Load) => tr("Slowest to load"),
                Some(key) => tr(inactive::label(Some(key))),
            };
            let mut item = MenuItem::new(label)
                .key(format!(
                    "menu-active-order-{}",
                    key.map_or("load-order", |k| k.key())
                ))
                .checked(on)
                .on_select(move |s: &mut App| {
                    s.menu = None;
                    act(s, Action::ActiveOrder { by: then.clone() });
                });
            if key == Some(SortKey::Group) {
                item = item.description(tr("Under headings"));
            } else if let (true, Some((key, down))) = (on, now) {
                item = item.shortcut(tr(inactive::way(key, down)));
            }
            m.item(item)
        })
}

fn columns_key(side: Side) -> &'static str {
    match side {
        Side::Active => menus::COLUMNS,
        Side::Inactive => menus::INACTIVE_COLUMNS,
    }
}

fn columns_trigger(s: &App, side: Side, k: &Kit) -> El {
    let key = columns_key(side);
    let button = IconButton::new(&COLUMNS_ICON)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Choose columns"))
        .help(tr("Choose columns"))
        .expanded(s.menu == Some(key))
        .on_press(move |s: &mut App| menus::toggle(s, key))
        .build(k);
    menus::trigger(s, key, button, k)
}

/// Every column, ticked while on; the menu stays open for more than one.
pub fn columns_menu(s: &App, side: Side, m: Menu) -> Menu {
    let fit = columns::shown(s, side);
    let timed = columns::timed(s);
    let m = m.group_label(tr("Columns"));
    ModColumn::ordered(&s.settings.prefs.column_order)
        .into_iter()
        .fold(m, |m, column| {
            let on = s.settings.prefs.shows_column(column);
            let mut item = MenuItem::new(tr(column.label()))
                .key(format!("menu-column-{}", column.key()))
                .checked(on)
                .on_select(move |s: &mut App| {
                    act(s, Action::ModColumn { column, on: !on });
                });
            if on && fit.dropped.contains(&column) {
                item = item.description(tr(match side {
                    Side::Active => "No room: widen the load order",
                    Side::Inactive => "No room: widen the Inactive list",
                }));
            } else if column == ModColumn::Load && !timed {
                item = item.description(tr("No load times recorded yet")).help(tr(
                    "Load times come from the Loading Progress mod: activate it, tick “Track startup loading impact” and “Automatically save startup impact report” in its settings, then start the game.",
                ));
            }
            m.item(item)
        })
        .separator()
        .item(
            MenuItem::new(tr("Reset widths and order"))
                .key("menu-columns-reset")
                .icon(&super::icons::UNDO)
                .on_select(|s: &mut App| {
                    s.menu = None;
                    act(s, Action::ModColumnsReset);
                }),
        )
}
