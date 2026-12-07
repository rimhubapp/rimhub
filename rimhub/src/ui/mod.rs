//! The window: a toolbar (filter, layouts, the tray of closed panels, undo), the dock of panels,
//! and a status bar. Every interactive element has a stable key and an accessible name, so
//! `--tree` and an agent's script can find it by what it is, not where it is drawn.

mod details;
mod downloads;
mod empty;
mod icons;
mod lists;
pub mod logs;
mod lucide;
mod palette;
mod panels;
mod settings;
pub mod update;

use rune::{Color, Cursor, Cx, El, KeyEvent, Tx, col, el, icon, row, text};
use rune_kit::shell::Dock;
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, TextInput};

use crate::app::{Action, App};
use crate::layout::{self, Panel, PanelDrag, Preset, Screen};
use crate::model::Side;

/// The kit of the theme in use (see `theme`): `view` installs it at the start of each run.
pub fn kit() -> Kit {
    crate::theme::kit()
}

pub fn brand() -> Color {
    crate::theme::current().brand
}

/// An sRGB `0xrrggbb` as a colour. Themes now hold every colour, so only tests use it today;
/// kept because other work in progress may.
#[cfg_attr(not(test), allow(dead_code))]
pub fn hex(rgb: u32) -> Color {
    let channel = |shift: u32| {
        let c = ((rgb >> shift) & 0xff) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    Color {
        r: channel(16),
        g: channel(8),
        b: channel(0),
        a: 1.0,
    }
}

/// Runs `action` from a handler and says what happened (or why not) in the status bar.
pub fn act(s: &mut App, action: Action) {
    if let Err(why) = s.apply(&action) {
        s.notice = why;
    }
}

/// Hands queued folders and pages to the system through Rune, which records them instead in
/// headless runs and tests; true when there were any.
pub fn open_pending(s: &mut App, tx: &mut Tx) -> bool {
    let queued = std::mem::take(&mut s.opening);
    for open in &queued {
        let refused = match open {
            crate::info::Opening::Folder(path) => tx.open_path(path).err().map(|e| e.to_string()),
            crate::info::Opening::Page(url) => tx.open_url(url).err().map(|e| e.to_string()),
        };
        if let Some(why) = refused {
            s.notice = format!("Couldn't open it: {why}");
        }
    }
    !queued.is_empty()
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let prefs = &s.settings.prefs;
    crate::theme::install(&s.settings.theme(), prefs.text_scale);
    cx.zoom(prefs.ui_scale);
    if prefs.reduce_motion {
        cx.reduced_motion(true);
    }
    let k = kit();
    let mut overlays = Vec::new();
    palette::overlay(s, &k, &mut overlays);
    let window = col()
        .key("window")
        .w_full()
        .h_full()
        .fill(k.c.bg_deep)
        .child(toolbar(s, &k))
        .children(update::notice(s, &k))
        .child(dock(s, &k))
        .child(status_bar(s, &k));
    rune_kit::root(window, overlays)
}

/// Mods, Downloads, Lists: each tab its own dockable layout. A tab says when something on it
/// wants attention (downloads to go, unsaved changes).
fn tabs(s: &App, k: &Kit) -> El {
    Screen::TABS.into_iter().fold(
        row()
            .key("tabs")
            .role("tablist")
            .label("Screens")
            .gap(2.0)
            .center_y(),
        |r, screen| {
            let on = s.screen == screen;
            let note = match screen {
                Screen::Mods => (s.mods.changes() > 0).then(|| "•".to_string()),
                Screen::Downloads => downloads::count(s),
                Screen::Logs => s
                    .logs
                    .loaded
                    .as_ref()
                    .filter(|l| l.errors > 0)
                    .map(|l| l.errors.to_string()),
                Screen::Lists | Screen::Settings => None,
            };
            r.child(
                row()
                    .key(format!("tab-{}", screen.key()))
                    .role("tab")
                    .label(screen.title())
                    .a11y_selected(on)
                    .focusable(true)
                    .h(30.0)
                    .px(12.0)
                    .gap(6.0)
                    .center_y()
                    .radius(8.0)
                    .fill(if on {
                        k.c.layer_02
                    } else {
                        Color {
                            a: 0.0,
                            ..k.c.layer_02
                        }
                    })
                    .hover(k.c.hover)
                    .child(
                        text(screen.title())
                            .font(if on { k.ty.ui_medium } else { k.ty.ui })
                            .color(if on { k.c.text_strong } else { k.c.text_muted }),
                    )
                    .children(note.map(|n| text(n).font(k.ty.small_medium).color(k.c.text_accent)))
                    .on_press(move |s: &mut App| act(s, Action::Screen { screen })),
            )
        },
    )
}

fn toolbar(s: &App, k: &Kit) -> El {
    let brand = row()
        .gap(8.0)
        .center_y()
        .key("brand")
        .help(format!(
            "{} · {}",
            crate::brand::TAGLINE,
            crate::brand::CREDIT
        ))
        .child(icon(&icons::HUB, 18.0).color(brand()))
        .child(
            text(crate::brand::NAME)
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        );
    let filter = TextInput::new(&s.filter)
        .placeholder("Filter mods")
        .label("Filter mods")
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .clear_button()
        .width(Some(230.0))
        .on_edit(|s: &mut App| &mut s.filter)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.filter.text.clone();
            s.mods.set_filter(&text);
        })
        .build(k)
        .key("filter");
    let presets = Preset::ALL
        .into_iter()
        .fold(row().key("presets").gap(2.0), |r, preset| {
            r.child(
                Button::new(preset.label())
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| act(s, Action::Preset { preset }))
                    .build(k)
                    .key(format!("preset-{}", preset.key()))
                    .help(format!("{} layout", preset.label())),
            )
        });
    let undo = IconButton::new(&icons::UNDO)
        .variant(IconButtonVariant::GhostMuted)
        .label("Undo")
        .help("Undo (Ctrl+Z)")
        .disabled(!s.mods.can_undo())
        .on_press(|s: &mut App| act(s, Action::Undo))
        .build(k)
        .key("undo");
    let redo = IconButton::new(&icons::REDO)
        .variant(IconButtonVariant::GhostMuted)
        .label("Redo")
        .help("Redo (Ctrl+Shift+Z)")
        .disabled(!s.mods.can_redo())
        .on_press(|s: &mut App| act(s, Action::Redo))
        .build(k)
        .key("redo");
    let lock = IconButton::new(if s.locked {
        &lucide::LOCK
    } else {
        &lucide::UNLOCK
    })
    .variant(if s.locked {
        IconButtonVariant::Neutral
    } else {
        IconButtonVariant::GhostMuted
    })
    .pressed(s.locked)
    .label(if s.locked {
        "Unlock the layout"
    } else {
        "Lock the layout"
    })
    .help(if s.locked {
        "The layout is locked: click to drag, resize and close panels again"
    } else {
        "Lock the layout: panels stay where they are"
    })
    .on_press(|s: &mut App| {
        let on = !s.locked;
        act(s, Action::Lock { on })
    })
    .build(k)
    .key("lock");
    let open = s.screen == Screen::Settings;
    let gear = IconButton::new(&lucide::SETTINGS)
        .variant(IconButtonVariant::GhostMuted)
        .pressed(open)
        .label(if open { "Close Settings" } else { "Settings" })
        .help("Settings: theme, text size, motion, about")
        .on_press(move |s: &mut App| {
            act(
                s,
                if open {
                    Action::SettingsClose
                } else {
                    Action::SettingsOpen
                },
            )
        })
        .build(k)
        .key("settings-open");
    row()
        .key("toolbar")
        .w_full()
        .h(48.0)
        .px(14.0)
        .gap(12.0)
        .center_y()
        .fill(k.c.bg_base)
        .border(1.0, k.c.border_weak)
        .child(brand)
        .child(tabs(s, k))
        // Beside the tabs, as the screen it opens: never pushed off by a busy toolbar.
        .child(gear)
        .child(filter)
        .child(
            IconButton::new(&icons::COMMAND)
                .variant(IconButtonVariant::GhostMuted)
                .label("Command palette (Ctrl+K)")
                .on_press(|s: &mut App| act(s, Action::PaletteOpen { query: None }))
                .build(k)
                .key("palette-open"),
        )
        .child(el().grow(1.0))
        .child(tray(s, k))
        .children((s.screen == Screen::Mods).then(|| {
            row()
                .gap(12.0)
                .center_y()
                .child(divider(k))
                .child(
                    icon(&lucide::LAYOUT, 14.0)
                        .color(k.c.icon_faint)
                        .help("Layouts (Ctrl+1 to Ctrl+4)"),
                )
                .child(presets)
        }))
        .child(lock)
        .child(divider(k))
        .child(undo)
        .child(redo)
        .child(divider(k))
        .child(save_controls(s, k))
}

