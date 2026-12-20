//! What frames the panels: the top bar (the app's mark, the list in use, the screens, search,
//! Settings and Play), the left rail when the player navigates that way, the customize bar, and
//! the status bar. Nothing here acts on one panel's content: that lives in the panel's header.

use crate::language::tr;
use crate::{tr, tr_n};
use rune::{Color, Cursor, El, Icon, ScrollSpec, Shadow, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Keybind, KeybindVariant, Kit};

use super::{act, atlas, brand, icons, lucide, menus, surfaces};
use crate::app::{Action, App};
use crate::layout::{self, PanelDrag, Preset, Screen};
use crate::model::Side;
use crate::prefs::Nav;

pub const STATUS: f32 = 24.0;
/// The height of every control in the utility bar.
const CONTROL: f32 = 32.0;

fn screen_glyph(screen: Screen) -> &'static Icon {
    match screen {
        Screen::Mods => &lucide::PACKAGE,
        Screen::Downloads => &lucide::DOWNLOAD,
        Screen::Lists => &lucide::LIST,
        Screen::Logs => &lucide::SCROLL,
        Screen::Saves => &lucide::SAVE,
        Screen::Stats => &lucide::BAR_CHART,
        Screen::Find => &lucide::TYPE,
        Screen::Workshop => &lucide::LIBRARY,
        Screen::Hub => &lucide::NEWSPAPER,
        Screen::Textures => &lucide::IMAGE,
        Screen::ModSettings => &lucide::WRENCH,
        Screen::Timelapse => &lucide::CLOCK,
        Screen::Answers => &lucide::CHECK,
        Screen::Settings => &lucide::SETTINGS,
    }
}

fn compact_count(n: usize) -> String {
    if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

/// How a tab's mark reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Something is going on, or waiting: queued or running downloads.
    Accent,
    /// Everything asked finished well.
    Success,
    /// Something needs a look: errors read, downloads that failed.
    Danger,
}

/// What a screen's tab says wants attention: a count in a pill, or a short hint beside the name.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    /// What the pill (or the hint) shows: a number, `•` or `…`.
    pub text: String,
    pub tone: Tone,
    /// A count, drawn as a pill; otherwise a hint (a dot for unsaved changes, `…` while busy).
    pub pill: bool,
    /// The sentence for the tooltip, when the mark alone doesn't say it.
    pub said: Option<String>,
}

impl Mark {
    fn hint(text: &str) -> Mark {
        Mark {
            text: text.to_string(),
            tone: Tone::Accent,
            pill: false,
            said: None,
        }
    }
}

/// The Downloads queue at a glance: red with how many failed, else the accent with how many are
/// left, else green with how many finished. Nothing while the queue is empty. A failure wins over
/// the work still to go, so it's seen without opening the queue.
pub(crate) fn downloads_mark(s: &App) -> Option<Mark> {
    use crate::downloads::State;
    let d = &s.downloads;
    if d.entries.is_empty() {
        return None;
    }
    let failed = d.count(|st| matches!(st, State::Failed { .. }));
    let left = d.count(|st| !st.finished());
    let finished = d.entries.len() - left;
    let mut parts = Vec::new();
    if failed > 0 {
        parts.push(tr!("{} failed", failed));
    }
    if left > 0 {
        parts.push(tr!("{} to go", left));
    }
    if left == 0 && failed == 0 {
        parts.push(tr!("{} finished", finished));
    }
    let (count, tone) = match (failed, left) {
        (0, 0) => (finished, Tone::Success),
        (0, n) => (n, Tone::Accent),
        (n, _) => (n, Tone::Danger),
    };
    Some(Mark {
        text: compact_count(count),
        tone,
        pill: true,
        said: Some(format!("{} · {}", tr("Downloads"), parts.join(" · "))),
    })
}

/// What a screen's tab says wants attention: downloads, unsaved changes, errors read, work
/// running.
pub(crate) fn note(s: &App, screen: Screen, compact: bool) -> Option<Mark> {
    match screen {
        Screen::Mods => (s.mods.changes() > 0).then(|| Mark::hint("•")),
        Screen::Downloads => downloads_mark(s),
        // Different errors, as the Errors tab and the launches count them: a repeat counts once.
        Screen::Logs => s
            .logs
            .loaded
            .as_ref()
            .filter(|l| l.distinct() > 0)
            .map(|l| Mark {
                text: if compact || l.distinct() >= 10_000 {
                    compact_count(l.distinct())
                } else {
                    super::logs::thousands(l.distinct())
                },
                tone: Tone::Danger,
                pill: true,
                said: None,
            }),
        Screen::Find => s.find.is_running().then(|| Mark::hint("…")),
        Screen::Workshop => s.workshop.searching.then(|| Mark::hint("…")),
        Screen::Textures => s.textures.is_running().then(|| Mark::hint("…")),
        Screen::Hub => super::hub::mark(s),
        Screen::Lists | Screen::Saves | Screen::Stats | Screen::Settings | Screen::Answers => None,
        Screen::ModSettings => (s.mod_settings.edit.is_some()).then(|| Mark::hint("•")),
        Screen::Timelapse => None,
    }
}

