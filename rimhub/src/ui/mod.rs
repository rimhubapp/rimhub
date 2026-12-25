//! The window: a calm top bar (the list, the screens, search, Settings, Play), the dock of
//! panels (each with its own controls in its header), and a status bar. Every interactive element has a stable key and an accessible name, so
//! `--tree` and an agent's script can find it by what it is, not where it is drawn.

pub mod answers;
mod assistant;
mod assistant_settings;
pub mod atlas;
mod bubble;
mod cards;
mod chrome;
mod columns;
mod community;
mod confirm;
mod details;
mod downloads;
mod empty;
pub mod find;
mod first_run;
mod gallery;
pub mod hub;
mod hunt;
mod icons;
pub mod inactive;
mod inspector;
mod launches;
mod links;
mod lists;
pub mod logs;
mod lucide;
mod marks;
mod menus;
mod mod_settings;
pub mod modpack;
mod overview;
mod palette;
pub mod panels;
mod play;
mod reference;
pub mod rows;
pub mod saves;
mod selection;
mod settings;
mod shell;
mod shortcuts;
mod stats;
mod survey;
pub mod textures;
mod timelapse;
mod timelapse_editor;
mod timelapse_export;
mod tour;
pub mod update;
mod updates;
pub mod workshop;

use crate::language::tr;
use crate::tr;
use rune::{Color, Cx, El, KeyEvent, Tx, col, el, row};
use rune_kit::shell::Dock;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use crate::app::{Action, App};
use crate::layout::{Panel, PanelDrag, Preset, Screen};
use crate::model::Side;
use crate::prefs::Nav;
use crate::workbench::Inspector;

/// The kit of the theme in use (see `theme`): `view` installs it at the start of each run.
pub fn kit() -> Kit {
    crate::theme::kit()
}

pub fn surfaces() -> crate::theme::Surfaces {
    crate::theme::surfaces()
}

