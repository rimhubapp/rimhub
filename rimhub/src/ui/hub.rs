//! The Hub screen (Atlas view 1): the latest readable colony on a banner, then what changed in
//! the player's mods, newest first, beside the Workshop suggestions.
//!
//! The logic (filters, grouping, the rail's count) is `crate::hub::view`; this draws it and
//! builds actions. Rows are `virtual_rows` of computed heights: a row is a few fixed lines, plus
//! the note (closed to two lines, or open in full), whose height is worked out from its length
//! rather than measured, so a row that hasn't been shown is never laid out.
//!
//! Wide, the feed and the suggestions sit side by side at 7 to 5. Below `SPLIT_FROM` the page
//! stacks instead: the suggestions open behind a Mod activity / Workshop toggle.

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Placement, Popover,
    ScrollBar, Switch,
};

use super::atlas;
use super::chrome::{Mark, Tone};
use super::{act, lucide, surfaces};
use crate::app::{Action, App};
use crate::hub::view::{self, Feed, Group, Line, Notice, Scope, Since};
use crate::hub::{Act, Item, Source, State, steam};
use crate::language::tr;
use crate::layout::Screen;
use crate::model::Side;
use crate::tr;

const PAD: f32 = 8.0;
/// How much of a note a closed row shows, in lines.
const CLOSED_LINES: usize = 2;
/// Width of a row's picture or glyph.
const THUMB: (f32, f32) = (36.0, 24.0);
/// A suggestion's cover, as the Workshop's cache holds it (16 by 9 near enough).
const COVER: (f32, f32) = (104.0, 60.0);
/// What a row spends across besides its note: padding, the dot, the picture, the gaps and the
/// scroll bar.
const ACROSS: f32 = 12.0 * 2.0 + 8.0 + THUMB.0 + 10.0 * 2.0 + 12.0;
/// How wide a typical character of the note's font is, as a share of its size. High on
/// purpose: a row taller than its text leaves a gap, one shorter would clip.
const ADVANCE: f32 = 0.55;
/// The note's font size at text scale 1 (`k.ty.text_small`).
const NOTE_FONT: f32 = 14.0;
/// The widest a row's note gets, in points: past this a line is tiring to read.
const BODY_MAX: f32 = 720.0;
/// The feed's share of the width when the suggestions sit beside it; the rest is theirs.
const FEED_SHARE: f32 = 7.0 / 12.0;
/// Narrower than this, the feed and the suggestions stack behind a toggle.
const SPLIT_FROM: f32 = 980.0;
/// The banner's height: wide, and stacked.
const BANNER_WIDE: f32 = 232.0;
const BANNER_STACKED: f32 = 136.0;

/// The sizes a row's lines take at the text size and window width on show. Rows are
/// `virtual_rows`, so their heights are worked out, not measured.
struct Metrics {
    group: f32,
    line: f32,
    title: f32,
    body_line: f32,
    more: f32,
    /// How many "units" (a Latin letter is one, a wide character two) a line of the note holds.
    per_line: usize,
}

/// The width the Hub has across, in points: the window less the rail, less the page's sides,
/// and the share it has when another panel sits beside it.
fn width(s: &App) -> f32 {
    let share = if s.layout.panes().len() > 1 { 0.5 } else { 1.0 };
    atlas::content_width(s) * share
}

/// Whether the feed and the suggestions sit side by side: they do unless the suggestions are
/// hidden or the window is too narrow for both.
fn beside(s: &App) -> bool {
    !s.settings.prefs.hide_hub_workshop && width(s) >= SPLIT_FROM
}

/// The room the page's contents have, between its sides.
fn across(s: &App) -> f32 {
    (width(s) - 2.0 * atlas::gutter(s)).max(0.0)
}

/// The feed's width: its share beside the suggestions, else all of the page.
fn feed_width(s: &App) -> f32 {
    match beside(s) {
        true => across(s) * FEED_SHARE,
        false => across(s),
    }
}

fn metrics(s: &App) -> Metrics {
    let prefs = &s.settings.prefs;
    let scale = prefs.text_scale.max(0.5);
    // A taller font grows the fixed lines; a smaller one leaves them as they are.
    let fixed = scale.max(1.0);
    // The note is capped at BODY_MAX, so a wide window doesn't make it a very long line.
    let room = (feed_width(s) - ACROSS).clamp(120.0, BODY_MAX);
    Metrics {
        group: 32.0 * fixed,
        line: 22.0 * fixed,
        title: 20.0 * fixed,
        body_line: (20.0 * scale).ceil(),
        more: 22.0 * fixed,
        per_line: ((room / (NOTE_FONT * scale * ADVANCE)) as usize).max(12),
    }
}

/// The width bucket and text size the heights depend on, for the rows' version.
fn metrics_key(s: &App) -> (u32, u32) {
    let m = metrics(s);
    (m.per_line as u32 / 4, s.settings.prefs.text_scale.to_bits())
}

/// A short stable stand-in for an item's id in element keys (ids hold colons and paths).
pub fn hash(id: &str) -> String {
    format!("{:08x}", hash_of(id))
}

/// The number behind `hash`: what a row's menu names its item by, since the items' places move
/// whenever the feed is added to.
pub fn hash_of(id: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in id.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    h
}

/// The rail's mark: how many unread items the load order's mods have.
pub(super) fn mark(s: &App) -> Option<Mark> {
    let n = view::feed(s).rail;
    if n == 0 {
        return s.hub.fetching().then(|| Mark {
            text: "…".into(),
            tone: Tone::Accent,
            pill: false,
            said: None,
        });
    }
    Some(Mark {
        text: if n > 99 { "99+".into() } else { n.to_string() },
        tone: Tone::Accent,
        pill: true,
        said: Some(tr!("Hub · {} unread in your load order", n)),
    })
}

/// The panel header's count (only shown when the Hub shares a screen with other panels).
pub fn count(s: &App) -> Option<String> {
    let f = view::feed(s);
    Some(tr!("{} unread", f.unread))
}

fn source_label(source: Source) -> &'static str {
    match source {
        Source::Steam => tr("Steam"),
        Source::Commit => tr("Git"),
        Source::Release => tr("Release"),
        Source::About => tr("About"),
        Source::RimWorld => tr("RimWorld"),
        Source::You => tr("You"),
    }
}

/// How much of the hue tints a badge's fill.
pub(crate) const BADGE_TINT: f32 = 0.18;

