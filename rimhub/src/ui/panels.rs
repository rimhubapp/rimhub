//! Each panel: a header that carries the controls for what's in it, and its body. Panels sit
//! edge to edge with hairlines between them. Customizing the layout swaps every header for a
//! title bar that drags the panel, with maximize and close.

use crate::language::tr;
use crate::{tr, tr_n};
use rimstack_core::mods::list::Category;
use rune::{Color, Cursor, El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, TextInput};

use super::{act, empty, icons, lucide, menus, rows, surfaces};
use crate::app::{Action, App};
use crate::layout::{Panel, PanelDrag};
use crate::model::Side;
use crate::workbench::{Inspector, View};

/// Every panel header's height.
pub const HEADER: f32 = 34.0;

pub fn panel(s: &App, p: Panel, k: &Kit) -> El {
    let sf = surfaces();
    let body = match p {
        Panel::Inactive => rows::list(s, Side::Inactive, k),
        Panel::Active => rows::list(s, Side::Active, k),
        Panel::Details => match s.view() {
            View::Sort => super::inspector::sort_preview(s, k),
            View::Issues => super::inspector::issues(s, k),
            View::Details => super::details::details(s, k),
            View::Hunt => super::hunt::view(s, k),
        },
        Panel::Swipe => swipe(s, k),
        Panel::Overview => overview(s, k),
        Panel::Sort => super::inspector::sort_preview(s, k),
        Panel::Lists => super::lists::body(s, k),
        Panel::Downloads => super::downloads::body(s, k),
        Panel::Settings => super::settings::body(s, k),
        Panel::Logs => super::logs::body(s, k),
        Panel::Saves => super::saves::body(s, k),
        Panel::Find => super::find::body(s, k),
        Panel::Workshop => super::workshop::body(s, k),
        Panel::Hub => super::hub::body(s, k),
        Panel::Textures => super::textures::body(s, k),
        Panel::Stats => super::stats::body(s, k),
        Panel::ModSettings => super::mod_settings::body(s, k),
        Panel::Timelapse => super::timelapse::body(s, k),
        Panel::Survey => super::survey::body(s, k),
        Panel::Answers => super::answers::body(s, k),
        Panel::Assistant => super::assistant::body(s, k),
    };
    // Three-tier depth from RimStack: focal work areas sit on `win`, side panels sit on `panel`.
    let surface = match p {
        Panel::Active
        | Panel::Downloads
        | Panel::Logs
        | Panel::Settings
        | Panel::Swipe
        | Panel::Saves
        | Panel::Stats
        | Panel::Find
        | Panel::Survey
        | Panel::Answers
        | Panel::Hub
        | Panel::Assistant
        | Panel::Workshop => sf.win,
        Panel::Textures => sf.win,
        Panel::Inactive | Panel::Details | Panel::Overview | Panel::Sort | Panel::Lists => sf.panel,
        Panel::ModSettings => sf.panel,
        Panel::Timelapse => sf.win,
    };
    // A screen of one panel (Downloads, Logs, Settings) needs no header naming it: the tab does.
    // Nor does a redesigned page beside others: it carries its own title.
    let titled = matches!(
        p,
        Panel::Lists
            | Panel::Saves
            | Panel::Stats
            | Panel::Downloads
            | Panel::Logs
            | Panel::Find
            | Panel::Textures
            | Panel::ModSettings
            | Panel::Timelapse
            | Panel::Workshop
            | Panel::Hub
            | Panel::Answers
            | Panel::Settings
    );
    let alone = (s.layout.panes().len() == 1 && !matches!(p, Panel::Active | Panel::Inactive))
        || (titled && s.screen != crate::layout::Screen::Mods);
    let header = match (s.is_customizing(), alone) {
        (true, _) => Some(grip_bar(s, p, k)),
        (false, true) => None,
        (false, false) => Some(header(s, p, k)),
    };
    let key = format!("panel-{}-card", p.key());
    let card = col()
        .key(key.clone())
        .role("region")
        .label(tr(p.title()))
        .w_full()
        .h_full()
        .min_h(0.0)
        .min_w(0.0)
        .fill(surface)
        .clip_rounded(0.0)
        .children(header)
        .children(super::inactive::strip(s, p, k))
        .child(body.grow(1.0).min_h(0.0));
    super::tour::mark(s, card, &key)
}

fn count_of(s: &App, side: Side) -> String {
    let (shown, all) = (s.mods.matched(side), s.mods.list(side).len());
    if shown == all {
        thousands(all)
    } else {
        tr!("{} of {}", thousands(shown), thousands(all))
    }
}