/// Sort, Revert and Save: the three that decide what reaches the game.
fn save_controls(s: &App, k: &Kit) -> El {
    let changes = s.mods.changes();
    let sort = Button::new(if s.sort.is_some() {
        "Sorting…"
    } else {
        "Sort"
    })
    .icon(&lucide::SORT)
    .variant(ButtonVariant::GhostMuted)
    .control_size(ControlSize::Small)
    .on_press(|s: &mut App| act(s, Action::Sort))
    .build(k)
    .key("sort")
    .help("Work out the load order from the mods' rules; every move is shown before it's kept");
    let revert = Button::new("Revert")
        .icon(&lucide::REVERT)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(changes == 0)
        .on_press(|s: &mut App| act(s, Action::Revert))
        .build(k)
        .key("revert")
        .help("Back to the load order as last saved");
    let (label, help) = match (&s.game, s.is_saving()) {
        (_, true) => ("Saving…", "Writing ModsConfig.xml".to_string()),
        (None, _) => (
            "Save",
            "Made-up mods can't be saved: start with --installed".to_string(),
        ),
        (Some(_), _) => (
            "Save",
            "Write ModsConfig.xml; the previous one is kept beside it (Ctrl+S)".to_string(),
        ),
    };
    let save = Button::new(label)
        .icon(&lucide::SAVE)
        .variant(if changes > 0 {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Neutral
        })
        .control_size(ControlSize::Small)
        .disabled(changes == 0 || s.game.is_none() || s.is_saving())
        .on_press(|s: &mut App| act(s, Action::Save))
        .build(k)
        .key("save")
        .help(help);
    row()
        .key("save-controls")
        .gap(4.0)
        .center_y()
        .child(sort)
        .child(revert)
        .child(save)
}