/// The kind's badge: its name in the strong text colour on a tint of its hue, which keeps the
/// text readable whatever the hue is.
fn badge(source: Source, key: String, k: &Kit) -> El {
    let c = super::panels::source_hue(source);
    row()
        .key(key)
        .h(16.0)
        .px(5.0)
        .center()
        .radius(3.0)
        .fill(c.alpha(BADGE_TINT))
        .border(1.0, c.alpha(0.5))
        .child(
            text(source_label(source))
                .font(k.ty.small_medium)
                .color(k.c.text_strong),
        )
}

pub(crate) const SOURCES: [Source; 6] = [
    Source::Steam,
    Source::Commit,
    Source::Release,
    Source::About,
    Source::RimWorld,
    Source::You,
];

fn source_key(source: Source) -> &'static str {
    match source {
        Source::Steam => "steam",
        Source::Commit => "commit",
        Source::Release => "release",
        Source::About => "about",
        Source::RimWorld => "rimworld",
        Source::You => "you",
    }
}

/// Hangul, kana and CJK characters, about twice a Latin letter's width.
fn wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF | 0x2E80..=0xA4CF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x20000..=0x3FFFF)
}

fn units(line: &str) -> usize {
    line.chars().map(|c| if wide(c) { 2 } else { 1 }).sum()
}

/// How many lines the whole note takes.
fn open_lines(body: &str, m: &Metrics) -> usize {
    body.lines()
        .map(|l| units(l).div_ceil(m.per_line).max(1))
        .sum()
}

/// A body that needs Show more to be read whole.
fn long(body: &str, m: &Metrics) -> bool {
    open_lines(body, m) > CLOSED_LINES
}

/// A row's height: the fixed lines, then the note closed to two lines or open in full.
fn row_height(s: &App, line: Line) -> f32 {
    let m = metrics(s);
    let Line::Item(i) = line else {
        return m.group;
    };
    let Some(item) = s.hub.items.get(i) else {
        return m.line;
    };
    let body = item.body();
    let mut h = PAD * 2.0 + m.line + m.title;
    if !body.is_empty() {
        let open = s.hub.view.open.contains(&item.id);
        let full = item.full_body();
        let lines = if open {
            open_lines(&full, &m)
        } else {
            open_lines(&body, &m).min(CLOSED_LINES)
        };
        h += lines as f32 * m.body_line;
        if full != body || long(&body, &m) {
            h += m.more;
        }
    }
    h
}

/// The latest save that reads: the one the Saves screen lists first.
fn latest_readable(s: &App) -> Option<&crate::saves::Save> {
    s.saves
        .read
        .as_ref()
        .and_then(|r| r.saves.iter().find(|save| save.header.is_ok()))
}

pub fn body(s: &App, k: &Kit) -> El {
    let feed = view::feed(s);
    let hidden = s.settings.prefs.hide_hub_workshop;
    if hidden {
        return col()
            .key("hub")
            .w_full()
            .h_full()
            .min_h(0.0)
            .min_w(0.0)
            .px(atlas::gutter(s))
            .pt(16.0)
            .pb(16.0)
            .gap(16.0)
            .child(banner(s, false))
            .child(feed_column(s, &feed, k, Layout::Alone));
    }
    if beside(s) {
        let first = s.settings.prefs.hub_workshop_first;
        let suggestions = col()
            .w_frac(1.0 - FEED_SHARE)
            .h_full()
            .min_h(0.0)
            .min_w(0.0)
            .px(24.0)
            .child(discover_panel(s, k));
        let feed_el = feed_column(s, &feed, k, Layout::Beside);
        let (left, right) = if first {
            (suggestions, feed_el)
        } else {
            (feed_el, suggestions)
        };
        let columns = row()
            .w_full()
            .h_full()
            .min_h(0.0)
            .min_w(0.0)
            .grow(1.0)
            .child(left)
            .child(right);
        return col()
            .key("hub")
            .w_full()
            .h_full()
            .min_h(0.0)
            .min_w(0.0)
            .px(atlas::gutter(s))
            .pt(16.0)
            .pb(16.0)
            .gap(16.0)
            .child(banner(s, false))
            .child(columns);
    }
    // Stacked: the banner and the toggle sit above whichever one is showing, which takes the
    // rest of the height and scrolls on its own. The suggestions open behind the toggle.
    let open = s.hub.view.suggestions;
    let views = atlas::tabs(
        "hub-views",
        tr("Hub views"),
        vec![
            atlas::tab("hub-tab-changes", tr("Mod activity"), !open)
                .on_press(|s: &mut App| act(s, Action::HubSuggestions { open: false })),
            atlas::tab("hub-tab-suggestions", tr("Workshop suggestions"), open)
                .on_press(|s: &mut App| act(s, Action::HubSuggestions { open: true })),
        ],
    );
    let (tabs_above, below) = match open {
        true => (Some(views), discover_panel(s, k)),
        false => (None, feed_column(s, &feed, k, Layout::Stacked(Some(views)))),
    };
    col()
        .key("hub")
        .w_full()
        .h_full()
        .min_h(0.0)
        .min_w(0.0)
        .px(atlas::gutter(s))
        .pt(12.0)
        .pb(12.0)
        .gap(12.0)
        .child(banner(s, true))
        .children(tabs_above)
        .child(below)
}

/// Where the feed sits: beside the suggestions, alone on a wide window, or stacked above a
/// page that scrolls.
enum Layout {
    Beside,
    Alone,
    /// Carries the view tabs, which stand in for the feed's heading.
    Stacked(Option<El>),
}