fn thousands(n: usize) -> String {
    super::logs::thousands(n)
}

/// The strip every header is drawn on.
fn bar(key: String, k: &Kit) -> El {
    row()
        .key(key)
        .w_full()
        .h(HEADER)
        .pl(12.0)
        .pr(6.0)
        .gap(6.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
}

fn title(t: &str, k: &Kit) -> El {
    text(t.to_owned())
        .font(k.ty.ui_medium)
        .color(k.c.text_strong)
        .truncate()
        // A title is the last thing in a header to give way: the filter box, chips and column
        // headings shrink first.
        .shrink_by(0.02)
}

fn count(c: String, k: &Kit) -> El {
    // The count gives way before the title does.
    text(c)
        .font(k.ty.small)
        .color(k.c.text_muted)
        .truncate()
        .shrink_by(2.0)
}

fn header(s: &App, p: Panel, k: &Kit) -> El {
    let key = format!("panel-{}-header", p.key());
    match p {
        Panel::Inactive => inactive_header(s, key, k),
        Panel::Active => active_header(s, key, k),
        Panel::Details | Panel::Sort => inspector_header(s, p, key, k),
        _ => {
            let n = match p {
                Panel::Swipe => Some(tr!("{} left", s.swipe_left())),
                Panel::Lists => Some(super::lists::count(s)),
                Panel::Downloads => super::downloads::count(s),
                Panel::Logs => super::logs::count(s),
                Panel::Saves => super::saves::count(s),
                Panel::Stats => super::stats::count(s),
                Panel::Survey => super::survey::count(s),
                Panel::Find => super::find::count(s),
                Panel::Workshop => super::workshop::count(s),
                Panel::Hub => super::hub::count(s),
                Panel::Textures => super::textures::count(s),
                _ => None,
            };
            bar(key, k)
                .child(title(tr(p.title()), k))
                .children(n.map(|c| count(c, k)))
        }
    }
}

/// The filter both lists share: in Inactive's header, or the load order's when Inactive is
/// closed. Ctrl+F reaches it from anywhere on the Mods screen.
pub fn filter(s: &App, narrow: bool, k: &Kit) -> El {
    // With terms already in the filter (shown as pills under the header), typing adds to them.
    // In a narrow header the box shrinks to its magnifier, so no hint is left to be cut.
    let placeholder = match (narrow, s.filter_pills.is_empty()) {
        (true, _) => "",
        (false, true) => tr("Filter mods (Ctrl+F)"),
        (false, false) => tr("Add to the filter (Ctrl+F)"),
    };
    let mut input = TextInput::new(&s.filter)
        .placeholder(placeholder)
        .label(tr("Filter both lists"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .on_edit(|s: &mut App| &mut s.filter)
        .on_change(|s: &mut App, _: &mut Tx| crate::filter::typed(s))
        .on_key(|s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| super::inactive::filter_key(s, ev));
    if !s.filter.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            // The pills have their own ×: this one empties what's typed.
            let text = s.filter_pills.join(" ");
            act(s, Action::Filter { text })
        });
    }
    input
        .build(k)
        .key("filter")
        .help(
            tr("Filter both lists by name, author, package ID or category, or by a word such as              is:new, is:workshop, has:code or author:name; ! leaves out (Ctrl+F)"),
        )
}

fn inactive_header(s: &App, key: String, k: &Kit) -> El {
    let worded = crate::filter::WORDS
        .iter()
        .any(|w| crate::filter::has_word(s.mods.filter(), w.word));
    let categories = IconButton::new(&lucide::FUNNEL)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Filter and categories"))
        .help(tr(
            "Show only new, Workshop, local mods and more; open or collapse categories",
        ))
        .pressed(worded)
        .expanded(s.menu == Some(menus::CATEGORIES))
        .on_press(|s: &mut App| menus::toggle(s, menus::CATEGORIES))
        .build(k);
    bar(key, k)
        .child(title(tr("Inactive"), k))
        .child(count(count_of(s, Side::Inactive), k).key("inactive-count"))
        .child(el().w(4.0))
        .child(
            filter(s, crate::columns::narrow_header(s, Side::Inactive), k)
                .grow(1.0)
                .shrink_by(4.0)
                .min_w(if crate::columns::narrow_header(s, Side::Inactive) {
                    34.0
                } else {
                    60.0
                }),
        )
        .children(super::inactive::reference_chip(s, k))
        .child(super::inactive::order_trigger(s, k))
        .child(menus::trigger(s, menus::CATEGORIES, categories, k))
}