/// Keep switch tracks aligned even when a translated label wraps.
pub(super) fn leading_switch(
    key: &str,
    on: bool,
    label: &str,
    k: &Kit,
    toggle: impl Fn(&mut App) + Clone + 'static,
) -> El {
    row()
        .gap(8.0)
        .center_y()
        .min_h(28.0)
        .child(
            rune_kit::Switch::new(on)
                .label(label)
                .hide_label()
                .control_size(ControlSize::Small)
                .on_toggle(toggle.clone())
                .build(k)
                .key(key.to_owned()),
        )
        .child(
            rune::text(label.to_owned())
                .key(format!("{key}-label"))
                .on_press(toggle)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .wrap(),
        )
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
    // Headless runs have no waker: a Steam link is left unopened there, as Rune leaves pages.
    let window = s.waker.is_some();
    for open in &queued {
        let refused = match open {
            crate::info::Opening::Folder(path) => tx.open_path(path).err().map(|e| e.to_string()),
            crate::info::Opening::Page(url) if url.starts_with("steam://") => window
                .then(|| crate::play::open_steam_link(url).err())
                .flatten(),
            crate::info::Opening::Page(url) => tx.open_url(url).err().map(|e| e.to_string()),
        };
        if let Some(why) = refused {
            s.notice = tr!("Couldn't open it: {}", why);
        }
    }
    // Text an action left for the clipboard (a setup code, a trace, a package ID), whichever
    // button, key or palette entry ran it.
    let copied = s.clipboard.take().map(|text| tx.copy(text)).is_some();
    // The assistant button was pressed while its docked panel is on screen.
    let focus = std::mem::take(&mut s.chat.want_focus);
    if focus {
        tx.focus_when_shown("assistant-input", true);
    }
    // A mod's or a tag's menu asked for by an action or a key.
    let menu = menus::open_wanted(s, tx);
    !queued.is_empty() || copied || menu || focus
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    static LOADING: std::sync::Once = std::sync::Once::new();
    static READY: std::sync::Once = std::sync::Once::new();
    if s.startup.is_some() {
        LOADING.call_once(|| crate::startup_mark("building loading view"));
    } else {
        READY.call_once(|| crate::startup_mark("building workspace view"));
    }
    let prefs = &s.settings.prefs;
    crate::language::install(prefs.language.as_deref());
    crate::theme::install(&s.settings.theme(), prefs.text_scale);
    cx.zoom(prefs.ui_scale);
    if prefs.reduce_motion {
        cx.reduced_motion(true);
    }
    atlas::note_window(cx.window_size());
    // Mods keeps the workbench's colours and dense type; every other page is Atlas.
    crate::theme::use_atlas(s.screen != Screen::Mods || s.first_run.is_some());
    let k = kit();
    let ak = crate::theme::atlas_kit();
    if s.startup.is_some() {
        return rune_kit::root(
            col()
                .w_full()
                .h_full()
                .center()
                .fill(k.c.layer_01)
                .child(atlas::loading("startup-loading", tr("Loading mods…"))),
            Vec::new(),
        );
    }
    workshop::note_width(cx.window_size().0);
    timelapse_editor::note_height(cx.window_size().1);
    // The first run's steps take the whole window until Start.
    if let Some(f) = &s.first_run {
        return rune_kit::root(first_run::body(s, f, &k), Vec::new());
    }
    s.tour.built.borrow_mut().clear();
    let mut overlays = Vec::new();
    menus::overlays(s, &k, &mut overlays);
    if let Some(request) = &s.row_popup {
        match s.mod_menu.open {
            Some(wanted) => menus::row_menu(s, &k, request, wanted, &mut overlays),
            None => {
                let _ = rune_kit::Menu::from_popup_menu(
                    "mod-context",
                    request,
                    |s: &mut App, item, tx| {
                        s.row_popup = None;
                        tx.resolve_popup_menu(item);
                    },
                )
                .build(&k, &mut overlays);
            }
        }
    }
    // Under the modal layers, so a dialog, the palette or the tour covers it.
    bubble::overlay(s, &ak, cx.window_size(), &mut overlays);
    palette::overlay(s, &ak, &mut overlays);
    gallery::overlay(s, &ak, &mut overlays);
    selection::recycle_question(s, &ak, &mut overlays);
    confirm::overlay(s, &ak, &mut overlays);
    modpack::overlay(s, &ak, &mut overlays);
    play::overlay(s, &ak, &mut overlays);
    hub::sources_overlay(s, &ak, &mut overlays);
    answers::queue_overlay(s, &ak, &mut overlays);
    shortcuts::overlay(s, &ak, &mut overlays);
    shell::overlay(s, &ak, &mut overlays);
    marks::group_overlay(s, &ak, &mut overlays);
    let work = col()
        .key("workspace")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .children(s.is_customizing().then(|| chrome::customize_bar(s, &k)))
        .child(dock(s, &k));
    let middle = row()
        .key("middle")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .children(
            (s.settings.prefs.nav == Nav::Rail)
                .then(|| tour::mark(s, chrome::rail(s, &ak, cx.window_size().1), "rail")),
        )
        .child(work);
    let window = col()
        .key("window")
        .w_full()
        .h_full()
        .fill(ak.c.bg_deep)
        .child(chrome::top_bar(s, &ak))
        .children(update::notice(s, &ak))
        .children(play::reset_offer(s, &ak))
        .children(play::outside_offer(s, &ak))
        .children(play::session_prompt(s, &ak))
        .child(middle)
        .child(chrome::status_bar(s, &ak));
    // After the tree, so the anchors it drew are known.
    tour::overlay(s, cx.window_size(), &ak, &mut overlays);
    rune_kit::root(window, overlays)
}

/// Runs `action` from a handler, then brings the selected mod's row into view when the action
/// selected another one (or went to one, as the palette and Logs do).
pub fn go(s: &mut App, action: Action, tx: &mut Tx) {
    let before = s.selected;
    act(s, action);
    reveal(s, tx, before != s.selected);
}

pub(super) fn reveal(s: &mut App, tx: &mut Tx, moved: bool) {
    let place = s.palette.reveal.take().or_else(|| {
        moved
            .then(|| s.selected.and_then(|u| s.mods.reveal(u)))
            .flatten()
    });
    if let (Some((side, _)), Some(uid)) = (place, s.selected) {
        tx.scroll_into_view_in(format!("list-{}", side.key()), format!("mod-{uid}"));
    }
}