/// The lead: the latest readable colony on a horizon (the player's map frame when one is kept,
/// else RimHub's own landscape), its profile and mod count, and the one amber action.
fn banner(s: &App, stacked: bool) -> El {
    let t = atlas::t();
    let save = latest_readable(s);
    // A short stacked window gets one line: the colony and its action, leaving the feed room.
    let short = stacked && atlas::window().1 < 800.0;
    let height = match (short, stacked) {
        (true, _) => atlas::control_height() + 40.0,
        (false, true) => BANNER_STACKED,
        (false, false) => BANNER_WIDE,
    };
    let profile: String = s
        .lists
        .chosen
        .clone()
        .unwrap_or_else(|| tr("Current").into());
    let mods = s.mods.list(Side::Active).len();
    let seed = save.and_then(|save| save.seed()).map_or(0, hash_of);
    let photo = save
        .and_then(|save| save.preview.as_deref())
        .and_then(|p| s.images.get(p, crate::images::HERO));
    let pin = |e: El| e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    let mut art = Vec::new();
    match photo {
        Some(pixels) => {
            art.push(
                pin(el().key("hub-banner-art").fill(t.well))
                    .pixels_fit(&pixels, rune::SurfaceFit::Fill)
                    .a11y_hidden(),
            );
            // The side the text sits on is darkened, so the words read over the picture.
            art.push(
                el().key("hub-banner-shade")
                    .pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(across(s) * 0.62)
                    .fill(atlas::art_shade().alpha(0.82)),
            );
        }
        None => art.push(pin(atlas::landscape("hub-banner-art", seed, true))),
    }
    let name = match save {
        Some(save) => save.colony_name().unwrap_or(&save.name).to_owned(),
        None => tr("No readable save yet").into(),
    };
    let title = match stacked {
        true => atlas::heading("hub-banner-title", name),
        false => atlas::display("hub-banner-title", name),
    }
    .color(atlas::art_ink());
    let mut actions = row()
        .key("hub-banner-actions")
        .flex_wrap()
        .gap(8.0)
        .center_y();
    match save {
        Some(save) if crate::play::has_resume(s) => {
            let (resume, review) = (save.file.clone(), save.file.clone());
            actions = actions
                .child(
                    atlas::button(
                        "hub-resume",
                        tr("Resume"),
                        atlas::Kind::Primary,
                        Some(&lucide::PLAY),
                    )
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::ResumeSave {
                                file: resume.clone(),
                            },
                        )
                    }),
                )
                .child(
                    atlas::button(
                        "hub-latest-save",
                        tr("Review save"),
                        atlas::Kind::Secondary,
                        None,
                    )
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::SavesSelect {
                                name: review.clone(),
                            },
                        )
                    }),
                );
        }
        Some(save) => {
            // Resuming isn't offered here, so the amber action opens the save on its screen.
            let file = save.file.clone();
            actions = actions.child(
                atlas::button(
                    "hub-latest-save",
                    tr("Open save"),
                    atlas::Kind::Primary,
                    None,
                )
                .on_press(move |s: &mut App| act(s, Action::SavesSelect { name: file.clone() })),
            );
        }
        None => {
            actions = actions.child(
                atlas::button(
                    "hub-play",
                    tr("Play"),
                    atlas::Kind::Primary,
                    Some(&lucide::PLAY),
                )
                .on_press(|s: &mut App| act(s, Action::Play)),
            );
        }
    }
    let mut words = col()
        .key("hub-banner-text")
        .min_w(0.0)
        .gap(8.0)
        .px(atlas::gutter(s))
        .child(
            atlas::label(match save {
                Some(_) => tr("Latest readable colony"),
                None => tr("Saves"),
            })
            .color(atlas::art_sub()),
        )
        .child(title)
        .child(
            atlas::meta(format!(
                "{profile} · {}",
                crate::tr_n!(mods, "{} active mod", "{} active mods")
            ))
            .key("hub-banner-meta")
            .color(atlas::art_sub()),
        );
    if save.is_none() {
        words = words.child(
            atlas::meta(tr("Saves appear here after the game writes one.")).color(atlas::art_sub()),
        );
    }
    if short {
        words = row()
            .key("hub-banner-text")
            .min_w(0.0)
            .gap(16.0)
            .px(atlas::gutter(s))
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        atlas::heading(
                            "hub-banner-title",
                            match save {
                                Some(save) => save.colony_name().unwrap_or(&save.name).to_owned(),
                                None => tr("No readable save yet").into(),
                            },
                        )
                        .color(atlas::art_ink()),
                    )
                    .child(
                        atlas::meta(format!(
                            "{profile} · {}",
                            crate::tr_n!(mods, "{} active mod", "{} active mods")
                        ))
                        .key("hub-banner-meta")
                        .color(atlas::art_sub())
                        .truncate(),
                    ),
            )
            .child(actions);
    } else {
        words = words.child(actions.pt(8.0));
    }
    col()
        .key("hub-banner")
        .role("region")
        .label(tr("Latest readable colony"))
        .w_full()
        .h(height)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(t.raised)
        .justify_center()
        .children(art)
        .child(words.w_frac(if stacked { 1.0 } else { 0.62 }))
}

fn pill(key: String, label: String, on: bool, press: Action, k: &Kit) -> El {
    let t = atlas::t();
    row()
        .key(key)
        .role("tab")
        .label(label.clone())
        .a11y_selected(on)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .h(k.text_size(30.0))
        .px(10.0)
        .radius(6.0)
        .center_y()
        .fill(if on {
            t.accent_soft
        } else {
            t.accent_soft.alpha(0.0)
        })
        .hover_fill(if on { t.accent_soft } else { t.hover })
        .press_fill(t.pressed)
        .focus_ring(2.0, -2.0, t.focus)
        .child(text(label).font(k.ty.text_xsmall_medium).color(if on {
            t.accent_ink
        } else {
            t.sub
        }))
        .on_press(move |s: &mut App| act(s, press.clone()))
}

fn segmented(key: &str, label: &str, pills: Vec<El>) -> El {
    row()
        .key(key.to_owned())
        .role("tablist")
        .label(label.to_owned())
        .focus_group()
        .directional_focus()
        .padding(2.0)
        .gap(2.0)
        .radius(8.0)
        .fill(atlas::t().well)
        .center_y()
        .flex_wrap()
        .children(pills)
}

pub(super) fn show(s: &mut App, scope: Scope, since: Since) {
    for action in [
        Action::HubScope { scope },
        Action::HubSince { since },
        Action::HubSources { only: Vec::new() },
        Action::HubUnreadOnly { on: false },
        Action::Screen {
            screen: crate::layout::Screen::Hub,
        },
    ] {
        act(s, action);
    }
}

fn refresh(s: &App, k: &Kit) -> El {
    Button::new(if s.hub.fetching() {
        tr("Fetching…")
    } else {
        // A press asks the network again, so it is a check whatever is already shown.
        tr("Check now")
    })
    .icon(&lucide::REFRESH)
    .variant(ButtonVariant::Neutral)
    .control_size(ControlSize::Large)
    .disabled(s.hub.fetching())
    .on_press(|s: &mut App| act(s, Action::HubRefresh { name: None }))
    .build(k)
    .key("hub-refresh")
}