/// The load order's header: its errors/warnings (and a way through them), history, Sort and Save,
/// with the rest under ⋯. Everything here acts on the load order below it.
fn active_header(s: &App, key: String, k: &Kit) -> El {
    let sf = surfaces();
    let compact = crate::columns::compact_active_header(s);
    let (errors, advisories) = s.issues();
    let issues = (!errors.is_empty() || !advisories.is_empty()).then(|| {
        let (n, label, fg, bg, glyph) = if !errors.is_empty() {
            let n = errors.len();
            let order_n = errors
                .iter()
                .filter(|p| matches!(p.kind, "order" | "dep_order" | "your_order"))
                .count();
            let blocker_n = n - order_n;
            let label = match (blocker_n, order_n) {
                (b, o) if b > 0 && o > 0 => {
                    format!(
                        "{} · {}",
                        tr_n!(b, "{} error", "{} errors"),
                        tr!("{} order", o)
                    )
                }
                (0, o) => tr!("{} order", o),
                (b, _) => tr_n!(b, "{} error", "{} errors"),
            };
            let (fg, bg, glyph) = if blocker_n > 0 {
                (k.c.danger.fg, k.c.danger.bg, &lucide::CIRCLE_ALERT)
            } else {
                (k.c.warning.fg, k.c.warning.bg, &lucide::SORT)
            };
            (n, label, fg, bg, glyph)
        } else {
            let n = advisories.len();
            (
                n,
                tr_n!(n, "{} advisory", "{} advisories"),
                k.c.info.fg,
                k.c.info.bg,
                &lucide::INFO,
            )
        };
        row()
            .key("active-issues-group")
            .gap(1.0)
            .center_y()
            .child(
                row()
                    .key("active-issues")
                    .role("button")
                    .label(tr!("{}: show issues", label.clone()))
                    .focusable(true)
                    .h(24.0)
                    .px(7.0)
                    .gap(4.0)
                    .center_y()
                    .radius(5.0)
                    .fill(bg)
                    .border(1.0, fg.alpha(0.35))
                    .hover(fg.alpha(0.22))
                    .child(icon(glyph, 12.0).color(fg))
                    .children((!compact).then(|| text(label).font(k.ty.small_medium).color(fg)))
                    .on_press(|s: &mut App| {
                        act(
                            s,
                            Action::Inspect {
                                view: Inspector::Issues,
                            },
                        )
                    })
                    .help(tr!("Show all {} issues in the inspector", n)),
            )
            .child(step(
                &lucide::CHEVRON_UP,
                -1,
                tr("Previous issue"),
                "issues-prev",
                k,
            ))
            .child(step(
                &icons::CHEVRON_DOWN,
                1,
                tr("Next issue"),
                "issues-next",
                k,
            ))
    });
    let undo = IconButton::new(&icons::UNDO)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Undo"))
        .help(tr("Undo (Ctrl + Z)"))
        .disabled(!s.mods.can_undo())
        .on_press(|s: &mut App| act(s, Action::Undo))
        .build(k)
        .key("undo");
    let redo = IconButton::new(&icons::REDO)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Redo"))
        .help(tr("Redo (Ctrl + Shift + Z)"))
        .disabled(!s.mods.can_redo())
        .on_press(|s: &mut App| act(s, Action::Redo))
        .build(k)
        .key("redo");
    let sorting = s.sort.is_some();
    let sort = row()
        .key("sort")
        .role("button")
        .label(tr("Sort"))
        .checked(sorting)
        .focusable(true)
        .h(24.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(5.0)
        .fill(sf.moved.alpha(if sorting { 0.24 } else { 0.14 }))
        .border(1.0, sf.moved.alpha(if sorting { 0.55 } else { 0.35 }))
        .hover(sf.moved.alpha(0.24))
        .child(icon(&lucide::SORT, 13.0).color(sf.moved))
        .child(text(tr("Sort")).font(k.ty.small_medium).color(sf.moved))
        .on_press(|s: &mut App| act(s, Action::Sort))
        .help(tr(
            "Work out the load order from the mods' rules; every move is shown before it's kept",
        ));
    let changes = s.mods.changes();
    let help = match (&s.game, s.is_saving()) {
        (_, true) => tr("Writing ModsConfig.xml").to_string(),
        (None, _) => tr("Made-up mods can't be saved: start with --installed").to_string(),
        (Some(_), _) => {
            tr("Write ModsConfig.xml; the previous one is kept beside it (Ctrl+S)").to_string()
        }
    };
    let save = Button::new(if s.is_saving() {
        tr("Saving…")
    } else {
        tr("Save")
    })
    .icon(&lucide::SAVE)
    // Play is the one filled button; unsaved changes outline Save instead.
    .variant(if changes > 0 {
        ButtonVariant::Outline
    } else {
        ButtonVariant::GhostMuted
    })
    .control_size(ControlSize::Small)
    .disabled(changes == 0 || s.game.is_none() || s.is_saving())
    .on_press(|s: &mut App| act(s, Action::Save))
    .build(k)
    .key("save")
    .help(help);
    let more = IconButton::new(&lucide::ELLIPSIS)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("More load order actions"))
        .help(tr("Revert, categories, customize the layout"))
        .expanded(s.menu == Some(menus::MORE))
        .on_press(|s: &mut App| menus::toggle(s, menus::MORE))
        .build(k);
    // Without Inactive beside it, the shared filter lives here.
    let filter = (!s.layout.contains(&Panel::Inactive)).then(|| {
        filter(s, compact, k)
            .w(200.0)
            .shrink_by(4.0)
            .min_w(if compact { 34.0 } else { 48.0 })
    });
    bar(key, k)
        .gap(4.0)
        .child(title(tr("Load order"), k))
        .child(count(count_of(s, Side::Active), k).key("active-count"))
        .children(issues.map(|i| el().pl(4.0).child(i)))
        .children(super::hunt::chip(s, k).map(|c| el().pl(4.0).child(c)))
        .child(el().grow(1.0).min_w(0.0))
        .children(filter)
        .children((!compact).then_some(undo))
        .children((!compact).then_some(redo))
        .child(super::tour::mark(s, sort, "sort"))
        .child(save)
        .child(menus::trigger(s, menus::MORE, more, k))
}

