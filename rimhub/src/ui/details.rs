//! The Details panel: the selected mod's preview, what it is, what it needs, what it says about
//! itself, and buttons to add or remove it, open its folder or its Workshop page.

use rimstack_core::base::markup::{self, Block, Kind};
use rimstack_core::base::sizes;
use rimstack_core::mods::list::Mod;
use rune::{El, ScrollSpec, Span, SurfaceFit, Tx, col, el, rich, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    ScrollBar,
};

use super::panels::{field, hue, or_dash};
use super::{act, icons, open_pending};
use crate::app::{Action, App};
use crate::images::HERO;
use crate::info::{Info, Need, date};
use crate::model::Side;

/// Blocks of a description shown at most: past it a description is a manual, not a summary.
const MOST_BLOCKS: usize = 160;

pub fn details(s: &App, k: &Kit) -> El {
    let Some((uid, m)) = s.selected.and_then(|u| s.mods.get(u).map(|m| (u, m))) else {
        return col()
            .key("details-empty")
            .w_full()
            .center()
            .padding(24.0)
            .child(
                text("Select a mod to see it here")
                    .font(k.ty.ui)
                    .color(k.c.text_faint),
            );
    };
    let info = s.info(uid).unwrap_or_default();
    let place = match s.mods.place(uid) {
        Some((Side::Active, at)) => {
            format!("Loads {} of {}", at + 1, s.mods.list(Side::Active).len())
        }
        _ => "Not in the load order".into(),
    };
    let lists = [
        ("Loads after", &info.load_after),
        ("Loads before", &info.load_before),
        ("Clashes with", &info.incompatible),
    ];
    col()
        .key("details")
        .w_full()
        .padding(16.0)
        .gap(14.0)
        .scroll(ScrollSpec::default())
        .child(hero(s, m, &info, k))
        .child(
            col()
                .gap(4.0)
                .child(
                    text(m.name.clone())
                        .key("details-name")
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong)
                        .wrap(),
                )
                .child(
                    text(format!("by {}", or_dash(&m.author)))
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
        .child(badges(m, &info, k))
        .child(buttons(s, uid, m, &info, k))
        .child(el().w_full().h(1.0).fill(k.c.border_weak))
        .child(field("Place", place, k))
        .child(field("Version", or_dash(&m.version), k))
        .child(field("Package ID", or_dash(&m.id), k))
        .children((!m.tags.is_empty()).then(|| field("Tags", m.tags.join(", "), k)))
        .children(
            lists
                .into_iter()
                .filter(|(_, l)| !l.is_empty())
                .map(|(label, names)| field(label, names.join(", "), k)),
        )
        .children((!info.requires.is_empty()).then(|| requirements(&info.requires, k)))
        .children((!info.description.trim().is_empty()).then(|| description(&info.description, k)))
        .scroll_bar(k)
}

/// The preview fitted whole; without one, a banner in the category's colour with the initials.
fn hero(s: &App, m: &Mod, info: &Info, k: &Kit) -> El {
    let tint = hue(m.category);
    let pixels = info.preview.as_deref().and_then(|p| s.images.get(p, HERO));
    let frame = el()
        .key("details-hero")
        .role("img")
        .label(format!("{} preview", m.name))
        .w_full()
        .radius(8.0)
        .clip_rounded(8.0);
    match pixels {
        Some(p) => frame
            .h(200.0)
            .fill(k.c.layer_02)
            .pixels_fit(&p, SurfaceFit::Fit),
        None => frame
            .h(96.0)
            .fill(tint.alpha(0.14))
            .border(1.0, tint.alpha(0.3))
            .center()
            .child({
                let letters = initials(&m.name);
                let big = vec![Span::new(0, letters.len()).size(30.0).bold()];
                rich(letters, big).font(k.ty.body_medium).color(tint)
            }),
    }
}

/// Up to two letters from the first words of `name`, for a picture that isn't there. A name
/// with no letters (a bare Workshop id) shows its first character, so no tile is left blank.
pub fn initials(name: &str) -> String {
    let letters: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .filter(|c| !c.is_ascii_digit())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if letters.is_empty() {
        name.chars()
            .find(|c| !c.is_whitespace())
            .into_iter()
            .collect()
    } else {
        letters
    }
}

fn badges(m: &Mod, info: &Info, k: &Kit) -> El {
    let mut badges = row()
        .key("details-badges")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .child(
            row()
                .gap(6.0)
                .center_y()
                .pr(4.0)
                .child(el().size(10.0, 10.0).radius(3.0).fill(hue(m.category)))
                .child(
                    text(m.category.label())
                        .font(k.ty.small_medium)
                        .color(k.c.text_base),
                ),
        );
    if !info.source.is_empty() {
        badges = badges.child(Badge::new(info.source).build(k));
    }
    for (on, label) in [(m.git, "Git"), (m.code, "Has code")] {
        if on {
            badges = badges.child(Badge::new(label).build(k));
        }
    }
    for v in &info.versions {
        let current = *v == m.latest_game;
        badges = badges.child(
            Badge::new(v.clone())
                .variant(if current {
                    BadgeVariant::Accent
                } else {
                    BadgeVariant::Subtle
                })
                .build(k),
        );
    }
    if let Some(bytes) = info.size {
        badges = badges.child(
            Badge::new(sizes::of_bytes(bytes).to_string())
                .variant(BadgeVariant::Subtle)
                .build(k),
        );
    }
    if let Some(at) = info.updated {
        badges = badges.child(
            Badge::new(format!("Updated {}", date(at)))
                .variant(BadgeVariant::Subtle)
                .build(k),
        );
    }
    badges
}

fn buttons(s: &App, uid: u32, m: &Mod, info: &Info, k: &Kit) -> El {
    let side = s.mods.place(uid).map(|(side, _)| side);
    let name = m.name.clone();
    let mut actions = row().key("details-actions").w_full().gap(8.0).flex_wrap();
    actions = actions.child(
        Button::new(if side == Some(Side::Active) {
            "Remove from load order"
        } else {
            "Add to load order"
        })
        .variant(if side == Some(Side::Active) {
            ButtonVariant::Neutral
        } else {
            ButtonVariant::Submit
        })
        .control_size(ControlSize::Small)
        .on_press({
            let name = name.clone();
            move |s: &mut App| act(s, Action::Toggle { name: name.clone() })
        })
        .build(k)
        .key("details-toggle"),
    );
    if side == Some(Side::Active) {
        for (glyph, by, label) in [
            (&icons::ARROW_UP, -1, "Load earlier"),
            (&icons::ARROW_DOWN, 1, "Load later"),
        ] {
            let name = name.clone();
            actions = actions.child(
                IconButton::new(glyph)
                    .variant(IconButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .label(label)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::Nudge {
                                name: name.clone(),
                                by,
                            },
                        )
                    })
                    .build(k)
                    .key(format!("details-{}", if by < 0 { "up" } else { "down" })),
            );
        }
    }
    // Opened through the frame's `Tx`, which a headless run records and never launches.
    let folder = Button::new("Open folder")
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(info.folder.is_none())
        .on_press_tx({
            let name = format!("#{uid}");
            move |s: &mut App, tx: &mut Tx| {
                act(s, Action::OpenFolder { name: name.clone() });
                open_pending(s, tx);
            }
        })
        .build(k)
        .key("details-folder");
    actions = actions.child(if info.folder.is_none() {
        folder.help("Made-up mods have no folder")
    } else {
        folder
    });
    if info.workshop.is_some() {
        actions = actions.child(
            Button::new("Workshop page")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    act(
                        s,
                        Action::OpenWorkshop {
                            name: format!("#{uid}"),
                        },
                    );
                    open_pending(s, tx);
                })
                .build(k)
                .key("details-workshop"),
        );
    }
    actions
}