/// "N muted": opens the list of muted mods, the only place a mute can be undone from the Hub.
fn muted_chip(s: &App, k: &Kit) -> Option<El> {
    let n = s.hub.seen.muted.len();
    (n > 0).then(|| {
        let open = s.hub.view.muted_open;
        Button::new(tr!("{} muted", n))
            .icon(&lucide::EYE_OFF)
            .variant(if open {
                ButtonVariant::Neutral
            } else {
                ButtonVariant::GhostMuted
            })
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::HubMutedList { open: !open }))
            .build(k)
            .key("hub-muted")
            .help(tr("Muted mods"))
    })
}

/// The muted mods, each with an Unmute button, when the chip has unfolded them.
fn muted_list(s: &App, k: &Kit) -> Option<El> {
    if !s.hub.view.muted_open {
        return None;
    }
    let mods = view::muted(s);
    if mods.is_empty() {
        return None;
    }
    Some(
        row()
            .key("hub-muted-list")
            .w_full()
            .px(12.0)
            .py(6.0)
            .gap(8.0)
            .flex_wrap()
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
            .child(
                text(tr("Muted mods"))
                    .font(k.ty.text_small)
                    .color(k.c.text_muted),
            )
            .children(mods.into_iter().map(|(key, name)| {
                let press = key.clone();
                row()
                    .key(format!("hub-muted-{key}"))
                    .gap(6.0)
                    .center_y()
                    .child(
                        text(name.clone())
                            .font(k.ty.text_small)
                            .color(k.c.text_base),
                    )
                    .child(
                        Button::new(tr("Unmute"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Large)
                            .on_press(move |s: &mut App| {
                                act(
                                    s,
                                    Action::HubMute {
                                        name: press.clone(),
                                        muted: false,
                                    },
                                )
                            })
                            .build(k)
                            .key(format!("hub-unmute-{key}"))
                            .label(tr!("Unmute {}", name)),
                    )
            })),
    )
}

fn header(s: &App, feed: &Feed, lead: Option<El>, k: &Kit) -> El {
    let v = &s.hub.view;
    let scope_pills = {
        let mut p = vec![
            pill(
                "hub-filter-scope-active".into(),
                tr("Active list").into(),
                v.scope == Scope::Active,
                Action::HubScope {
                    scope: Scope::Active,
                },
                k,
            ),
            pill(
                "hub-filter-scope-installed".into(),
                tr("All installed").into(),
                v.scope == Scope::Installed,
                Action::HubScope {
                    scope: Scope::Installed,
                },
                k,
            ),
        ];
        if let Scope::Mod { name } = &v.scope {
            p.push(pill(
                "hub-filter-scope-mod".into(),
                name.clone(),
                true,
                Action::HubScope {
                    scope: Scope::Mod { name: name.clone() },
                },
                k,
            ));
        }
        segmented("hub-filter-scope", tr("Whose news"), p)
    };
    let since_pills = {
        let choices = [
            ("last", tr("Since last launch"), Since::LastLaunch),
            ("7", tr("7 days"), Since::Days(7)),
            ("30", tr("30 days"), Since::Days(30)),
            ("all", tr("All kept"), Since::All),
        ];
        segmented(
            "hub-filter-since",
            tr("How far back"),
            choices
                .into_iter()
                .map(|(key, label, since)| {
                    pill(
                        format!("hub-filter-since-{key}"),
                        label.into(),
                        v.since == since,
                        Action::HubSince { since },
                        k,
                    )
                })
                .collect(),
        )
    };
    let source_pills = {
        let mut p = vec![pill(
            "hub-filter-source-all".into(),
            tr("All sources").into(),
            v.sources.is_empty(),
            Action::HubSources { only: Vec::new() },
            k,
        )];
        for source in SOURCES {
            let on = v.sources.contains(&source);
            let mut only = v.sources.clone();
            if on {
                only.retain(|x| *x != source);
            } else {
                only.push(source);
            }
            p.push(pill(
                format!("hub-filter-source-{}", source_key(source)),
                source_label(source).into(),
                on,
                Action::HubSources { only },
                k,
            ));
        }
        segmented("hub-filter-source", tr("Kinds of news"), p)
    };
    let unread = row()
        .key("hub-filter-unread-row")
        .gap(6.0)
        .center_y()
        .child(
            Switch::new(v.unread_only)
                .label(tr("Unread only"))
                .hide_label()
                .on_toggle(|s: &mut App| {
                    let on = !s.hub.view.unread_only;
                    act(s, Action::HubUnreadOnly { on })
                })
                .build(k)
                .key("hub-filter-unread"),
        )
        .child(
            text(tr("Unread only"))
                .font(k.ty.text_small)
                .color(k.c.text_muted),
        );
    let counts = shown_counts(s, feed);
    let mut summary = summary_parts(&counts, feed.unread);
    if let Some(at) = v.checked {
        let ago = crate::launches::relative_week(at, crate::launches::now());
        summary.insert(0, tr!("Checked {}", ago));
    }
    if steam::fallback(s) {
        summary.push(tr("Steam API key absent").into());
    }
    col()
        .key("hub-header")
        .w_full()
        .gap(10.0)
        .pb(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .child(lead.unwrap_or_else(|| atlas::heading("hub-title", tr("Mod activity"))))
                .child(el().grow(1.0))
                .children(muted_chip(s, k))
                .child(sources_button(s, k))
                .child(refresh(s, k))
                .children((!s.hub.items.is_empty()).then(|| {
                    Button::new(tr("Mark all read"))
                        .icon(&lucide::CHECK)
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .disabled(feed.unread == 0)
                        .on_press(|s: &mut App| act(s, Action::HubReadAll))
                        .build(k)
                        .key("hub-mark-all")
                        .help(if feed.unread == 0 {
                            tr("Mark visible items as read").to_owned()
                        } else {
                            tr!("Mark {} visible items as read", feed.unread)
                        })
                })),
        )
        .child(
            row()
                .key("hub-filters")
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .center_y()
                .child(scope_pills)
                .child(source_pills)
                .child(since_pills)
                .child(unread),
        )
        .child(
            text(summary.join(" · "))
                .key("hub-summary")
                .font(k.ty.text_small)
                .color(k.c.text_muted)
                .wrap(),
        )
}

/// Exact counts over the items the feed shows, filters applied.
fn shown_counts(s: &App, feed: &Feed) -> crate::hub::Counts {
    crate::hub::tally(
        s,
        feed.lines.iter().filter_map(|line| match line {
            Line::Item(at) => s.hub.items.get(*at),
            Line::Group(_) => None,
        }),
    )
}

/// The summary line's parts, exact: how many changes from how many mods, how many are unread,
/// and how many updates are waiting to be installed.
fn summary_parts(counts: &crate::hub::Counts, unread: usize) -> Vec<String> {
    let mut parts = Vec::new();
    if counts.items > 0 {
        let changes = crate::tr_n!(counts.items, "{} change", "{} changes");
        parts.push(if counts.mods == 0 {
            changes
        } else {
            format!(
                "{changes} {}",
                crate::tr_n!(counts.mods, "from {} mod", "from {} mods")
            )
        });
    }
    parts.push(tr!("{} unread", unread));
    if counts.pending > 0 {
        parts.push(crate::tr_n!(
            counts.pending,
            "{} update waiting",
            "{} updates waiting"
        ));
    }
    parts
}

/// The "Sources" button: opens the switches for what the Hub reads (the same ones as Settings).
fn sources_button(s: &App, k: &Kit) -> El {
    let open = s.hub.view.sources_open;
    let button = Button::new(tr("Sources"))
        .icon(&lucide::FUNNEL)
        .variant(ButtonVariant::Neutral)
        .pressed(open)
        .control_size(ControlSize::Large)
        .on_press(move |s: &mut App| act(s, Action::HubSourcesMenu { open: !open }))
        .build(k)
        .key("hub-sources")
        .help(tr("Choose which news the Hub reads"));
    Popover::new("hub-sources-popover")
        .trigger(button)
        .build_trigger(k)
}

/// The popover under the Sources button: Git releases, Workshop links and RimWorld news, each a
/// switch that does what its Settings row does, and where the Workshop suggestions go.
pub fn sources_overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if !s.hub.view.sources_open {
        return;
    }
    let prefs = &s.settings.prefs;
    let line = |key: &str, label: String, hint: String, on: bool, press: fn(&mut App)| {
        super::settings::switch_row(
            label.clone(),
            &hint,
            Switch::new(on)
                .label(label)
                .hide_label()
                .on_toggle(press)
                .build(k)
                .key(key.to_owned()),
            k,
        )
    };
    let mut body = col().w_full().gap(10.0).child(line(
        "hub-sources-git",
        tr("Git releases").into(),
        tr("Release notes for Git mods.").into(),
        prefs.git_releases,
        |s| {
            let on = !s.settings.prefs.git_releases;
            act(s, Action::HubGitReleases { on })
        },
    ));
    // Without Git releases nothing is asked, so the Workshop links have nothing to add to.
    if prefs.git_releases {
        body = body.child(line(
            "hub-sources-workshop",
            tr("Workshop links").into(),
            tr("Also ask about Workshop mods whose About page links to Git.").into(),
            prefs.git_releases_workshop,
            |s| {
                let on = !s.settings.prefs.git_releases_workshop;
                act(s, Action::HubGitReleasesWorkshop { on })
            },
        ));
    }
    body = body.child(line(
        "hub-sources-news",
        tr("RimWorld news").into(),
        tr("RimWorld news. Checked at most once daily.").into(),
        prefs.rimworld_news,
        |s| {
            let on = !s.settings.prefs.rimworld_news;
            act(s, Action::HubNews { on })
        },
    ));
    body = body.child(line(
        "hub-show-discovery",
        tr("Workshop suggestions").into(),
        tr("Show on wide screens").into(),
        !prefs.hide_hub_workshop,
        |s| {
            act(
                s,
                Action::HubWorkshop {
                    visible: s.settings.prefs.hide_hub_workshop,
                    first: s.settings.prefs.hub_workshop_first,
                },
            )
        },
    ));
    if !prefs.hide_hub_workshop {
        body = body.child(line(
            "hub-discovery-first",
            tr("Workshop on the left").into(),
            tr("Place suggestions before the feed").into(),
            prefs.hub_workshop_first,
            |s| {
                act(
                    s,
                    Action::HubWorkshop {
                        visible: true,
                        first: !s.settings.prefs.hub_workshop_first,
                    },
                )
            },
        ));
    }
    Popover::new("hub-sources-popover")
        .title(tr("Sources"))
        .open(true)
        .placement(Placement::BottomEnd)
        .width(340.0)
        .child(body)
        .on_close(|s: &mut App| act(s, Action::HubSourcesMenu { open: false }))
        .build_overlay(k, layer);
}