/// A mark's pill, in its status colours with a rim so it reads on the bar in every theme. A
/// finished queue's count has a check before it. `on` is the showing tab, whose pill sits on the
/// raised segment.
fn pill(screen: Screen, m: &Mark, on: bool, k: &Kit) -> El {
    let tone = match m.tone {
        Tone::Accent => &k.c.info,
        Tone::Success => &k.c.success,
        Tone::Danger => &k.c.danger,
    };
    row()
        .key(format!("tab-{}-mark", screen.key()))
        .h(16.0)
        .min_w(16.0)
        .px(4.0)
        .gap(2.0)
        .center()
        .radius(999.0)
        .fill(if on { surfaces().seg } else { tone.bg })
        .border(1.0, tone.fg.alpha(0.45))
        .children((m.tone == Tone::Success).then(|| icon(&lucide::CHECK, 9.0).color(tone.fg)))
        .child(
            text(m.text.clone())
                .font(k.ty.text_xsmall_medium)
                .color(tone.fg),
        )
}

fn clear(c: Color) -> Color {
    Color { a: 0.0, ..c }
}

fn tabs(s: &App, k: &Kit) -> El {
    let sf = surfaces();
    Screen::TABS.into_iter().fold(
        row()
            .key("tabs")
            .role("tablist")
            .label(tr("Screens"))
            .padding(2.0)
            .gap(2.0)
            .radius(8.0)
            .fill(sf.seg)
            .border(1.0, k.c.border_weak)
            .center_y(),
        |r, screen| {
            let on = s.screen == screen;
            let mark = note(s, screen, false);
            let mut tab = row()
                .key(format!("tab-{}", screen.key()))
                .role("tab")
                .label(tr(screen.title()))
                .a11y_selected(on)
                .focusable(true)
                .h(26.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .child(
                    text(tr(screen.title()))
                        .font(if on { k.ty.ui_medium } else { k.ty.ui })
                        .color(if on { k.c.text_strong } else { k.c.text_muted }),
                )
                .children(mark.as_ref().map(|m| {
                    match m.pill {
                        true => pill(screen, m, on, k),
                        false => text(m.text.clone())
                            .font(k.ty.small_medium)
                            .color(k.c.text_accent),
                    }
                }))
                .on_press(move |s: &mut App| act(s, Action::Screen { screen }));
            if let Some(said) = mark.and_then(|m| m.said) {
                tab = tab.help(said);
            }
            tab = if on {
                tab.fill(sf.ctl_hi)
                    .border(1.0, k.c.bg_accent.alpha(0.75))
                    .box_shadow(Shadow {
                        blur: 6.0,
                        spread: 0.5,
                        color: k.c.bg_accent.alpha(0.28),
                        ..Default::default()
                    })
            } else {
                tab.fill(clear(sf.ctl_hi)).hover(k.c.hover)
            };
            r.child(super::tour::mark(s, tab, &format!("tab-{}", screen.key())))
        },
    )
}

/// The rail's groups, in reading order. Ctrl+1–9 and Ctrl+0 keep following `Screen::TABS`.
const GROUPS: [(&str, &[Screen]); 3] = [
    (
        "Library",
        &[
            Screen::Mods,
            Screen::Workshop,
            Screen::Downloads,
            Screen::Lists,
        ],
    ),
    ("Worlds", &[Screen::Saves, Screen::Stats, Screen::Timelapse]),
    (
        "Tools",
        &[
            Screen::Logs,
            Screen::Find,
            Screen::Textures,
            Screen::ModSettings,
        ],
    ),
];

/// The rail's screens, the Modpacks entry under Lists, Settings and the fold button.
const RAIL_ITEMS: f32 = Screen::TABS.len() as f32 + 3.0;

/// How tall each rail row is, and whether the group names fit, for a window `window_h` points
/// tall. The shortest window (560) still shows every screen without scrolling.
pub fn rail_spacing(window_h: f32) -> (f32, bool) {
    // The rail's padding and the group breaks, without and with their names.
    const PAD: f32 = 16.0;
    const BREAKS: f32 = 4.0 * 7.0;
    const NAMES: f32 = 3.0 * 26.0;
    let room = window_h - atlas::BAR - STATUS - PAD;
    let named = (room - NAMES - BREAKS) / RAIL_ITEMS >= 34.0;
    let used = if named { NAMES + BREAKS } else { BREAKS };
    (
        ((room - used) / RAIL_ITEMS).floor().clamp(30.0, 40.0),
        named,
    )
}

/// A row of the rail: a glyph, its name (unless folded) and what wants attention.
struct RailItem<'a> {
    key: String,
    glyph: &'static Icon,
    name: &'a str,
    help: String,
    on: bool,
    mark: Option<(Screen, Mark)>,
}