fn step(glyph: &'static rune::Icon, by: isize, label: &str, key: &str, k: &Kit) -> El {
    IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(label)
        .on_press_tx(move |s: &mut App, tx: &mut Tx| super::go(s, Action::IssueStep { by }, tx))
        .build(k)
        .key(key.to_owned())
}

/// The inspector's header names what it shows, with the way back to Details from Issues.
fn inspector_header(s: &App, p: Panel, key: String, k: &Kit) -> El {
    let view = if p == Panel::Sort {
        View::Sort
    } else {
        s.view()
    };
    let back = IconButton::new(&lucide::ARROW_LEFT)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Back to Details"))
        .on_press(|s: &mut App| {
            act(
                s,
                Action::Inspect {
                    view: Inspector::Details,
                },
            )
        })
        .build(k)
        .key("inspector-back");
    match view {
        View::Details => bar(key, k).child(title(tr("Details"), k)),
        View::Issues => {
            let (errors, advisories) = s.issues();
            bar(key, k)
                .pl(4.0)
                .child(back)
                .child(title(tr("Issues"), k))
                .child(count(
                    format!(
                        "{} · {}",
                        crate::tr_n!(errors.len(), "{} error", "{} errors"),
                        crate::tr_n!(advisories.len(), "{} advisory", "{} advisories")
                    ),
                    k,
                ))
        }
        View::Hunt => bar(key, k)
            .pl(4.0)
            .child(back)
            .child(title(tr("Mod hunt"), k))
            .children(super::hunt::header_count(s).map(|c| count(c, k))),
        View::Sort => bar(key, k).child(title(tr("Sort preview"), k)).children(
            s.sort
                .as_ref()
                .map(|p| count(crate::tr_n!(p.moves.len(), "{} move", "{} moves"), k)),
        ),
    }
}