/// One calm line for the feed as a whole: offline, backing off, or a source that failed.
fn notice(s: &App, k: &Kit) -> Option<El> {
    let v = &s.hub.view;
    let said = match v.notice.as_ref()? {
        Notice::Offline => match v.checked {
            Some(at) => tr!(
                "Offline · showing what was fetched {}",
                crate::launches::relative_week(at, crate::launches::now())
            ),
            None => tr("Offline · showing what was fetched earlier").into(),
        },
        Notice::Refused { until } => tr!(
            "Steam asked RimHub to slow down; trying again at {}",
            crate::launches::moment(*until)
                .split(' ')
                .next_back()
                .unwrap_or_default()
        ),
        Notice::Failed(why) => why.clone(),
    };
    let danger = matches!(v.notice, Some(Notice::Failed(_)));
    let tone = if danger { &k.c.danger } else { &k.c.warning };
    Some(
        row()
            .key("hub-notice")
            .role("status")
            .label(said.clone())
            .w_full()
            .px(12.0)
            .py(6.0)
            .gap(8.0)
            .center_y()
            .fill(tone.bg)
            .border_sides([0.0, 0.0, 1.0, 0.0], tone.border)
            .child(icon(&lucide::ALERT, 14.0).color(tone.fg))
            .child(
                text(said)
                    .font(k.ty.text_small)
                    .color(tone.fg)
                    .wrap()
                    .shrink()
                    .min_w(0.0),
            )
            .child(el().grow(1.0))
            .child(
                Button::new(tr("Try again"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .disabled(s.hub.fetching())
                    .on_press(|s: &mut App| act(s, Action::HubRefresh { name: None }))
                    .build(k)
                    .key("hub-notice-retry"),
            ),
    )
}

/// Workshop settings, where the source and the suggestions are set up.
fn open_workshop_settings(s: &mut App) {
    act(s, Action::SettingsOpen);
    act(
        s,
        Action::SettingsPage {
            page: crate::settings_screen::Page::Workshop,
        },
    );
}

/// No rows: nothing yet, or the filters hide it all.
fn none(s: &App, feed: &Feed) -> El {
    let v = &s.hub.view;
    if s.hub.items.is_empty() {
        return atlas::empty(
            "hub-empty",
            &lucide::NEWSPAPER,
            tr("No changes yet"),
            tr("About files are tracked locally. Enable update checks for Workshop notes."),
            Some(
                atlas::button("hub-settings", tr("Settings"), atlas::Kind::Secondary, None)
                    .on_press(|s: &mut App| open_workshop_settings(s)),
            ),
        );
    }
    let says = if v.unread_only && feed.matching > 0 {
        match v.scope {
            Scope::Active => "Nothing unread in your active list",
            _ => "Nothing unread here",
        }
    } else {
        "Nothing matches these filters"
    };
    atlas::empty(
        "hub-none",
        &lucide::NEWSPAPER,
        says,
        "",
        Some(
            atlas::button("hub-show-all", tr("Show all"), atlas::Kind::Secondary, None).on_press(
                |s: &mut App| {
                    for a in [
                        Action::HubUnreadOnly { on: false },
                        Action::HubSources { only: Vec::new() },
                        Action::HubSince { since: Since::All },
                        Action::HubScope {
                            scope: Scope::Installed,
                        },
                    ] {
                        act(s, a);
                    }
                },
            ),
        ),
    )
}

/// The feed's column: its header, a notice, the muted list, then the rows (or what the filters
/// leave). Beside the suggestions it takes 7 of 12; stacked, its list keeps a height of its own.
fn feed_column(s: &App, feed: &Feed, k: &Kit, layout: Layout) -> El {
    let column = match layout {
        Layout::Beside => col().w_frac(FEED_SHARE).h_full().min_h(0.0).min_w(0.0),
        Layout::Alone | Layout::Stacked(_) => col().w_full().grow(1.0).min_h(0.0).min_w(0.0),
    };
    let lead = match layout {
        Layout::Stacked(views) => views,
        _ => None,
    };
    let mut c = column
        .key("hub-feed")
        .gap(12.0)
        .child(header(s, feed, lead, k));
    if let Some(list) = muted_list(s, k) {
        c = c.child(list);
    }
    if let Some(chip) = notice(s, k) {
        c = c.child(chip);
    }
    c.child(if feed.lines.is_empty() {
        none(s, feed)
    } else {
        feed_list(s, k)
    })
}

fn feed_list(s: &App, k: &Kit) -> El {
    let feed = view::feed(s);
    let kit = k.clone();
    let version = (
        s.hub.revision(),
        s.mods.revision(),
        s.settings.prefs.language.as_deref(),
        metrics_key(s),
    );
    let rows = col()
        .key("hub-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version(version)
        .virtual_row_heights(|s: &App, i| {
            view::feed(s)
                .lines
                .get(i)
                .map_or(22.0, |&l| row_height(s, l))
        })
        .virtual_row_heights_version(version)
        .virtual_rows(
            feed.lines.len(),
            76.0,
            |s: &App, i| {
                Cow::Owned(match view::feed(s).lines.get(i) {
                    Some(Line::Group(g)) => format!("hub-group-{g:?}"),
                    Some(&Line::Item(at)) => {
                        s.hub.items.get(at).map_or(format!("hub-gone-{i}"), |it| {
                            format!("hub-row-{}", hash(&it.id))
                        })
                    }
                    None => format!("hub-gone-{i}"),
                })
            },
            move |s: &App, i| match view::feed(s).lines.get(i) {
                Some(&Line::Group(g)) => group(g, &metrics(s)),
                Some(&Line::Item(at)) => match s.hub.items.get(at) {
                    Some(item) => item_row(s, at, item, &kit),
                    None => el().h(22.0),
                },
                None => el().h(22.0),
            },
        );
    col()
        .key("hub-list")
        .role("list")
        .label(tr("Mod activity"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(rows)
        .scroll_bar(k)
}

fn group(g: Group, m: &Metrics) -> El {
    row()
        .w_full()
        .h(m.group)
        .px(12.0)
        .items_end()
        .pb(6.0)
        .child(atlas::label(view::group_title(g)))
}

/// The Workshop suggestions: a whole row each, with its cover, that opens the item in the
/// Workshop; the module's placement; and what the suggestions are fed from.
fn discover_panel(s: &App, k: &Kit) -> El {
    let w = &s.workshop;
    let first = s.settings.prefs.hub_workshop_first;
    let head = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(atlas::heading(
            "hub-discover-title",
            tr("Workshop suggestions"),
        ))
        .child(el().grow(1.0))
        .child(
            atlas::button(
                "hub-discover-move",
                if first {
                    tr("Move right")
                } else {
                    tr("Move left")
                },
                atlas::Kind::Quiet,
                None,
            )
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::HubWorkshop {
                        visible: true,
                        first: !first,
                    },
                )
            }),
        )
        .child(
            atlas::button(
                "hub-discover-hide",
                tr("Hide"),
                atlas::Kind::Quiet,
                Some(&lucide::EYE_OFF),
            )
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::HubWorkshop {
                        visible: false,
                        first,
                    },
                )
            }),
        );
    // Its own scroll, as tall as the column it sits in: the bounds are the viewport's.
    let mut panel = col()
        .key("hub-discover")
        .role("region")
        .label(tr("Workshop suggestions"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .gap(12.0)
        .scroll(ScrollSpec::default());
    panel = panel.child(head).child(
        atlas::meta(tr(if w.weekly {
            "Popular this week"
        } else {
            "Recently published"
        }))
        .key("hub-discover-caption"),
    );
    panel = panel.child(
        atlas::button(
            "hub-browse",
            tr("Browse Workshop"),
            atlas::Kind::Secondary,
            None,
        )
        .on_press(|s: &mut App| {
            act(
                s,
                Action::Screen {
                    screen: Screen::Workshop,
                },
            )
        }),
    );
    if w.discoveries.is_empty() {
        panel = panel.child(if w.discovering {
            atlas::loading("hub-discover-loading", tr("Loading mods…"))
        } else if w.discovery_failed {
            atlas::failure(
                "hub-discover-failure",
                tr("Workshop unavailable. Reopen Hub to retry."),
                "",
                None,
            )
        } else if w.source().is_none() {
            atlas::empty(
                "hub-discover-empty",
                &lucide::PACKAGE,
                tr("Set up a Workshop source to see mods here."),
                "",
                Some(
                    atlas::button(
                        "hub-discover-settings",
                        tr("Settings"),
                        atlas::Kind::Secondary,
                        None,
                    )
                    .on_press(|s: &mut App| open_workshop_settings(s)),
                ),
            )
        } else {
            atlas::empty(
                "hub-discover-empty",
                &lucide::SEARCH,
                tr("No results"),
                "",
                None,
            )
        });
    }
    for (i, item) in w.discoveries.iter().take(8).enumerate() {
        let id = item.id.clone();
        let about = [
            item.author.clone().unwrap_or_default(),
            item.versions.join(", "),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        panel = panel.child(
            atlas::item(
                &format!("hub-discovery-{i}"),
                tr!("Open {} in Workshop", item.title),
                false,
            )
            .child(super::cards::marked(
                discovery_picture(s, &item.id, i, k),
                &format!("hub-discovery-{i}-here"),
                super::cards::here(s, &item.id),
                22.0,
                4.0,
            ))
            .child(atlas::item_text(item.title.clone(), about))
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::Screen {
                        screen: Screen::Workshop,
                    },
                );
                act(
                    s,
                    Action::WorkshopSelect {
                        id: Some(id.clone()),
                    },
                );
            }),
        );
    }
    panel
}