/// What the mod needs: each one there selects it; one not installed is marked.
fn requirements(needs: &[Need], k: &Kit) -> El {
    let rows = needs.iter().enumerate().map(|(i, need)| {
        let (tone, note) = match (need.uid, need.side) {
            (None, _) => (k.c.danger.fg, "not installed"),
            (Some(_), Some(Side::Active)) => (k.c.success.fg, "active"),
            (Some(_), _) => (k.c.warning.fg, "not active"),
        };
        let line = row()
            .key(format!("details-need-{i}"))
            .w_full()
            .px(6.0)
            .py(4.0)
            .gap(8.0)
            .radius(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(tone))
            .child(
                text(need.name.clone())
                    .font(k.ty.ui)
                    .color(if need.uid.is_some() {
                        k.c.text_base
                    } else {
                        k.c.text_muted
                    })
                    .shrink()
                    .truncate(),
            )
            .child(el().grow(1.0))
            .child(text(note).font(k.ty.small).color(tone));
        match need.uid {
            Some(uid) => line
                .role("button")
                .label(format!("Select {} ({note})", need.name))
                .hover(k.c.hover)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::Select {
                            name: format!("#{uid}"),
                        },
                    )
                }),
            None => line
                .role("listitem")
                .label(format!("{} ({note})", need.name)),
        }
    });
    col()
        .key("details-needs")
        .w_full()
        .gap(2.0)
        .child(heading("Needs", k))
        .children(rows)
}