/// While customizing: drag it to move the panel; double-click it to fill the window and again
/// to restore.
fn grip_bar(s: &App, p: Panel, k: &Kit) -> El {
    let maximized = s.layout.is_maximized(&p);
    let max = IconButton::new(if maximized {
        &icons::RESTORE
    } else {
        &icons::MAXIMIZE
    })
    .variant(IconButtonVariant::GhostMuted)
    .control_size(ControlSize::Small)
    .label(if maximized {
        tr("Restore layout")
    } else {
        tr("Fill the window")
    })
    .on_press(move |s: &mut App| act(s, Action::Maximize { panel: p }))
    .build(k)
    .key(format!("panel-{}-maximize", p.key()));
    let close = IconButton::new(&icons::CLOSE)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr!("Close {}", tr(p.title())))
        .on_press(move |s: &mut App| act(s, Action::Close { panel: p }))
        .build(k)
        .key(format!("panel-{}-close", p.key()));
    row()
        .key(format!("panel-{}-grip", p.key()))
        .w_full()
        .h(HEADER)
        .pl(8.0)
        .pr(4.0)
        .gap(8.0)
        .center_y()
        .fill(k.c.bg_accent.alpha(0.10))
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_focus.alpha(0.5))
        .cursor(Cursor::Grab)
        .help(tr(p.blurb()))
        .child(icon(&icons::GRIP, 14.0).color(k.c.icon_muted))
        .child(icon(icons::panel(p), 14.0).color(k.c.icon_muted))
        .child(title(tr(p.title()), k))
        .child(el().grow(1.0))
        .child(max)
        .child(close)
        .drag_payload(PanelDrag(p))
        .drag_preview_label(tr(p.title()))
        .on_double_press(move |s: &mut App| act(s, Action::Maximize { panel: p }))
}

/// A kind of hub news's colour: one of the category hues, so it reads on every surface the
/// categories do.
pub fn source_hue(source: crate::hub::Source) -> Color {
    use crate::hub::Source;
    crate::theme::hue(match source {
        Source::Steam => 2,
        Source::Commit => 3,
        Source::Release => 6,
        Source::About => 0,
        Source::RimWorld => 5,
        Source::You => 7,
    })
}

/// A category's colour: the same hue wherever the category shows, at the lightness the theme
/// in use reads it at.
pub fn hue(c: Category) -> Color {
    let at = Category::ALL.iter().position(|x| *x == c).unwrap_or(0);
    crate::theme::hue(at)
}

pub(super) fn field(label: &str, value: String, k: &Kit) -> El {
    row()
        .w_full()
        .gap(12.0)
        .child(
            text(label.to_owned())
                .font(k.ty.small)
                .color(k.c.text_faint)
                .w(96.0)
                .wrap(),
        )
        .child(
            text(value)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .shrink()
                .wrap(),
        )
}

pub(super) fn or_dash(s: &str) -> String {
    if s.is_empty() {
        "—".into()
    } else {
        s.to_owned()
    }
}

fn swipe(s: &App, k: &Kit) -> El {
    let Some(uid) = s.swipe_next() else {
        return empty::state(
            "swipe-done",
            &lucide::CHECK,
            tr("No more matching inactive mods"),
            None,
            k,
        )
        .child(
            Button::new(tr("Start over"))
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut App| act(s, Action::SwipeRestart))
                .build(k)
                .key("swipe-restart"),
        );
    };
    let m = s.mods.get(uid).expect("queued mods exist");
    let (at, of) = crate::swipe::count(s);
    let card = col()
        .key(format!("swipe-card-{uid}"))
        .w_full()
        .max_w(460.0)
        .padding(20.0)
        .gap(10.0)
        .radius(12.0)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_base)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(el().size(10.0, 10.0).radius(3.0).fill(hue(m.category)))
                .child(
                    text(tr(m.category.label()))
                        .font(k.ty.small_medium)
                        .color(k.c.text_muted),
                ),
        )
        .child(
            text(m.name.clone())
                .font(k.ty.body_medium)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(
            text(tr!("by {}", m.author.clone()))
                .font(k.ty.ui)
                .color(k.c.text_muted),
        )
        .child(field(tr("Version"), or_dash(&m.version), k))
        .child(field(tr("Game"), or_dash(&m.latest_game), k))
        .children(swipe_duplicates(s, uid, k))
        .child(swipe_links(s, uid, k));
    let buttons = row()
        .gap(10.0)
        .child(
            Button::new(tr("Skip  ←"))
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut App| act(s, Action::SwipeSkip))
                .build(k)
                .key("swipe-skip"),
        )
        .child(
            Button::new(tr("Add  →"))
                .variant(ButtonVariant::Submit)
                .on_press(|s: &mut App| act(s, Action::SwipeAdd))
                .build(k)
                .key("swipe-add"),
        );
    col()
        .key("swipe")
        .w_full()
        .items_center()
        .padding(16.0)
        .gap(14.0)
        .scroll(ScrollSpec::default())
        .child(
            text(tr!("{} of {}", at, of))
                .key("swipe-count")
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
        .children(swipe_photos(s, &m.name, k))
        .child(card)
        .child(buttons)
}

fn quiet(key: &str, label: &str, action: Action, k: &Kit) -> El {
    Button::new(label)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.to_owned())
}