/// A discovery's cover when the Workshop already holds it (decoded off this thread through the
/// bounded image cache), else a placeholder of the same size: a faint picture glyph while one
/// may still come, a crossed-out one when there is none or the Workshop can't be reached. The
/// panel never waits on the network to lay out.
fn discovery_picture(s: &App, id: &str, at: usize, k: &Kit) -> El {
    use crate::workshop::Picture;
    let frame = el()
        .key(format!("hub-discovery-{at}-picture"))
        .size(COVER.0, COVER.1)
        .radius(4.0)
        .center();
    let pixels = match s.workshop.picture(id) {
        Some(Picture::Painted(px)) => Some(px.clone()),
        Some(Picture::File(path)) => s.images.get(path, crate::images::THUMB),
        None => None,
    };
    if let Some(pixels) = pixels {
        return frame
            .clip_rounded(4.0)
            .border(1.0, k.c.border_weak)
            .fill(surfaces().ctl)
            .pixels_fit(&pixels, rune::SurfaceFit::Fill)
            .role("img")
            .label(tr("Workshop preview"));
    }
    let none = s.workshop.picture_missing(id) || s.workshop.discovery_failed;
    frame
        .fill(surfaces().ctl)
        .border(1.0, k.c.border_weak)
        .role("img")
        .label(tr(if none {
            "No preview"
        } else {
            "Loading the preview"
        }))
        .child(
            icon(
                if none {
                    &lucide::IMAGE_OFF
                } else {
                    &lucide::IMAGE
                },
                14.0,
            )
            .color(k.c.icon_faint),
        )
}