fn rail_item(it: RailItem, compact: bool, h: f32, k: &Kit) -> El {
    let t = atlas::t();
    let tone = if it.on { t.accent_ink } else { t.sub };
    let badge = it.mark.map(|(screen, m)| {
        let shown = match m.pill {
            true => pill(screen, &m, it.on, k),
            false => text(m.text).font(k.ty.small_medium).color(k.c.text_accent),
        };
        match compact {
            true => shown.pin(None, Some(0.0), Some(0.0), None),
            false => shown,
        }
    });
    let cell = row()
        .key(it.key)
        .role("tab")
        .label(it.name.to_owned())
        .a11y_selected(it.on)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(h)
        .shrink_by(0.0)
        .radius(k.radius.md)
        .fill(if it.on {
            t.accent_soft
        } else {
            clear(t.accent_soft)
        })
        .hover_fill(if it.on { t.accent_soft } else { t.hover })
        .press_fill(t.pressed)
        .focus_ring(2.0, -2.0, t.focus)
        .help(it.help);
    match compact {
        true => cell
            .w(atlas::RAIL_COMPACT - 16.0)
            .center()
            .child(icon(it.glyph, 18.0).color(tone))
            .children(badge),
        false => cell
            .w_full()
            .px(12.0)
            .gap(12.0)
            .center_y()
            .child(icon(it.glyph, 17.0).color(tone))
            .child(
                text(it.name.to_owned())
                    .font(if it.on { k.ty.ui_medium } else { k.ty.ui })
                    .color(if it.on { t.accent_ink } else { t.sub })
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .children(badge),
    }
}

/// The sidebar: every screen under its group, the modpack editor under Lists, Settings at the
/// foot. Folded to glyphs in a narrow window, or by choice.
pub fn rail(s: &App, k: &Kit, window_h: f32) -> El {
    let compact = atlas::compact_rail(s);
    let (h, named) = rail_spacing(window_h);
    let exporting = s.modpack.export.is_some() && s.screen == Screen::Lists;
    let item = |screen: Screen| {
        let mark = note(s, screen, true);
        let digit = Screen::TABS
            .iter()
            .position(|x| *x == screen)
            .filter(|n| *n < 10)
            .map(|n| (n + 1) % 10);
        let mut help = mark
            .as_ref()
            .and_then(|m| m.said.clone())
            .unwrap_or_else(|| tr(screen.title()).to_owned());
        if let Some(digit) = digit {
            help = format!("{help} ({}+{digit})", super::palette::primary());
        }
        let cell = rail_item(
            RailItem {
                key: format!("tab-{}", screen.key()),
                glyph: screen_glyph(screen),
                name: tr(screen.title()),
                help,
                on: s.screen == screen && !(screen == Screen::Lists && exporting),
                mark: mark.map(|m| (screen, m)),
            },
            compact,
            h,
            k,
        )
        .on_press(move |s: &mut App| act(s, Action::Screen { screen }));
        super::tour::mark(s, cell, &format!("tab-{}", screen.key()))
    };
    let gap = |name: &str, at: usize| match named && !compact {
        true => row()
            .key(format!("rail-group-{at}"))
            .h(26.0)
            .shrink_by(0.0)
            .w_full()
            .px(12.0)
            .pt(8.0)
            .child(atlas::label(tr(name))),
        false => row()
            .key(format!("rail-group-{at}"))
            .h(7.0)
            .shrink_by(0.0)
            .w_full()
            .px(8.0)
            .center_y()
            .child(el().w_full().h(1.0).fill(k.c.border_weak)),
    };
    let mut list = col()
        .key("rail-tabs")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(8.0)
        .items_center()
        .scroll(ScrollSpec::default())
        .child(item(Screen::Hub));
    for (at, (name, screens)) in GROUPS.iter().enumerate() {
        list = list.child(gap(name, at));
        for &screen in *screens {
            list = list.child(item(screen));
            if screen == Screen::Lists {
                list = list.child(
                    rail_item(
                        RailItem {
                            key: "rail-modpacks".into(),
                            glyph: &lucide::LAYERS,
                            name: tr("Modpacks"),
                            help: tr("Choose what to share from your load order").into(),
                            on: exporting,
                            mark: None,
                        },
                        compact,
                        h,
                        k,
                    )
                    // Opening remembers the screen it came from, so Back returns there.
                    .on_press(|s: &mut App| match s.modpack.export.is_some() {
                        true => act(
                            s,
                            Action::Screen {
                                screen: Screen::Lists,
                            },
                        ),
                        false => act(s, Action::ModpackExportAsk),
                    }),
                );
            }
        }
    }
    let open = s.screen == Screen::Settings;
    let settings = rail_item(
        RailItem {
            key: "settings-open".into(),
            glyph: &lucide::SETTINGS,
            name: tr("Settings"),
            help: tr("Settings: theme, text size, navigation, layout").into(),
            on: open,
            mark: None,
        },
        compact,
        h,
        k,
    )
    .on_press(move |s: &mut App| {
        act(
            s,
            if open {
                Action::SettingsClose
            } else {
                Action::SettingsOpen
            },
        )
    });
    // A narrow window folds the rail whatever the choice, so there is nothing to toggle then.
    let folded = s.settings.prefs.rail_compact;
    let fold = (!atlas::narrow_rail()).then(|| {
        rail_item(
            RailItem {
                key: "rail-fold".into(),
                glyph: &lucide::PANEL_LEFT,
                // Short, so it fits the rail at large text; the tooltip says what folds.
                name: tr("Collapse"),
                help: match folded {
                    true => tr("Show the sidebar's labels").into(),
                    false => tr("Fold the sidebar to icons").into(),
                },
                on: false,
                mark: None,
            },
            compact,
            h,
            k,
        )
        .role("button")
        .on_press(move |s: &mut App| act(s, Action::SidebarCompact { on: !folded }))
    });
    col()
        .key("rail")
        .role("tablist")
        .label(tr("Screens"))
        .focus_group()
        .directional_focus()
        .w(atlas::rail_width(s))
        .shrink_by(0.0)
        .h_full()
        .py(8.0)
        .items_center()
        .fill(atlas::t().nav)
        .border_sides([0.0, 1.0, 0.0, 0.0], k.c.border_weak)
        // The screens scroll inside the rail when the window is too short for all of them, so
        // Settings stays pinned at the foot instead of running under the status bar.
        .child(list)
        .child(
            col()
                .w_full()
                .shrink_by(0.0)
                .px(8.0)
                .items_center()
                .child(super::tour::mark(s, settings, "settings-open"))
                .children(fold),
        )
}

/// The profile in use, opening the kept lists to load and the Lists screen.
fn list_selector(s: &App, k: &Kit) -> El {
    let t = atlas::t();
    let name = s
        .lists
        .chosen
        .clone()
        .unwrap_or_else(|| tr("Current").into());
    let open = s.menu == Some(menus::LIST);
    let dirty = s.mods.changes() > 0;
    let button = row()
        .key("list-select")
        .role("button")
        .label(tr!("List: {}", name))
        .expanded(open)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(CONTROL)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(k.radius.md)
        .hover_fill(t.hover)
        .press_fill(t.pressed)
        .focus_ring(2.0, 0.0, t.focus)
        .child(icon(&lucide::LIST, 15.0).color(t.sub))
        .child(
            text(name)
                .font(k.ty.ui_medium)
                .color(t.ink)
                .max_w(180.0)
                .truncate(),
        )
        .children(dirty.then(|| el().size(7.0, 7.0).radius(3.5).fill(t.warn)))
        .child(icon(&icons::CHEVRON_DOWN, 10.0).color(t.sub))
        .on_press(|s: &mut App| menus::toggle(s, menus::LIST))
        .help(tr("Load a kept list, or manage them"));
    menus::trigger(s, menus::LIST, button, k)
}

/// Looks like a search field, opens the palette: one place to find a mod, a screen or a command.
fn search(k: &Kit) -> El {
    let t = atlas::t();
    row()
        .key("palette-open")
        .role("button")
        .label(tr("Search mods and commands (Ctrl+K)"))
        .focusable(true)
        .w(280.0)
        .min_w(120.0)
        .shrink()
        .h(CONTROL)
        .pl(12.0)
        .pr(6.0)
        .gap(8.0)
        .center_y()
        .radius(k.radius.md)
        .fill(t.well)
        .border(1.0, t.line)
        .hover_border(t.line_strong)
        .focus_ring(2.0, 0.0, t.focus)
        .cursor(Cursor::Text)
        .child(icon(&lucide::SEARCH, 14.0).color(t.sub))
        .child(
            text(tr("Search"))
                .font(k.ty.ui)
                .color(t.faint)
                .grow(1.0)
                .truncate(),
        )
        .child(
            Keybind::new(&[super::palette::primary(), "K"])
                .variant(KeybindVariant::Ghost)
                .build(k),
        )
        .on_press(|s: &mut App| act(s, Action::PaletteOpen { query: None }))
}

/// ▶ Play, on every screen, with a blocker badge when needed. On Mods it is the main action;
/// elsewhere it is tinted, so a page's own action leads. While the game runs it says "Running"
/// and waits: the game reads the list only as it starts.
fn play(s: &App, k: &Kit) -> El {
    let t = atlas::t();
    let way = s.in_the_way();
    let blockers = way.errors;
    let running = s.live.running;
    let lead = s.screen == Screen::Mods;
    let ink = if lead { t.on_accent } else { t.accent_ink };
    let says: &str = if running { tr("Running") } else { tr("Play") };
    let btn = row()
        .key("play")
        .role("button")
        .label(says.to_owned())
        .h(CONTROL)
        .px(16.0)
        .gap(8.0)
        .center()
        .radius(k.radius.md)
        .fill(if lead { t.accent } else { t.accent_soft })
        .border(1.0, if lead { t.accent } else { t.accent.alpha(0.55) })
        .child(icon(&lucide::PLAY, 14.0).color(ink))
        .child(text(says.to_owned()).font(k.ty.ui_medium).color(ink))
        .help(match (s.game.as_ref(), way.count()) {
            _ if running => {
                tr("RimWorld is running. It reads the list of mods only when it starts.").into()
            }
            (Some(_), 0) => tr("Start RimWorld with the saved load order").into(),
            (Some(_), _) => tr("Before you play").into(),
            (None, _) => tr!(
                "Made-up mods have no game to start: run {} with --installed",
                crate::brand::NAME
            ),
        });
    let btn = match running {
        true => btn.disabled(true).opacity(0.5),
        false => btn
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover_brightness(1.08)
            .press_scale(0.97)
            .focus_ring(2.0, 2.0, t.focus)
            .on_press(|s: &mut App| act(s, Action::Play)),
    };
    let btn = super::tour::mark(s, btn, "play");
    if blockers == 0 {
        return btn;
    }
    row().gap(6.0).center_y().child(btn).child(
        row()
            .key("play-blockers")
            .role("button")
            .label(tr_n!(blockers, "{} blocking issue", "{} blocking issues"))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(CONTROL)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(k.radius.md)
            .fill(k.c.danger.bg)
            .border(1.0, k.c.danger.fg.alpha(0.45))
            .hover_fill(k.c.danger.fg.alpha(0.22))
            .focus_ring(2.0, 0.0, t.focus)
            .child(icon(&lucide::CIRCLE_ALERT, 14.0).color(k.c.danger.fg))
            .child(
                text(blockers.to_string())
                    .font(k.ty.ui_medium)
                    .color(k.c.danger.fg),
            )
            .on_press(|s: &mut App| {
                act(
                    s,
                    Action::Screen {
                        screen: Screen::Mods,
                    },
                );
                act(
                    s,
                    Action::Inspect {
                        view: crate::workbench::Inspector::Issues,
                    },
                )
            })
            .help(tr("Review blocking load-order issues in the inspector")),
    )
}

/// Whether the game was found, and whether it is running. Words and a mark, never colour alone.
fn game_status(s: &App, words: bool, k: &Kit) -> El {
    let t = atlas::t();
    let (says, tone): (&str, Color) = if s.live.running {
        (tr("Game running"), t.ready)
    } else if s.game.is_some() {
        (tr("Game detected"), t.ready)
    } else {
        (tr("Demo mode"), t.sub)
    };
    row()
        .key("bar-game")
        .role("status")
        .label(says.to_owned())
        .gap(7.0)
        .px(4.0)
        .center_y()
        .help(says.to_owned())
        .child(el().size(8.0, 8.0).radius(4.0).fill(tone))
        .children(words.then(|| text(says.to_owned()).font(k.ty.small).color(t.sub)))
}

pub fn top_bar(s: &App, k: &Kit) -> El {
    let t = atlas::t();
    let width = atlas::window().0;
    let rail = s.settings.prefs.nav == Nav::Rail;
    let compact = atlas::compact_rail(s);
    let mut mark = row()
        .gap(9.0)
        .center_y()
        .shrink_by(0.0)
        .key("brand")
        .help(format!(
            "{} · {}",
            tr(crate::brand::TAGLINE),
            tr(crate::brand::CREDIT)
        ))
        .child(icon(&icons::HUB, 20.0).color(brand()))
        .children(
            (!rail || !compact)
                .then(|| text(crate::brand::NAME).font(k.ty.body_medium).color(t.ink)),
        );
    // The mark sits over the rail, so the page's controls start where the page does.
    if rail {
        mark = mark.w(atlas::rail_width(s) - 12.0);
        mark = match compact {
            true => mark.justify_center(),
            false => mark.pl(8.0),
        };
    }
    let open = s.screen == Screen::Settings;
    let gear = (!rail).then(|| {
        let mut btn = atlas::icon_button(
            "settings-open",
            &lucide::SETTINGS,
            if open {
                tr("Close Settings")
            } else {
                tr("Settings")
            },
        )
        .size(CONTROL, CONTROL)
        .checked(open)
        .on_press(move |s: &mut App| {
            act(
                s,
                if open {
                    Action::SettingsClose
                } else {
                    Action::SettingsOpen
                },
            )
        });
        if open {
            btn = btn.fill(t.accent_soft);
        }
        super::tour::mark(s, btn, "settings-open")
    });
    let back = (rail && !s.screen_history.is_empty()).then(|| {
        let previous = s.screen_history.last().copied().unwrap_or(Screen::Mods);
        atlas::icon_button(
            "screen-back",
            &lucide::ARROW_LEFT,
            tr!("Back to {} (Alt+Left)", tr(previous.title())),
        )
        .size(CONTROL, CONTROL)
        .on_press(|s: &mut App| act(s, Action::ScreenBack))
    });
    // Unsaved changes stay one press from saved on every screen; Mods has its own header.
    let save =
        (rail && s.screen != Screen::Mods && s.game.is_some() && s.mods.changes() > 0).then(|| {
            atlas::button(
                "bar-save",
                tr("Save"),
                atlas::Kind::Quiet,
                Some(&lucide::SAVE),
            )
            .h(CONTROL)
            .help(tr(
                "Save the load order (the changes are on the Mods screen)",
            ))
            .on_press(|s: &mut App| act(s, Action::Save))
        });
    let assistant = (rail || width >= 1500.0).then(|| {
        let open = s.chat.float_open || crate::assistant::chat::docked_visible(s);
        let mut btn = match width >= 1180.0 {
            true => atlas::button(
                "bar-assistant",
                tr("Assistant"),
                atlas::Kind::Quiet,
                Some(&lucide::SPARKLES),
            ),
            false => {
                atlas::icon_button("bar-assistant", &lucide::SPARKLES, tr("Assistant")).w(CONTROL)
            }
        }
        .h(CONTROL);
        if open {
            btn = btn.fill(t.accent_soft);
        }
        btn.expanded(s.chat.float_open)
            .help(format!(
                "{} ({}+J)",
                tr("Assistant"),
                super::palette::primary()
            ))
            .on_press_tx(|s: &mut App, tx| {
                if crate::assistant::chat::docked_visible(s) {
                    // The docked panel is showing: the button closes it, as the bubble would.
                    act(
                        s,
                        Action::Close {
                            panel: crate::layout::Panel::Assistant,
                        },
                    );
                    return;
                }
                let open = !s.chat.float_open;
                act(s, Action::AssistantFloat { open });
                if open {
                    tx.focus_when_shown("assistant-input", true);
                }
            })
    });
    row()
        .key("toolbar")
        .w_full()
        .h(atlas::BAR)
        .shrink_by(0.0)
        .pl(if rail { 6.0 } else { 16.0 })
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .fill(t.nav)
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(mark)
        .children(back)
        .child(list_selector(s, k))
        .child(el().grow(1.0).min_w(0.0))
        .children((!rail).then(|| tabs(s, k)))
        .child(el().grow(1.0).min_w(0.0))
        .child(search(k))
        .children((rail || width >= 1500.0).then(|| game_status(s, width >= 1280.0 && rail, k)))
        .children(save)
        .children(super::answers::indicator(s, k))
        .children(assistant)
        .children(gear)
        .children(super::play::answer_now(s).map(|b| b.h(CONTROL)))
        .child(play(s, k))
}

/// While customizing: the presets, the closed panels to drag in, and Done or Cancel.
pub fn customize_bar(s: &App, k: &Kit) -> El {
    let sf = surfaces();
    let presets = Preset::ALL
        .into_iter()
        .fold(row().key("presets").gap(4.0), |r, preset| {
            let on = s.screen == Screen::Mods
                && s.layout == preset.layout()
                && preset.matches_options(&s.settings.prefs);
            let mut pill = row()
                .key(format!("preset-{}", preset.key()))
                .role("button")
                .label(tr(preset.label()))
                .checked(on)
                .focusable(true)
                .h(24.0)
                .px(9.0)
                .center_y()
                .radius(6.0)
                .child(
                    text(tr(preset.label()))
                        .font(if on { k.ty.small_medium } else { k.ty.small })
                        .color(if on { k.c.text_strong } else { k.c.text_muted }),
                )
                .on_press(move |s: &mut App| act(s, Action::LayoutStyle { preset }))
                .help(tr(preset.blurb()));
            pill = if on {
                pill.fill(sf.ctl_hi).border(1.0, k.c.bg_accent.alpha(0.75))
            } else {
                pill.fill(clear(sf.ctl_hi)).hover(k.c.hover)
            };
            r.child(pill)
        });
    let default = s.screen.default_layout();
    row()
        .key("customize-bar")
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(k.c.bg_accent.alpha(0.12))
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_focus.alpha(0.5))
        .child(icon(&lucide::LAYOUT, 14.0).color(k.c.icon_accent))
        .child(
            text(tr("Customize layout"))
                .font(k.ty.ui_medium)
                .color(k.c.text_strong),
        )
        .children((s.screen == Screen::Mods).then(|| divider(k)))
        .children((s.screen == Screen::Mods).then_some(presets))
        .child(divider(k))
        .child(tray(s, k))
        .child(el().grow(1.0).min_w(0.0))
        .child(setup_buttons(s, k))
        .children((s.layout != default).then(|| {
            Button::new(tr("Restore default"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| {
                    let layout = s.screen.default_layout();
                    s.set_layout(layout);
                })
                .build(k)
                .key("customize-default")
        }))
        .child(
            Button::new(tr("Cancel"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::CustomizeCancel))
                .build(k)
                .key("customize-cancel")
                .help(tr("Put the layout back as it was (Escape)")),
        )
        .child(
            Button::new(tr("Done"))
                .icon(&lucide::CHECK)
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::CustomizeDone))
                .build(k)
                .key("customize-done"),
        )
}