/// The mod's own pictures, one at a time.
fn swipe_photos(s: &App, name: &str, k: &Kit) -> Option<El> {
    let shot = s.swipe.shots.get(s.swipe.at)?;
    let pixels = match shot {
        crate::swipe::Shot::File(path) => s.images.get(path, crate::images::HERO)?,
        crate::swipe::Shot::Painted(pixels) => pixels.clone(),
    };
    let n = s.swipe.shots.len();
    let steps = (n > 1).then(|| {
        row()
            .gap(8.0)
            .center_y()
            .child(
                quiet(
                    "swipe-photo-previous",
                    "‹",
                    Action::SwipePhoto { by: -1 },
                    k,
                )
                .label(tr("Previous picture")),
            )
            .child(
                text(tr!("{} of {}", s.swipe.at + 1, n))
                    .font(k.ty.small)
                    .color(k.c.text_faint),
            )
            .child(
                quiet("swipe-photo-next", "›", Action::SwipePhoto { by: 1 }, k)
                    .label(tr("Next picture")),
            )
    });
    Some(
        col()
            .key("swipe-photos")
            .w_full()
            .max_w(460.0)
            .items_center()
            .gap(4.0)
            .child(
                el().key("swipe-photo")
                    .role("img")
                    .label(tr!("Picture of {}", name))
                    .w_full()
                    .h(220.0)
                    .radius(8.0)
                    .clip_rounded(8.0)
                    .pixels_fit(&pixels, rune::SurfaceFit::Fit),
            )
            .children(steps),
    )
}

fn swipe_duplicates(s: &App, uid: u32, k: &Kit) -> Option<El> {
    let same = crate::swipe::duplicates(s, uid);
    (!same.is_empty()).then(|| {
        col()
            .key("swipe-duplicates")
            .w_full()
            .gap(2.0)
            .child(
                text(tr("Possible duplicates by name"))
                    .font(k.ty.small_medium)
                    .color(k.c.text_muted),
            )
            .children(same.into_iter().map(|said| {
                text(said)
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .w_full()
                    .wrap()
            }))
    })
}

/// A Workshop mod's page, watching it and unsubscribing from it.
fn swipe_links(s: &App, uid: u32, k: &Kit) -> El {
    let links = row().key("swipe-links").gap(4.0).flex_wrap();
    let Some(id) = crate::unsubscribe::workshop_id(s, uid) else {
        return links;
    };
    let name = format!("#{uid}");
    let watching = s.settings.prefs.workshop_watched.contains_key(&id);
    let steam = s.settings.prefs.workshop_in_steam;
    let links = links
        .child(quiet(
            "swipe-workshop",
            tr("Workshop"),
            Action::ModWorkshopPage {
                name: name.clone(),
                steam,
            },
            k,
        ))
        .child(quiet(
            "swipe-watch",
            tr(if watching { "Stop watching" } else { "Watch" }),
            Action::WorkshopWatch { id: Some(id) },
            k,
        ));
    if !crate::unsubscribe::available(s, uid) {
        return links;
    }
    links.child(quiet(
        "swipe-unsubscribe",
        tr("Unsubscribe…"),
        Action::Unsubscribe { mods: vec![name] },
        k,
    ))
}

/// Counts per category in the load order: an optional panel, docked while customizing. What
/// needs a look lives in the inspector's Issues view.
fn overview(s: &App, k: &Kit) -> El {
    let counts = s.mods.category_counts(Side::Active);
    let most = counts.iter().map(|(_, n)| *n).max().unwrap_or(1).max(1) as f32;
    let bars = counts
        .into_iter()
        .fold(col().key("overview-bars").gap(6.0), |c, (category, n)| {
            c.child(
                row()
                    .key(format!("overview-{}", category.key()))
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(
                        text(tr(category.label()))
                            .font(k.ty.small)
                            .color(k.c.text_muted)
                            .w(130.0)
                            .truncate(),
                    )
                    .child(
                        el().grow(1.0).h(6.0).radius(3.0).fill(k.c.layer_02).child(
                            el().w_frac(n as f32 / most)
                                .h_full()
                                .radius(3.0)
                                .fill(k.c.icon_faint),
                        ),
                    )
                    .child(
                        text(n.to_string())
                            .font(k.ty.small)
                            .color(k.c.text_base)
                            .w(32.0),
                    ),
            )
        });
    col()
        .key("overview")
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(
            text(tr("Load order by category"))
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        )
        .child(bars)
}