fn item_row(s: &App, at: usize, item: &Item, k: &Kit) -> El {
    let feed = view::feed(s);
    let m = metrics(s);
    let key = hash(&item.id);
    let unread = s.hub.is_unread(item);
    let mod_named = item
        .mod_key
        .as_deref()
        .and_then(|key| feed.names.get(key).map(|n| (n.uid, n.name.clone())));
    let who = match (&mod_named, &item.mod_key) {
        (Some((_, name)), _) => name.clone(),
        (None, Some(key)) => key.clone(),
        (None, None) => source_label(item.source).to_owned(),
    };
    // The mod's preview as a small picture, through the same bounded cache as the lists (it
    // loads off this thread and shows once read). Without one, or while it loads, the mod's
    // category glyph in its hue; news that isn't about a mod gets the hub's own.
    let glyph = el()
        .key(format!("hub-row-{key}-icon"))
        .size(THUMB.0, THUMB.1)
        .radius(4.0)
        .center();
    let installed = mod_named.as_ref().and_then(|(uid, _)| s.mods.get(*uid));
    let picture = mod_named
        .as_ref()
        .and_then(|(uid, _)| s.preview_of(*uid))
        .and_then(|p| s.images.get(&p, crate::images::THUMB));
    let glyph = match (picture, installed) {
        (Some(pixels), _) => glyph
            .clip_rounded(4.0)
            .border(1.0, k.c.border_weak)
            .fill(surfaces().ctl)
            .pixels_fit(&pixels, rune::SurfaceFit::Fill),
        (None, Some(m)) => {
            let c = super::panels::hue(m.category);
            glyph
                .fill(c.alpha(0.15))
                .border(1.0, c.alpha(0.32))
                .child(icon(super::icons::category(m.category), 14.0).color(c))
        }
        (None, None) => glyph
            .fill(surfaces().ctl)
            .child(icon(&lucide::NEWSPAPER, 14.0).color(k.c.icon_faint)),
    };
    let name = match &mod_named {
        Some((uid, _)) => {
            let uid = *uid;
            text(who.clone())
                .font(k.ty.ui_medium)
                .color(k.c.text_strong)
                .truncate()
                .shrink()
                .max_w(220.0)
                .min_w(0.0)
                .key(format!("hub-row-{key}-mod"))
                .role("button")
                .label(who.clone())
                .focusable(true)
                .help(tr("Show this mod's details"))
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::Select {
                            name: format!("#{uid}"),
                        },
                    );
                    act(
                        s,
                        Action::Screen {
                            screen: crate::layout::Screen::Mods,
                        },
                    );
                })
        }
        None => text(who.clone())
            .font(k.ty.ui_medium)
            .color(k.c.text_strong)
            .truncate()
            .shrink()
            .max_w(220.0)
            .min_w(0.0),
    };
    let when = text(crate::launches::relative_week(
        item.time,
        crate::launches::now(),
    ))
    .key(format!("hub-row-{key}-when"))
    .font(k.ty.text_small)
    .color(k.c.text_muted)
    .help(crate::launches::moment(item.time));
    let id = item.id.clone();
    let link = item.link.is_some() || item.acts.iter().any(|a| matches!(a, Act::Open(_)));
    // Git rows name ShowDetails but not ShowInList; both mean the mod's row in the list.
    let show = (item.acts.contains(&Act::ShowInList) || item.acts.contains(&Act::ShowDetails))
        && mod_named.is_some();
    let mut actions = row().gap(4.0).center_y();
    let state = crate::hub::state(s, item);
    let update = state == State::Pending && item.acts.contains(&Act::Update);
    if update {
        let id = id.clone();
        let sent =
            steam::identity(item).is_some_and(|(wid, _)| s.mod_updates.remote.asked.contains(wid));
        actions = actions.child(
            Button::new(if sent {
                tr("Sent to Steam")
            } else {
                tr("Update")
            })
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .disabled(sent)
            .on_press(move |s: &mut App| act(s, Action::HubUpdate { id: id.clone() }))
            .build(k)
            .key(format!("hub-row-{key}-update")),
        );
    } else if item.source == Source::Steam && state == State::Installed {
        actions = actions.child(
            text(tr("Installed"))
                .font(k.ty.text_small)
                .color(k.c.text_muted)
                .key(format!("hub-row-{key}-installed")),
        );
    }
    if link {
        let id = id.clone();
        actions = actions.child(
            Button::new(tr("Open link"))
                .icon(&lucide::EXTERNAL)
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| act(s, Action::HubOpen { id: id.clone() }))
                .build(k)
                .key(format!("hub-row-{key}-open")),
        );
    }
    if let (true, Some((uid, _))) = (show, &mod_named) {
        let uid = *uid;
        actions = actions.child(
            Button::new(tr("Show in list"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::Screen {
                            screen: crate::layout::Screen::Mods,
                        },
                    );
                    act(
                        s,
                        Action::Select {
                            name: format!("#{uid}"),
                        },
                    );
                })
                .build(k)
                .key(format!("hub-row-{key}-show")),
        );
    }
    {
        let said = tr!("More actions for {}", who);
        let hash = hash_of(&item.id);
        actions = actions.child(
            IconButton::new(&lucide::ELLIPSIS)
                .variant(IconButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .label(said.clone())
                .help(said)
                .build(k)
                .key(format!("hub-row-{key}-menu"))
                .on_press_tx(move |s: &mut App, tx: &mut rune::Tx| {
                    s.mod_menu.wanted = Some(crate::mod_menu::Wanted::HubItem(hash));
                    super::open_pending(s, tx);
                }),
        );
    }
    let dot = el()
        .key(format!("hub-row-{key}-dot"))
        .size(8.0, 8.0)
        .radius(4.0)
        .fill(if unread {
            k.c.bg_accent
        } else {
            rune::Color {
                a: 0.0,
                ..k.c.bg_accent
            }
        });
    let top = row()
        .w_full()
        .h(m.line)
        .gap(8.0)
        .center_y()
        .child(name)
        .child(badge(item.source, format!("hub-row-{key}-source"), k))
        .child(when)
        .child(el().grow(1.0))
        .child(actions);
    let title = text(item.title())
        .key(format!("hub-row-{key}-title"))
        .font(if unread { k.ty.ui_medium } else { k.ty.ui })
        .color(if unread {
            k.c.text_strong
        } else {
            k.c.text_base
        })
        .h(m.title)
        .truncate();
    let note = item.body();
    let full = item.full_body();
    let open = s.hub.view.open.contains(&item.id);
    let mut lines = col().grow(1.0).min_w(0.0).gap(0.0).child(top).child(title);
    if !note.is_empty() {
        // An open note selects and has its links pressable; a closed one is a preview of the row.
        let base = if open {
            super::links::linked(full.clone(), Vec::new(), Vec::new(), k)
        } else {
            text(note.clone())
        };
        let body = base
            .key(format!("hub-row-{key}-body"))
            .font(k.ty.text_small)
            .color(k.c.text_muted)
            .w_full()
            .max_w(BODY_MAX)
            .wrap();
        lines = lines.child(if open {
            body
        } else {
            body.max_lines(CLOSED_LINES)
        });
        if full != note || long(&note, &m) {
            let id = id.clone();
            lines = lines.child(
                row().h(m.more).items_end().child(
                    Button::new(if open {
                        tr("Show less")
                    } else {
                        tr("Show more")
                    })
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::HubMore {
                                id: id.clone(),
                                open: !open,
                            },
                        )
                    })
                    .build(k)
                    .key(format!("hub-row-{key}-more")),
                ),
            );
        }
    }
    let toggles = !note.is_empty() && (full != note || long(&note, &m));
    let target = mod_named.as_ref().map(|(uid, _)| *uid).filter(|_| show);
    let row_id = item.id.clone();
    let pressable = target.is_some() || link || toggles;
    let mut shell = row();
    if pressable {
        shell = shell
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .press_fill(atlas::t().pressed)
            .focus_ring(2.0, -2.0, atlas::t().focus)
            .on_press(move |s: &mut App| match target {
                Some(uid) => {
                    act(
                        s,
                        Action::Screen {
                            screen: crate::layout::Screen::Mods,
                        },
                    );
                    act(
                        s,
                        Action::Select {
                            name: format!("#{uid}"),
                        },
                    );
                }
                None if link => act(s, Action::HubOpen { id: row_id.clone() }),
                None => act(
                    s,
                    Action::HubMore {
                        id: row_id.clone(),
                        open: !open,
                    },
                ),
            });
    }
    shell
        .key(format!("hub-row-{key}"))
        .role("listitem")
        .label(format!("{who}: {}", item.title()))
        .w_full()
        .h(row_height(s, Line::Item(at)))
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .px(12.0)
        .py(PAD)
        .gap(10.0)
        .items_start()
        .hover(k.c.hover)
        .child(el().h(m.line).center_y().child(dot))
        .child(el().h(THUMB.1.max(m.line)).center_y().child(glyph))
        .child(lines)
}

#[cfg(test)]
mod tests {
    use super::summary_parts;
    use crate::hub::Counts;

    fn counts(items: usize, mods: usize, pending: usize) -> Counts {
        Counts {
            items,
            unread: 0,
            pending,
            mods,
        }
    }

    #[test]
    fn the_summary_says_exact_counts_and_never_rounds() {
        assert_eq!(summary_parts(&counts(0, 0, 0), 0), vec!["0 unread"]);
        assert_eq!(
            summary_parts(&counts(1, 1, 1), 1),
            vec!["1 change from 1 mod", "1 unread", "1 update waiting"]
        );
        assert_eq!(
            summary_parts(&counts(3, 0, 0), 2),
            vec!["3 changes", "2 unread"]
        );
        assert_eq!(
            summary_parts(&counts(5, 1, 0), 0),
            vec!["5 changes from 1 mod", "0 unread"]
        );
        assert_eq!(
            summary_parts(&counts(1234, 107, 12), 999),
            vec![
                "1234 changes from 107 mods",
                "999 unread",
                "12 updates waiting"
            ]
        );
    }
}
