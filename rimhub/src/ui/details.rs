//! The inspector's Details view: the selected mod's preview (when it has one), what it is, and
//! buttons to add or remove it, open its folder or its Workshop page; then About (what it says
//! about itself), Load order (where it loads, what it needs) and Files tabs, as RimStack has.

use rimstack_core::base::markup::{self, Block, Kind};
use rimstack_core::base::sizes;
use rimstack_core::mods::list::Mod;
use rune::{El, ScrollSpec, Span, SurfaceFit, Tx, col, el, icon, rich, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    ScrollBar,
};

use super::panels::{field, hue, or_dash};
use super::{act, icons, lucide, open_pending, surfaces};
use crate::app::{Action, App};
use crate::images::HERO;
use crate::info::{Info, Need, date};
use crate::model::Side;
use crate::workbench::DetailsTab;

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
                    .color(k.c.text_muted),
            );
    };
    let info = s.info(uid).unwrap_or_default();
    let tab = s.details_tab;
    let sf = surfaces();
    let tabs = DetailsTab::ALL.into_iter().fold(
        row()
            .key("details-tabs")
            .role("tablist")
            .label("Details")
            .w_full()
            .padding(2.0)
            .gap(2.0)
            .radius(6.0)
            .fill(sf.seg)
            .border(1.0, k.c.border_weak)
            .center_y(),
        |r, t| {
            let on = t == tab;
            let mut item = row()
                .key(format!("details-tab-{}", t.key()))
                .role("tab")
                .label(t.label())
                .a11y_selected(on)
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(8.0)
                .center()
                .radius(5.0)
                .child(
                    text(t.label())
                        .font(if on { k.ty.small_medium } else { k.ty.small })
                        .color(if on { k.c.text_strong } else { k.c.text_muted })
                        .truncate(),
                )
                .on_press(move |s: &mut App| act(s, Action::DetailsTab { tab: t }));
            item = if on {
                item.fill(sf.ctl_hi).border(1.0, k.c.border_base)
            } else {
                item.hover(k.c.hover)
            };
            r.child(item)
        },
    );
    let body = match tab {
        DetailsTab::About => about(m, &info, k),
        DetailsTab::Order => order(s, uid, &info, k),
        DetailsTab::Files => files(m, &info, k),
    };
    col()
        .key("details")
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .children(hero(s, m, &info))
        .child(identity(s, m, &info, k))
        .child(badges(m, &info, k))
        .child(buttons(s, uid, m, &info, k))
        .child(tabs)
        .child(body)
        .scroll_bar(k)
}

/// The preview fitted whole, when the mod has one. Without one there's no stand-in picture:
/// the category glyph beside the name says what kind of mod it is.
fn hero(s: &App, m: &Mod, info: &Info) -> Option<El> {
    let pixels = info
        .preview
        .as_deref()
        .and_then(|p| s.images.get(p, HERO))?;
    Some(
        el().key("details-hero")
            .role("img")
            .label(format!("{} preview", m.name))
            .w_full()
            .h(190.0)
            .radius(6.0)
            .clip_rounded(6.0)
            .pixels_fit(&pixels, SurfaceFit::Fit),
    )
}