/// Closed panels wait here: click one to open it on the right, or drag it onto any panel's
/// edge to open it exactly there.
fn tray(s: &App, k: &Kit) -> El {
    let closed = layout::closed_on(&s.layout, s.screen);
    if closed.is_empty() || s.locked {
        return el().key("tray");
    }
    // As RimStack draws its toolbar: a small glyph beside a label, no box around it. More than
    // two closed panels show as glyphs alone (named on hover), so Save keeps its room.
    let compact = closed.len() > 2;
    closed.into_iter().fold(
        row()
            .key("tray")
            .gap(6.0)
            .center_y()
            // No "Closed" caption: the toolbar has no room for it. Each chip says what it does
            // when hovered.
            .help("Closed panels"),
        |r, panel| {
            r.child(
                row()
                    .key(format!("tray-{}", panel.key()))
                    .role("button")
                    .label(format!("Open {}", panel.title()))
                    .focusable(true)
                    .h(28.0)
                    .px(if compact { 6.0 } else { 8.0 })
                    .gap(6.0)
                    .center_y()
                    .radius(6.0)
                    .hover(k.c.hover)
                    .cursor(Cursor::Grab)
                    // The panel's glyph rather than a grip: the toolbar has no room for both, and
                    // the grab cursor and tooltip already say it drags.
                    .child(icon(icons::panel(panel), 14.0).color(k.c.icon_muted))
                    .children(
                        (!compact)
                            .then(|| text(panel.title()).font(k.ty.small).color(k.c.text_muted)),
                    )
                    .on_press(move |s: &mut App| act(s, Action::Open { panel }))
                    .drag_payload(PanelDrag(panel))
                    .drag_preview_label(panel.title())
                    .help(format!(
                        "{}: click to open, or drag onto a panel's edge",
                        panel.title()
                    )),
            )
        },
    )
}

fn divider(k: &Kit) -> El {
    el().w(1.0).h(22.0).fill(k.c.border_weak)
}

fn dock(s: &App, k: &Kit) -> El {
    let dock = Dock::new(&s.layout, |p: &Panel| panels::panel(s, *p, k))
        .key("dock")
        .pane_key(|p: &Panel| format!("panel-{}", p.key()))
        .min_pane_size(180.0)
        .divider_width(6.0)
        .divider_color(Color {
            a: 0.0,
            ..k.c.bg_deep
        })
        .active_divider_color(k.c.border_focus)
        .outer_edge_band(26.0)
        .preview_fill(k.c.bg_accent.alpha(0.18))
        .preview_border(2.0, k.c.border_focus)
        .preview_radius(10.0)
        .tab_stop(true)
        .empty(empty_dock(k))
        .on_ratio_change(|s: &mut App, path, ratio| {
            if !s.locked && s.layout.set_ratio(&path, ratio) {
                s.layout_changed();
            }
        })
        .on_divider_double_press(|s: &mut App, path| {
            if s.layout.reset_ratio(&path) {
                s.layout_changed();
            }
        })
        .on_drop_with_source(
            |d: &PanelDrag| Some(d.0),
            |s: &mut App, d: &PanelDrag, target, _: &mut Tx| match s.drop_panel(d.0, &target) {
                Ok(said) | Err(said) => s.notice = said,
            },
        )
        .build(k);
    el().key("dock-frame")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(6.0)
        .child(dock)
}