/// Closed panels: click one to dock it on the right, or drag it onto any panel's edge.
fn tray(s: &App, k: &Kit) -> El {
    let closed = layout::closed_on(&s.layout, s.screen);
    if closed.is_empty() {
        return text(tr("Every panel is open"))
            .key("tray")
            .font(k.ty.small)
            .color(k.c.text_muted);
    }
    closed.into_iter().fold(
        row()
            .key("tray")
            .gap(4.0)
            .center_y()
            .help(tr("Closed panels: drag one onto a panel's edge")),
        |r, panel| {
            r.child(
                row()
                    .key(format!("tray-{}", panel.key()))
                    .role("button")
                    .label(tr!("Dock {}", tr(panel.title())))
                    .focusable(true)
                    .h(26.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .radius(6.0)
                    .border(1.0, k.c.border_weak)
                    .hover(k.c.hover)
                    .cursor(Cursor::Grab)
                    .child(icon(icons::panel(panel), 13.0).color(k.c.icon_muted))
                    .child(
                        text(tr(panel.title()))
                            .font(k.ty.small)
                            .color(k.c.text_base),
                    )
                    .on_press(move |s: &mut App| act(s, Action::Open { panel }))
                    .drag_payload(PanelDrag(panel))
                    .drag_preview_label(tr(panel.title()))
                    .help(tr!(
                        "{}: click to dock it on the right, or drag onto a panel's edge",
                        tr(panel.title())
                    )),
            )
        },
    )
}

fn divider(k: &Kit) -> El {
    el().w(1.0).h(20.0).fill(k.c.border_weak)
}

pub fn status_bar(s: &App, k: &Kit) -> El {
    let sort_again = s.sort_files.offer && !s.live.unavailable && s.live.outside.is_none();
    let sf = surfaces();
    let changes = s.mods.changes();
    let changed = if changes == 0 {
        text(tr("No changes"))
            .font(k.ty.small)
            .color(k.c.text_muted)
    } else {
        text(match s.game {
            Some(_) => tr_n!(changes, "{} unsaved change", "{} unsaved changes"),
            None => tr_n!(
                changes,
                "{} change (made-up mods are never saved)",
                "{} changes (made-up mods are never saved)"
            ),
        })
        .font(k.ty.small)
        .color(k.c.warning.fg)
    };
    let customize = (!s.is_customizing()).then(|| {
        let layout = Button::new(tr("Layout"))
            .icon(&lucide::LAYOUT)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::Customize))
            .build(k)
            .key("customize")
            .help(tr(
                "Customize the layout: move, close and dock panels, or pick a preset",
            ));
        super::tour::mark(s, layout, "customize")
    });
    row()
        .key("status")
        .w_full()
        .h(STATUS)
        .pl(12.0)
        .pr(4.0)
        .gap(14.0)
        .center_y()
        .fill(sf.bar)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_weak)
        .child(
            text(tr!(
                "{} active · {} inactive",
                s.mods.list(Side::Active).len(),
                s.mods.list(Side::Inactive).len()
            ))
            .font(k.ty.small)
            .color(k.c.text_muted),
        )
        .child(changed)
        .children(super::play::running(s, k))
        .children(super::shell::tasks_chip(s, k))
        .child(
            text(tr_n!(s.saves.len(), "{} save", "{} saves"))
                .key("status-saves")
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
        .child(
            text(tr_n!(s.lists.kept.len(), "{} list", "{} lists"))
                .key("status-lists")
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
        .child({
            let notice = text(if s.live.unavailable {
                tr("ModsConfig.xml could not be read").into()
            } else if s.live.outside.is_some() {
                tr!("Load order changed outside {}", crate::brand::NAME)
            } else if sort_again {
                tr("Load rules changed.").into()
            } else {
                tr(&s.notice).to_owned()
            })
            .key("notice")
            .role("status")
            .font(k.ty.small)
            .color(k.c.text_base);
            if sort_again {
                notice
            } else {
                notice.grow(1.0).truncate()
            }
        })
        .children(sort_again.then(|| {
            text(tr("Sort again"))
                .key("status-sort-again")
                .role("button")
                .label(tr("Sort again"))
                .focusable(true)
                .font(k.ty.small)
                .color(k.c.text_accent)
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut App| act(s, Action::Sort))
        }))
        .children(sort_again.then(|| el().grow(1.0)))
        .children(super::shell::last_start(s, k).filter(|_| s.live.outside.is_none()))
        .children(
            (s.live.outside.is_none() && s.shell.last_start.is_none()).then(|| {
                let source = if s.game.is_none() {
                    tr("Demo mode · --installed loads installed mods").to_owned()
                } else {
                    crate::language::put(&s.source)
                };
                let started = s
                    .mod_updates
                    .last_start
                    .and_then(|seconds| i64::try_from(seconds).ok())
                    .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0));
                let label = started.map_or_else(
                    || source.clone(),
                    |time| {
                        tr!(
                            "Last game start: {}",
                            time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
                        )
                    },
                );
                text(label)
                    .key("status-source")
                    .help(source)
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .shrink()
                    .truncate()
            }),
        )
        .child(super::shell::history_button(s, k))
        .children(s.live.outside.is_some().then(|| {
            row().gap(4.0).children(
                [
                    (tr("Use disk order"), "outside-use", Action::UseOutsideOrder),
                    (tr("Keep my order"), "outside-keep", Action::KeepMyOrder),
                ]
                .map(|(label, key, action)| {
                    Button::new(label)
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::GhostMuted)
                        .on_press(move |s: &mut App| act(s, action.clone()))
                        .build(k)
                        .key(key)
                }),
            )
        }))
        .children(customize)
}