fn identity(s: &App, m: &Mod, info: &Info, k: &Kit) -> El {
    let has_picture = info
        .preview
        .as_deref()
        .and_then(|p| s.images.get(p, HERO))
        .is_some();
    row()
        .key("details-identity")
        .w_full()
        .gap(10.0)
        .center_y()
        .children((!has_picture).then(|| {
            let c = hue(m.category);
            el().key("details-glyph")
                .size(38.0, 38.0)
                .radius(8.0)
                .fill(surfaces().ctl)
                .border(1.0, c.alpha(0.32))
                .child(
                    el().w_full()
                        .h_full()
                        .radius(8.0)
                        .fill(c.alpha(0.15))
                        .center()
                        .child(icon(icons::category(m.category), 18.0).color(c)),
                )
        }))
        .child(
            col()
                .gap(2.0)
                .shrink()
                .min_w(0.0)
                .child(
                    text(m.name.clone())
                        .key("details-name")
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong)
                        .wrap(),
                )
                .child(
                    text(or_dash(&m.author))
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
}

/// What the mod says about itself.
fn about(m: &Mod, info: &Info, k: &Kit) -> El {
    let blocks = markup::blocks(&info.description);
    col()
        .key("details-about")
        .w_full()
        .gap(8.0)
        .children((!m.tags.is_empty()).then(|| field("Tags", m.tags.join(", "), k)))
        .children(blocks.is_empty().then(|| {
            text("This mod doesn't describe itself.")
                .font(k.ty.ui)
                .color(k.c.text_muted)
        }))
        .children(blocks.iter().take(MOST_BLOCKS).map(|b| block(b, k)))
}

/// Where it loads and what it needs, loads around and clashes with.
fn order(s: &App, uid: u32, info: &Info, k: &Kit) -> El {
    let place = match s.mods.place(uid) {
        Some((Side::Active, at)) => {
            format!("{} of {}", at + 1, s.mods.list(Side::Active).len())
        }
        _ => "Not in the load order".into(),
    };
    let lists = [
        ("Loads after", &info.load_after),
        ("Loads before", &info.load_before),
        ("Clashes with", &info.incompatible),
    ];
    col()
        .key("details-order")
        .w_full()
        .gap(10.0)
        .child(field("Position", place, k))
        .children((!info.requires.is_empty()).then(|| requirements(&info.requires, k)))
        .children(
            lists
                .into_iter()
                .filter(|(_, l)| !l.is_empty())
                .map(|(label, names)| field(label, names.join(", "), k)),
        )
}

/// Where it is on disk and what it is.
fn files(m: &Mod, info: &Info, k: &Kit) -> El {
    col()
        .key("details-files")
        .w_full()
        .gap(10.0)
        .child(field("Package ID", or_dash(&m.id), k))
        .child(field("Version", or_dash(&m.version), k))
        .child(field(
            "Folder",
            info.folder
                .as_ref()
                .map_or("—".into(), |p| p.display().to_string()),
            k,
        ))
        .children(
            info.size
                .map(|b| field("Size", sizes::of_bytes(b).to_string(), k)),
        )
        .children(info.updated.map(|at| field("Updated", date(at), k)))
        .children((!info.source.is_empty()).then(|| field("From", info.source.to_owned(), k)))
}

fn badges(m: &Mod, info: &Info, k: &Kit) -> El {
    let mut badges = row()
        .key("details-badges")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .child(Badge::new(m.category.label()).build(k));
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
        if current && crate::model::is_outdated(&m.latest_game) {
            badges = badges.child(
                el().px(7.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(k.c.warning.fg.alpha(0.15))
                    .border(1.0, k.c.warning.fg.alpha(0.32))
                    .child(
                        text(v.clone())
                            .font(k.ty.text_xsmall_medium)
                            .color(k.c.warning.fg),
                    ),
            );
        } else {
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
    }
    badges
}

fn buttons(s: &App, uid: u32, m: &Mod, info: &Info, k: &Kit) -> El {
    let side = s.mods.place(uid).map(|(side, _)| side);
    let name = m.name.clone();
    let mut actions = row().key("details-actions").w_full().gap(8.0).flex_wrap();
    // Play stays the window's one filled Submit button; Activate uses a subtle accent border.
    let toggle = if side == Some(Side::Active) {
        Button::new("Deactivate")
            .icon(&lucide::MINUS)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press({
                let name = name.clone();
                move |s: &mut App| act(s, Action::Toggle { name: name.clone() })
            })
            .build(k)
            .key("details-toggle")
    } else {
        row()
            .key("details-toggle")
            .role("button")
            .label("Activate")
            .focusable(true)
            .h(26.0)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(6.0)
            .fill(k.c.bg_accent.alpha(0.18))
            .border(1.0, k.c.bg_accent.alpha(0.55))
            .hover(k.c.bg_accent.alpha(0.28))
            .child(icon(&lucide::PLUS, 13.0).color(k.c.text_strong))
            .child(
                text("Activate")
                    .font(k.ty.small_medium)
                    .color(k.c.text_strong),
            )
            .on_press({
                let name = name.clone();
                move |s: &mut App| act(s, Action::Toggle { name: name.clone() })
            })
    };
    actions = actions.child(toggle);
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
        .icon(&lucide::FOLDER)
        .variant(ButtonVariant::Neutral)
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
                .icon(&lucide::EXTERNAL)
                .variant(ButtonVariant::Neutral)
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