fn empty_dock(k: &Kit) -> El {
    empty::state(
        "dock-empty",
        &lucide::LAYOUT,
        "Every panel is closed",
        Some("Drag one from the tray above, or pick a layout."),
        k,
    )
    .h_full()
}

fn status_bar(s: &App, k: &Kit) -> El {
    let changes = s.mods.changes();
    let changed = if changes == 0 {
        text("No changes").font(k.ty.small).color(k.c.text_faint)
    } else {
        text(match s.game {
            Some(_) => format!("{changes} unsaved change{}", plural(changes)),
            None => format!(
                "{changes} change{} (made-up mods are never saved)",
                plural(changes)
            ),
        })
        .font(k.ty.small)
        .color(k.c.warning.fg)
    };
    row()
        .key("status")
        .w_full()
        .h(28.0)
        .px(14.0)
        .gap(16.0)
        .center_y()
        .fill(k.c.bg_base)
        .border(1.0, k.c.border_weak)
        .child(
            text(format!(
                "{} active · {} inactive",
                s.mods.list(Side::Active).len(),
                s.mods.list(Side::Inactive).len()
            ))
            .font(k.ty.small)
            .color(k.c.text_muted),
        )
        .child(changed)
        .child(
            text(s.notice.clone())
                .key("notice")
                .role("status")
                .font(k.ty.small)
                .color(k.c.text_base)
                .grow(1.0)
                .truncate(),
        )
        .child(
            text(s.source.clone())
                .font(k.ty.small)
                .color(k.c.text_faint)
                .truncate(),
        )
}

pub fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Keys nothing focused claimed. Arrows move the selection (or swipe, with Mod Swipe open),
/// Return adds or removes the selected mod, ⌘Z / ⇧⌘Z undo and redo, ⌘1–4 pick a layout.
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if ev.is_command('k') {
        let open = !s.palette.open;
        act(
            s,
            match open {
                true => Action::PaletteOpen { query: None },
                false => Action::PaletteClose,
            },
        );
        return true;
    }
    if ev.is_command('z') {
        act(
            s,
            if ev.mods.shift {
                Action::Redo
            } else {
                Action::Undo
            },
        );
        return true;
    }
    // Ctrl+Tab and Ctrl+PageDown go to the next tab; with Shift, or PageUp, the one before.
    let step = match ev.key {
        Key::Tab if ev.mods.ctrl => Some(if ev.mods.shift { -1 } else { 1 }),
        Key::PageDown if ev.mods.ctrl => Some(1),
        Key::PageUp if ev.mods.ctrl => Some(-1),
        _ => None,
    };
    if let Some(step) = step {
        let all = Screen::TABS;
        let at = all.iter().position(|x| *x == s.screen).unwrap_or(0) as isize;
        let screen = all[(at + step).rem_euclid(all.len() as isize) as usize];
        act(s, Action::Screen { screen });
        return true;
    }
    if ev.is_command('s') {
        act(s, Action::Save);
        return true;
    }
    if ev.is_command('y') {
        act(s, Action::Redo);
        return true;
    }
    for (n, preset) in Preset::ALL.into_iter().enumerate() {
        if ev.is_command(char::from(b'1' + n as u8)) {
            act(s, Action::Preset { preset });
            return true;
        }
    }
    if tx.text_focused() {
        return false;
    }
    let swiping = s.layout.contains(&Panel::Swipe);
    match ev.key {
        Key::Up => s.step_selection(-1),
        Key::Down => s.step_selection(1),
        Key::Left if swiping => act(s, Action::SwipeSkip),
        Key::Right if swiping => act(s, Action::SwipeAdd),
        Key::Enter => {
            let Some(name) = s
                .selected
                .and_then(|u| s.mods.get(u))
                .map(|m| m.name.clone())
            else {
                return false;
            };
            act(s, Action::Toggle { name });
        }
        _ => return false,
    }
    true
}