/// Share this workbench as a code, apply someone else's, or put yours back after trying one.
fn setup_buttons(s: &App, k: &Kit) -> El {
    let copy = Button::new(tr("Copy setup"))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut App| {
            act(
                s,
                Action::SetupExport {
                    name: None,
                    include_theme: true,
                },
            )
        })
        .build(k)
        .key("setup-copy")
        .help(tr(
            "Copy a code for this layout (every tab, navigation and theme) to share",
        ));
    let paste = Button::new(tr("Paste setup"))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .on_press_tx(|_: &mut App, tx| {
            tx.read_clipboard(|s: &mut App, content, _| {
                let text = content.text().to_string();
                act(
                    s,
                    Action::SetupImport {
                        text,
                        include_theme: true,
                    },
                );
            })
        })
        .build(k)
        .key("setup-paste")
        .help(tr("Apply a setup code someone shared (from the clipboard)"));
    let undo = s.setup_before.is_some().then(|| {
        Button::new(tr("Undo setup"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::SetupUndo))
            .build(k)
            .key("setup-undo")
            .help(tr("Put your own setup back"))
    });
    row()
        .key("setup-share")
        .gap(4.0)
        .center_y()
        .child(copy)
        .child(paste)
        .children(undo)
}

#[cfg(test)]
mod rail_tests {
    use super::rail_spacing;

    #[test]
    fn the_rail_names_its_groups_when_there_is_room_and_packs_in_a_short_window() {
        let (h, named) = rail_spacing(560.0);
        assert!(!named && h >= 30.0, "{h} {named}");
        let (h, named) = rail_spacing(1080.0);
        assert!(named && h == 40.0, "{h} {named}");
    }
}