fn heading(label: &str, k: &Kit) -> El {
    text(label.to_uppercase())
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
        .pb(4.0)
}

/// The description as its blocks: titles, paragraphs, lists, quotes and code, bold and slanted
/// runs kept, the game's colour tags and pictures left out.
fn description(source: &str, k: &Kit) -> El {
    let blocks = markup::blocks(source);
    col()
        .key("details-description")
        .w_full()
        .gap(8.0)
        .child(el().w_full().h(1.0).fill(k.c.border_weak))
        .child(heading("About", k))
        .children(blocks.iter().take(MOST_BLOCKS).map(|b| block(b, k)))
}

fn block(b: &Block, k: &Kit) -> El {
    match b.kind {
        Kind::Rule => el().w_full().h(1.0).fill(k.c.border_weak),
        Kind::Heading(1) => runs(b, k).font(k.ty.body_medium).color(k.c.text_strong),
        Kind::Heading(_) => runs(b, k).font(k.ty.ui_medium).color(k.c.text_strong),
        Kind::Item { depth, number } => row()
            .w_full()
            .pl(depth.saturating_sub(1) as f32 * 14.0)
            .gap(8.0)
            .child(
                text(number.map_or("•".into(), |n| format!("{n}.")))
                    .font(k.ty.ui)
                    .color(k.c.text_faint),
            )
            .child(runs(b, k).shrink()),
        Kind::Quote => col()
            .w_full()
            .pl(12.0)
            .border_sides([0.0, 0.0, 0.0, 3.0], k.c.border_base)
            .child(runs(b, k).color(k.c.text_muted)),
        Kind::Code => col()
            .w_full()
            .padding(8.0)
            .radius(6.0)
            .fill(k.c.layer_02)
            .child(runs(b, k).font(k.ty.mono)),
        Kind::Paragraph => runs(b, k),
    }
}

fn runs(b: &Block, k: &Kit) -> El {
    let mut content = String::new();
    let mut spans = Vec::new();
    for run in &b.runs {
        let start = content.len();
        content += &run.text;
        if start == content.len() || !(run.bold || run.italic || run.link.is_some()) {
            continue;
        }
        let mut span = Span::new(start, content.len());
        if run.bold {
            span = span.bold();
        }
        if run.italic {
            span = span.italic();
        }
        if run.link.is_some() {
            span = span.color(k.c.text_accent);
        }
        spans.push(span);
    }
    rich(content, spans)
        .font(k.ty.ui)
        .color(k.c.text_base)
        .w_full()
}

#[cfg(test)]
mod tests {
    #[test]
    fn initials_skip_numbers_and_marks() {
        assert_eq!(super::initials("Vanilla Furniture 12"), "VF");
        assert_eq!(super::initials("[CF] tools"), "CT");
        assert_eq!(super::initials("2274680538"), "2");
        assert_eq!(super::initials(""), "");
    }
}