/// Brings any pending selection reveal (for instance, from scene startup or Issues) into view.
pub fn reveal_pending(s: &mut App, tx: &mut Tx) -> bool {
    if let Some((side, _)) = s.palette.reveal.take()
        && let Some(uid) = s.selected
    {
        tx.scroll_into_view_in(format!("list-{}", side.key()), format!("mod-{uid}"));
        return true;
    }
    false
}

/// Whether the modpack editor is up: it takes the Lists screen's whole width, whatever is docked
/// beside Lists, and gives it back when it closes.
fn exporting(s: &App) -> bool {
    s.screen == Screen::Lists
        && !s.is_customizing()
        && s.modpack
            .export
            .as_ref()
            .is_some_and(|d| d.profile.is_none())
}

fn dock(s: &App, k: &Kit) -> El {
    if exporting(s) {
        return col()
            .key("dock-frame")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0)
            .fill(surfaces().win)
            .child(
                col()
                    .key("panel-lists-card")
                    .role("region")
                    .label(tr("Modpack editor"))
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(lists::body(s, k).grow(1.0).min_h(0.0)),
            );
    }
    let editing = s.is_customizing();
    let dock = Dock::new(&s.layout, |p: &Panel| panels::panel(s, *p, k))
        .key("dock")
        .pane_key(|p: &Panel| format!("panel-{}", p.key()))
        .min_pane_size(200.0)
        // A hairline between panels; the handle to resize by is wider than what's drawn.
        .divider_width(if editing { 4.0 } else { 1.0 })
        .handle_size(8.0)
        .divider_color(if editing {
            k.c.border_focus.alpha(0.4)
        } else {
            k.c.border_weak
        })
        .active_divider_color(k.c.border_focus)
        .outer_edge_band(26.0)
        .preview_fill(k.c.bg_accent.alpha(0.18))
        .preview_border(2.0, k.c.border_focus)
        .preview_radius(6.0)
        .tab_stop(true)
        .empty(empty_dock(k))
        .on_ratio_change(|s: &mut App, path, ratio| {
            if s.layout.set_ratio(&path, ratio) {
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
        .fill(k.c.border_weak)
        .child(dock)
}

fn empty_dock(k: &Kit) -> El {
    empty::state(
        "dock-empty",
        &lucide::LAYOUT,
        tr("Every panel is closed"),
        Some(tr("Drag one from the bar above, or pick a preset.")),
        k,
    )
    .h_full()
    .child(
        Button::new(tr("Restore default"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| {
                act(
                    s,
                    Action::Preset {
                        preset: Preset::Workbench,
                    },
                )
            })
            .build(k)
            .key("dock-restore"),
    )
}

/// Keys nothing focused claimed. Ctrl+K finds anything; Ctrl+1–9 and Ctrl+0 go to a screen; Ctrl+Shift+F finds in files; Ctrl+F goes
/// to the screen's search box; Ctrl+S saves the load order from any screen (`anywhere_key`); F8 steps
/// through the load order's issues; Escape leaves customizing. Keys that edit the load order
/// (arrows, Enter, Alt+arrows to move a mod) work only on the Mods screen with a mod list
/// showing, never from Logs, Settings or a text field.
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    // The setup has the whole window: the workbench's keys wait until Start.
    if s.startup.is_some() || s.first_run.is_some() {
        return false;
    }
    // The tour is modal: its own keys (Escape, arrows) are the callout's, and no shortcut
    // reaches the window beneath it.
    if s.tour.is_on() {
        return false;
    }
    // The picture viewer is over everything: its keys, and nothing beneath it moves.
    if s.gallery.is_open() {
        return gallery::on_key(s, ev, tx);
    }
    // A question is open: Escape answers no, and nothing beneath it moves.
    if s.copy_removal.asking().is_some() {
        if ev.key == Key::Escape {
            act(s, Action::RecycleCancel);
            return true;
        }
        return false;
    }
    // A confirmation waits for its answer: Escape cancels, Enter is left to its focused button.
    if s.confirm.is_some() {
        if ev.key == rune::Key::Escape {
            act(s, Action::ConfirmNo);
            return true;
        }
        return false;
    }
    // The Keyboard page: F1 anywhere, `?` outside a text field; Escape (or either key) puts it
    // away.
    let asks_keys = ev.key == Key::Function(1)
        || (matches!(&ev.key, Key::Text(t) if t == "?") && !tx.text_focused());
    if s.mod_menu.keys_open {
        if asks_keys || ev.key == Key::Escape {
            act(s, Action::ShortcutsClose);
            return true;
        }
        return false;
    }
    if asks_keys {
        act(s, Action::ShortcutsOpen);
        return true;
    }
    if s.screen == crate::layout::Screen::Hub && ev.is_command('r') && !tx.text_focused() {
        act(s, Action::HubRefresh { name: None });
        return true;
    }
    // Ctrl+J: the assistant's floating chat, from any screen.
    if ev.is_command('j') {
        // Not under a dialog, the palette or the picture viewer.
        if bubble::covered(s) {
            return false;
        }
        // With the docked panel on screen, the key takes the caret there.
        let open = !s.chat.float_open || crate::assistant::chat::docked_visible(s);
        act(s, Action::AssistantFloat { open });
        if open {
            tx.focus_when_shown("assistant-input", true);
        }
        return true;
    }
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
    if ev.key == Key::Escape {
        if s.screen == Screen::Timelapse
            && s.timelapse
                .editor
                .as_ref()
                .is_some_and(|ed| ed.rename.is_some())
            && !s.palette.open
            && s.menu.is_none()
        {
            act(s, Action::TimelapseRenameCancel);
            return true;
        }
        // Esc stops an answer being written, wherever the focus is.
        if s.chat.is_running() {
            act(s, Action::AssistantStop);
            return true;
        }
        if s.shell.open {
            act(s, Action::NoticesClose);
            return true;
        }
        // The send queue closes with Escape wherever the focus is, as its popover would.
        if s.reports.queue_open {
            act(s, Action::AnswersQueue { open: false });
            return true;
        }
        if s.menu.take().is_some() {
            return true;
        }
        if s.dep_prompt.take().is_some() {
            return true;
        }
        if s.yours.picking.is_some() {
            act(s, Action::UserRulePick { how: None });
            return true;
        }
        if s.is_customizing() {
            act(s, Action::CustomizeCancel);
            return true;
        }
        if s.screen == Screen::Logs && s.logs.selection_count() > 1 {
            act(s, Action::LogsClearSelection);
            return true;
        }
        if s.screen == Screen::Mods && crate::selection::is_many(s) {
            act(s, Action::SelectClear);
            return true;
        }
        if s.screen == Screen::Mods && s.sort.is_none() && s.inspector != Inspector::Details {
            act(
                s,
                Action::Inspect {
                    view: Inspector::Details,
                },
            );
            return true;
        }
        // Nothing else wanted the key: it minimises the floating assistant. (From inside the
        // chat its own handler does it first, and keeps the focus on the bubble.)
        if s.chat.float_open {
            act(s, Action::AssistantFloat { open: false });
            return true;
        }
        return false;
    }
    if ev.mods.alt
        && ev.key == Key::Left
        && !tx.text_focused()
        && !s.screen_history.is_empty()
        && !s.palette.open
        && s.menu.is_none()
        && !bubble::covered(s)
    {
        act(s, Action::ScreenBack);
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
    // Ctrl+Shift+F: Find in files from anywhere, the caret in its box (RimStack's key).
    if ev.is_command('f') && ev.mods.shift {
        act(
            s,
            Action::Screen {
                screen: Screen::Find,
            },
        );
        s.find.focus = true;
        return true;
    }
    // Ctrl+1..9 are the first nine tabs, Ctrl+0 the tenth.
    for (n, screen) in Screen::TABS.into_iter().enumerate().take(10) {
        let digit = if n < 9 { b'1' + n as u8 } else { b'0' };
        if ev.is_command(char::from(digit)) {
            act(s, Action::Screen { screen });
            return true;
        }
    }
    if s.screen != Screen::Mods
        && !s.palette.open
        && s.menu.is_none()
        && !s.is_customizing()
        && anywhere_key(s, ev, tx)
    {
        return true;
    }
    if s.screen == Screen::Saves && !s.palette.open && s.menu.is_none() && saves::on_key(s, ev, tx)
    {
        return true;
    }
    if s.screen == Screen::Logs
        && !s.palette.open
        && s.menu.is_none()
        && ev.key == Key::Function(5)
        && s.logs.loaded.is_some()
    {
        act(s, Action::LogsReread);
        return true;
    }
    if s.screen == Screen::Workshop && !s.palette.open && s.menu.is_none() {
        return workshop::on_key(s, ev, tx);
    }
    if s.screen == Screen::Find && !s.palette.open && s.menu.is_none() {
        return find::on_key(s, ev, tx);
    }
    if s.screen == Screen::Textures && !s.palette.open && s.menu.is_none() {
        return textures::on_key(s, ev, tx);
    }
    if s.screen == Screen::Timelapse && !s.palette.open && s.menu.is_none() {
        return timelapse_editor::on_key(s, ev, tx);
    }
    let mods = s.screen == Screen::Mods && !s.palette.open && s.menu.is_none();
    if !mods {
        return false;
    }
    if ev.is_command('f') {
        tx.focus("filter", true);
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
    if ev.is_command('s') {
        act(s, Action::Save);
        return true;
    }
    if ev.is_command('y') {
        act(s, Action::Redo);
        return true;
    }
    if ev.key == Key::Function(8) {
        let by = if ev.mods.shift { -1 } else { 1 };
        go(s, Action::IssueStep { by }, tx);
        return true;
    }
    if ev.is_command('i') && ev.mods.shift {
        let view = if s.inspector == Inspector::Issues {
            Inspector::Details
        } else {
            Inspector::Issues
        };
        act(s, Action::Inspect { view });
        return true;
    }
    if tx.text_focused() {
        return false;
    }
    // The selection's own list must be on screen for a key to act on it.
    let shown = s
        .selected
        .and_then(|u| s.mods.place(u))
        .is_some_and(|(side, _)| {
            s.layout.contains(match side {
                Side::Active => &Panel::Active,
                Side::Inactive => &Panel::Inactive,
            })
        });
    if ev.mods.alt && matches!(&ev.key, Key::Text(t) if t.eq_ignore_ascii_case("l")) {
        act(
            s,
            Action::DetailsTab {
                tab: crate::workbench::DetailsTab::Order,
            },
        );
        return true;
    }
    if ev.mods.alt && matches!(&ev.key, Key::Text(t) if t == "[" || t == "]") {
        let by = if matches!(&ev.key, Key::Text(t) if t == "[") {
            -1
        } else {
            1
        };
        go(s, Action::SelectRelated { by }, tx);
        return true;
    }
    // Ctrl+I: the mods the selection's list shows that aren't selected.
    if ev.is_command('i') && !ev.mods.shift && shown {
        let side = crate::selection::side(s).unwrap_or(Side::Active);
        act(s, Action::SelectInvert { side });
        return true;
    }
    // The Menu key or Shift+F10: the selected mod's menu, where it's drawn.
    if (ev.key == Key::ContextMenu || (ev.key == Key::Function(10) && ev.mods.shift))
        && shown
        && let Some(uid) = s.selected
    {
        act(
            s,
            Action::ModMenu {
                name: format!("#{uid}"),
            },
        );
        reveal(s, tx, true);
        open_pending(s, tx);
        return true;
    }
    // T and N: the selected mod's tags and note, the caret in the field.
    if let (Key::Text(t), true, Some(uid)) = (
        &ev.key,
        shown && !ev.mods.ctrl && !ev.mods.cmd && !ev.mods.alt,
        s.selected,
    ) && matches!(t.to_ascii_lowercase().as_str(), "t" | "n")
    {
        act(
            s,
            Action::NoteEdit {
                name: format!("#{uid}"),
            },
        );
        let field = if t.eq_ignore_ascii_case("t") {
            "details-note-tags"
        } else {
            "details-note-text"
        };
        tx.focus_when_shown(field, true);
        return true;
    }
    // Ctrl+A: every mod the selection's list shows.
    if ev.is_command('a') && shown {
        if let Some(side) = crate::selection::side(s) {
            act(s, Action::SelectAll { side });
        }
        return true;
    }
    // Return with several selected moves them all across, as one undo step.
    if ev.key == Key::Enter && shown && crate::selection::is_many(s) {
        let mods = crate::selection::names(&crate::selection::chosen(s));
        let to_active = crate::selection::side(s) == Some(Side::Inactive);
        act(
            s,
            if to_active {
                Action::ActivateMods { mods }
            } else {
                Action::DeactivateMods { mods }
            },
        );
        return true;
    }
    let swiping = s.layout.contains(&Panel::Swipe);
    let selected = s.selected.map(|u| format!("#{u}"));
    match (ev.key.clone(), selected) {
        (Key::Left, _) if swiping => act(s, Action::SwipeSkip),
        (Key::Right, _) if swiping => act(s, Action::SwipeAdd),
        (Key::Up | Key::Down, Some(name)) if shown && ev.mods.alt => {
            let by = if ev.key == Key::Up { -1 } else { 1 };
            act(s, Action::Nudge { name, by });
        }
        (Key::Up, Some(_)) if shown => {
            s.step_selection(-1);
            reveal(s, tx, true);
        }
        (Key::Down, Some(_)) if shown => {
            s.step_selection(1);
            reveal(s, tx, true);
        }
        (Key::Enter, Some(name)) if shown && ev.mods.shift => {
            let inactive = s
                .selected
                .and_then(|u| s.mods.place(u))
                .is_some_and(|(side, _)| side == Side::Inactive);
            if inactive {
                act(s, Action::ActivateWithRequirements { name });
            } else {
                act(s, Action::Toggle { name });
            }
        }
        (Key::Enter, Some(name)) if shown => act(s, Action::Toggle { name }),
        _ => return false,
    }
    true
}

/// The load order's keys away from the Mods screen, and Ctrl+F for the screen's own search box.
/// Saves and Textures answer Ctrl+F themselves.
fn anywhere_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // The modpack editor and a mod's settings being edited hold changes of their own.
    let editing_config = s.screen == Screen::ModSettings && s.mod_settings.edit.is_some();
    if exporting(s) {
        return false;
    }
    if ev.is_command('s') && !ev.mods.shift {
        act(
            s,
            match editing_config {
                true => Action::ModSettingsSave,
                false => Action::Save,
            },
        );
        return true;
    }
    // Lists and Saves replace the load order and say Undo puts it back. Elsewhere the key would
    // change a list the player isn't looking at.
    if matches!(s.screen, Screen::Lists | Screen::Saves) && !tx.text_focused() {
        let redo = ev.is_command('y') || (ev.is_command('z') && ev.mods.shift);
        if redo || ev.is_command('z') {
            act(s, if redo { Action::Redo } else { Action::Undo });
            return true;
        }
    }
    if !ev.is_command('f') || ev.mods.shift {
        return false;
    }
    let field = match s.screen {
        Screen::Lists if s.layout.contains(&Panel::Active) => "filter",
        Screen::Workshop => "workshop-query",
        Screen::Find => "find-query",
        Screen::ModSettings => "mod-settings-search",
        Screen::Settings => "settings-find",
        Screen::Answers => "answers-search",
        Screen::Logs if s.logs.loaded.is_some() => match s.logs.page {
            crate::logs::Page::Raw => "logs-filter",
            _ => {
                act(
                    s,
                    Action::LogsPage {
                        page: crate::logs::Page::Errors,
                    },
                );
                "logs-group-filter"
            }
        },
        _ => return false,
    };
    tx.focus_when_shown(field, true);
    true
}

/// Offer the same language choices in Settings and at the start of setup.
fn language_picker(s: &App, prefix: &str, k: &Kit) -> El {
    use crate::language::{LANGUAGES, effective, tr};

    let selected = effective(s.settings.prefs.language.as_deref()).locale;
    LANGUAGES.iter().fold(
        row()
            .key(format!("{prefix}-languages"))
            .role("group")
            .label(tr("Language"))
            .w_full()
            .gap(6.0)
            .flex_wrap(),
        |choices, language| {
            let locale = language.locale;
            let active = selected == locale;
            choices.child(
                Button::new(language.name)
                    .variant(if active {
                        ButtonVariant::Submit
                    } else {
                        ButtonVariant::Neutral
                    })
                    .control_size(ControlSize::ExtraLarge)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::LanguageSet {
                                locale: locale.into(),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("{prefix}-language-{locale}"))
                    .a11y_selected(active),
            )
        },
    )
}
