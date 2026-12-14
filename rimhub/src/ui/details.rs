//! The inspector's Details view: the selected mod's preview (when it has one), what it is, and
//! buttons to add or remove it, open its folder or its Workshop page; then About (what it says
//! about itself), Load order (where it loads, what it needs) and Files tabs, as RimStack has.

use crate::language::tr;
use crate::tr;
use rimstack_core::base::markup::{self, Block, Kind};
use rimstack_core::base::sizes;
use rimstack_core::mods::list::Mod;
use rune::{El, ScrollSpec, Span, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    Menu, MenuItem, ScrollBar,
};

use super::cards;
use super::panels::{field, hue, or_dash};
use super::{act, icons, lucide, menus, open_pending, surfaces};
use crate::app::{Action, App};
use crate::deps::{ModDeps, ReqStatus};
use crate::images::HERO;
use crate::info::{Info, date};
use crate::model::Side;
use crate::workbench::DetailsTab;

/// Blocks of a description shown at most: past it a description is a manual, not a summary.
const MOST_BLOCKS: usize = 160;

pub fn details(s: &App, k: &Kit) -> El {
    let Some((uid, m)) = s.selected.and_then(|u| s.mods.get(u).map(|m| (u, m))) else {
        return super::overview::body(s, k);
    };
    let info = s.info(uid).unwrap_or_default();
    let dep_snap = s.deps().of(uid).clone();
    let order_dot = if dep_snap.has_blocker() {
        Some(k.c.danger.fg)
    } else if dep_snap.has_order_warning() {
        Some(k.c.warning.fg)
    } else {
        None
    };
    let tab = s.details_tab;
    let sf = surfaces();
    let tabs = DetailsTab::ALL.into_iter().fold(
        row()
            .key("details-tabs")
            .role("tablist")
            .label(tr("Details"))
            .w_full()
            .padding(2.0)
            .gap(2.0)
            .radius(6.0)
            .fill(sf.seg)
            .border(1.0, k.c.border_weak)
            .center_y()
            .scroll_x(),
        |r, t| {
            let on = t == tab;
            let dot = (t == DetailsTab::Order).then_some(order_dot).flatten();
            let mut item = row()
                .key(format!("details-tab-{}", t.key()))
                .role("tab")
                .label(tr(t.label()))
                .a11y_selected(on)
                .focusable(true)
                // Each tab keeps its whole word; a strip too narrow for them scrolls sideways.
                .grow(1.0)
                .shrink_by(0.0)
                .h(30.0)
                .px(5.0)
                .gap(4.0)
                .center()
                .radius(5.0)
                .children(dot.map(|c| el().size(6.0, 6.0).radius(3.0).fill(c)))
                .child(
                    text(tr(t.label()))
                        .font(if on { k.ty.small_medium } else { k.ty.small })
                        .color(if on { k.c.text_strong } else { k.c.text_muted })
                        .nowrap(),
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
        DetailsTab::About => about(s, uid, m, &info, k),
        DetailsTab::Order => order(s, uid, m, &info, &dep_snap, k),
        DetailsTab::Files => files(s, uid, m, &info, k)
            .children(super::marks::files(s, uid, k))
            .children(versions(s, uid, m, k)),
        DetailsTab::Settings => super::mod_settings::tab(s, k),
    };
    col()
        .key("details")
        .w_full()
        .padding(16.0)
        .gap(8.0)
        .scroll(ScrollSpec::default())
        .children((crate::mod_updates::count(s) > 0).then(|| {
            let count = crate::mod_updates::count(s);
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .padding(8.0)
                .radius(6.0)
                .fill(k.c.info.bg)
                .child(icon(&lucide::INFO, 16.0).color(k.c.info.fg))
                .child(
                    text(crate::tr_n!(
                        count,
                        "{} mod changed since the game was last started",
                        "{} mods changed since the game was last started"
                    ))
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .font(k.ty.ui_medium)
                    .color(k.c.text_strong)
                    .wrap(),
                )
                .child(
                    Button::new(tr("Show"))
                        .variant(ButtonVariant::Neutral)
                        .on_press(|s: &mut App| act(s, Action::ChangedOpen))
                        .build(k)
                        .key("details-changed")
                        .help(tr("Changed since the game last started")),
                )
        }))
        .children(hero(s, m, &info))
        .child(identity(s, m, &info, k))
        .child(badges(
            m,
            &info,
            &s.mods.current_game(),
            version_tone(s, m, k),
            k,
        ))
        .children(super::marks::under_badges(s, uid, k))
        .children(super::community::replaced(s, uid, k))
        .child(buttons(s, uid, m, &dep_snap, k))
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
            .role("button")
            .label(tr!("{} preview: show it large", m.name))
            .focusable(true)
            .help(tr("Show its pictures large"))
            .on_press(|s: &mut App| {
                act(
                    s,
                    Action::GalleryOpen {
                        source: crate::gallery::Source::Mod,
                        index: 0,
                        name: None,
                    },
                )
            })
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
                .gap(4.0)
                .shrink()
                .min_w(0.0)
                .child(
                    text(m.name.clone())
                        .key("details-name")
                        .font(rune::TextStyle {
                            size: k.text_size(18.0),
                            line_height: k.text_size(24.0),
                            ..k.ty.body_medium
                        })
                        .color(k.c.text_strong)
                        .wrap(),
                )
                .child(
                    text(or_dash(&m.author))
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
}

/// What the mod says about itself: any warning about its game version, its description, a few
/// facts about it, and (for a Workshop mod) its latest changes.
fn about(s: &App, uid: u32, m: &Mod, info: &Info, k: &Kit) -> El {
    let blocks = markup::blocks(&info.description);
    let description = col()
        .key("details-about-text")
        // One selection across the paragraphs, as a page's text is.
        .selection_group(true)
        .w_full()
        .gap(8.0)
        .children(blocks.is_empty().then(|| {
            text(tr("This mod doesn't describe itself."))
                .font(k.ty.ui)
                .color(k.c.text_muted)
        }))
        .children(blocks.iter().take(MOST_BLOCKS).map(|b| block(b, k)));
    col()
        .key("details-about")
        .w_full()
        .gap(6.0)
        .children(cards::version_card(s, uid, m, k))
        .children(cards::players_card(s, uid, m, k))
        .child(cards::card(
            "details-description",
            tr("Description"),
            None,
            description,
            k,
        ))
        .child(cards::facts(s, uid, m, s.facts.of(uid), k))
        .children(cards::latest_card(s, uid, info, k))
}

/// Where it loads and what it needs, depends on it, loads around, and clashes with.
fn order(s: &App, uid: u32, m: &Mod, info: &Info, d: &ModDeps, k: &Kit) -> El {
    let active_place = s
        .mods
        .place(uid)
        .and_then(|(side, at)| (side == Side::Active).then_some(at));
    let place = match active_place {
        Some(at) => tr!(
            "Loads #{} of {} · {}",
            at + 1,
            s.mods.list(Side::Active).len(),
            tr(m.category.label())
        ),
        None => format!("{} · {}", tr("Not active"), tr(m.category.label())),
    };

    let verdict = if active_place.is_some() && (d.has_blocker() || d.has_order_warning()) {
        let mut parts = Vec::new();
        let blockers = d.missing_count + d.inactive_req_count + d.incompatible_active.len();
        if blockers > 0 {
            parts.push(crate::tr_n!(blockers, "{} blocker", "{} blockers"));
        }
        let orders = d.order_req_count + d.broken_rule_count;
        if orders > 0 {
            parts.push(tr!("{} order", orders));
        }
        let tone = if blockers > 0 {
            k.c.danger.fg
        } else {
            k.c.warning.fg
        };
        let bg = if blockers > 0 {
            k.c.danger.bg
        } else {
            k.c.warning.bg
        };
        let target_name = format!("#{uid}");
        Some(
            row()
                .key("details-verdict")
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(8.0)
                .radius(5.0)
                .center_y()
                .fill(bg)
                .border_sides([0.0, 0.0, 0.0, 2.0], tone)
                .child(icon(&lucide::CIRCLE_ALERT, 13.0).color(tone))
                .child(
                    text(parts.join(" · "))
                        .font(k.ty.small_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .truncate(),
                )
                .children(d.has_auto_fix().then(|| {
                    Button::new(tr("Fix all"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut App| {
                            act(
                                s,
                                Action::FixModIssues {
                                    name: target_name.clone(),
                                },
                            )
                        })
                        .build(k)
                        .key("details-fix-all")
                })),
        )
    } else if active_place.is_none()
        && (!d.inactive_pull_in.is_empty()
            || d.missing_count > 0
            || !d.incompatible_active.is_empty())
    {
        let mut notes = Vec::new();
        if d.missing_count > 0 {
            notes.push(tr!("{} not installed", d.missing_count));
        }
        if !d.inactive_pull_in.is_empty() {
            notes.push(tr!("{} inactive needed", d.inactive_pull_in.len()));
        }
        if !d.incompatible_active.is_empty() {
            notes.push(tr!("clashes with {}", d.incompatible_active.len()));
        }
        let tone = if d.missing_count > 0 || !d.incompatible_active.is_empty() {
            k.c.danger.fg
        } else {
            k.c.info.fg
        };
        let bg = if d.missing_count > 0 || !d.incompatible_active.is_empty() {
            k.c.danger.bg
        } else {
            k.c.info.bg
        };
        Some(
            row()
                .key("details-verdict")
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(8.0)
                .radius(5.0)
                .center_y()
                .fill(bg)
                .border_sides([0.0, 0.0, 0.0, 2.0], tone)
                .child(icon(&lucide::INFO, 13.0).color(tone))
                .child(
                    text(notes.join(" · "))
                        .font(k.ty.small_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .wrap(),
                ),
        )
    } else {
        None
    };

    let requires_section = if !d.requires.is_empty() {
        Some(requires_block(s, uid, d, k))
    } else if s.game.is_none() && !s.demo_deps && !info.requires.is_empty() {
        Some(legacy_requires(&info.requires, k))
    } else {
        None
    };
    let active_clashes = (!d.incompatible_active.is_empty()).then(|| clashes_block(s, d, true, k));
    let inactive_clashes =
        (!d.incompatible_inactive.is_empty()).then(|| clashes_block(s, d, false, k));
    let required_by = (!d.required_by_active.is_empty() || !d.required_by_inactive.is_empty())
        .then(|| required_by_block(s, uid, active_place, d, k));
    let rules_section = (!d.rules.is_empty()).then(|| rules_block(uid, active_place, d, k));

    col()
        .key("details-order")
        .w_full()
        .gap(12.0)
        .child(field(tr("Position"), place, k))
        .children(verdict)
        .children(requires_section)
        .children(active_clashes)
        .children(required_by)
        .children(rules_section)
        .child(super::community::your_rules(s, uid, k))
        .children(inactive_clashes)
        .children(cards::detected(s, uid, k))
}

/// Where it is on disk and what it is.
fn files(s: &App, uid: u32, m: &Mod, info: &Info, k: &Kit) -> El {
    col()
        .key("details-files")
        .w_full()
        .gap(10.0)
        .child(field(tr("Package ID"), or_dash(&m.id), k))
        .child(field(tr("Version"), or_dash(&m.version), k))
        .child(cards::folder_line(uid, info, k))
        .children(
            info.size
                .map(|b| field(tr("Size"), sizes::of_bytes(b).to_string(), k)),
        )
        .children(info.updated.map(|at| field(tr("Updated"), date(at), k)))
        .children(
            (!info.source.is_empty()).then(|| field(tr("From"), tr(info.source).to_owned(), k)),
        )
        .children(s.facts.of(uid).map(|read| {
            let (count, bytes) = read.textures;
            field(
                tr("Textures"),
                tr!(
                    "{} · {}",
                    crate::tr_n!(count, "{} file", "{} files"),
                    sizes::of_bytes(bytes)
                ),
                k,
            )
            .key("details-textures")
        }))
        .child(cards::file_sections(s, s.facts.of(uid), k))
}

fn version_button(key: String, label: &str, enabled: bool, action: Action, k: &Kit) -> El {
    Button::new(tr(label))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .disabled(!enabled)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key)
}

/// Local versions of a local mod: an explained opt-in first, then its archives with restore,
/// undo and delete. Workshop mods have none: Steam manages their files.
fn versions(s: &App, uid: u32, m: &Mod, k: &Kit) -> Option<El> {
    if !crate::versions::applies(s, uid) {
        return None;
    }
    let v = &s.versions;
    let idle = !v.busy();
    let usage = sizes::of_bytes(v.usage()).to_string();
    let retention = tr!(
        "Keeps the newest {} per mod, up to {} each, in RimHub's own folder.",
        crate::versions::KEEP,
        sizes::of_bytes(crate::versions::MAX_BYTES)
    );
    let note = |line: String| {
        text(line)
            .font(k.ty.small)
            .color(k.c.text_muted)
            .w_full()
            .wrap()
    };
    let mut c = col()
        .key("details-versions")
        .w_full()
        .gap(8.0)
        .child(heading(tr("Local versions"), k));
    if !v.opted_in {
        return Some(
            c.child(note(
                tr("Off. Archive copies of this mod so an older version can be restored as a separate copy. The current copy is never changed.").into(),
            ))
            .child(note(retention))
            .child(note(tr!("Archives use {} now.", usage)))
            .child(version_button(
                "details-versions-on".into(),
                "Turn on local versions",
                idle,
                Action::VersionsOptIn { on: true },
                k,
            )),
        );
    }
    c = c.child(version_button(
        "details-versions-save".into(),
        "Save this version",
        idle && crate::versions::can_snapshot(s, uid),
        Action::VersionSnapshot {
            name: format!("#{uid}"),
        },
        k,
    ));
    let mut any = false;
    for snap in v.of(&m.id) {
        any = true;
        let id = snap.id.clone();
        let line = tr!(
            "{} · {} · game {} · {} · {}",
            or_dash(&snap.mod_version),
            date(snap.created),
            or_dash(&snap.game_version),
            sizes::of_bytes(snap.bytes),
            crate::tr_n!(snap.files, "{} file", "{} files")
        );
        let mut buttons = row().gap(6.0).flex_wrap().child(version_button(
            format!("details-versions-restore-{id}"),
            "Restore as a copy",
            idle,
            Action::VersionRestore {
                name: format!("#{uid}"),
                id: id.clone(),
            },
            k,
        ));
        if !snap.restored.is_empty() {
            buttons = buttons.child(version_button(
                format!("details-versions-undo-{id}"),
                "Undo restore",
                idle,
                Action::VersionRestoreUndo {
                    name: format!("#{uid}"),
                    id: id.clone(),
                },
                k,
            ));
        }
        buttons = buttons.child(version_button(
            format!("details-versions-delete-{id}"),
            "Delete",
            idle && snap.restored.is_empty(),
            Action::VersionDelete {
                name: format!("#{uid}"),
                id: id.clone(),
            },
            k,
        ));
        c = c.child(
            col()
                .key(format!("details-versions-{id}"))
                .w_full()
                .gap(4.0)
                .padding(8.0)
                .radius(6.0)
                .border(1.0, k.c.border_weak)
                .child(
                    text(line)
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong)
                        .w_full()
                        .wrap(),
                )
                .child(buttons),
        );
    }
    if !any {
        c = c.child(note(tr("No local versions of this mod yet.").into()));
    }
    Some(
        c.child(note(tr!("{} Archives use {}.", retention, usage)))
            .child(version_button(
                "details-versions-off".into(),
                "Turn off",
                idle,
                Action::VersionsOptIn { on: false },
                k,
            )),
    )
}

/// The colour and hover note for the newest game version a mod lists, when it's older than the
/// game: amber unconfirmed, green when the works-on list says it works (as the rows show it).
fn version_tone(s: &App, m: &Mod, k: &Kit) -> Option<(rune::Color, String)> {
    let game = s.mods.current_game();
    if s.mods.is_advisory(m) {
        Some((
            k.c.warning.fg,
            tr!(
                "Lists RimWorld {} at most: not confirmed on {}",
                m.latest_game,
                game
            ),
        ))
    } else if s.mods.works_anyway(m) {
        Some((
            k.c.success.fg,
            tr!(
                "Lists RimWorld {} at most, but the community's works-on list says it works on {}",
                m.latest_game,
                game
            ),
        ))
    } else {
        None
    }
}

/// The header's chips. The highlighted version is always the newest game version the mod lists
/// (accent, or amber or green when that is older than the game); each says what it is on hover.
fn badges(m: &Mod, info: &Info, game: &str, tone: Option<(rune::Color, String)>, k: &Kit) -> El {
    let mut badges = row()
        .key("details-badges")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .child(Badge::new(tr(m.category.label())).build(k));
    if !info.source.is_empty() {
        badges = badges.child(Badge::new(info.source).build(k));
    }
    for (on, label) in [(m.git, "Git"), (m.code, tr("Has code"))] {
        if on {
            badges = badges.child(Badge::new(label).build(k));
        }
    }
    for v in &info.versions {
        let newest = *v == m.latest_game;
        let help = match (newest, v == game) {
            (true, _) if tone.is_some() => tone.as_ref().map(|t| t.1.clone()).unwrap_or_default(),
            (true, true) => tr!(
                "Supports {}: your game version, and the newest the mod lists",
                v
            ),
            (true, false) => tr!("Newest game version the mod lists: {}", v),
            (false, true) => tr!("Supports {}: your game version", v),
            (false, false) => tr!("Also lists RimWorld {}", v),
        };
        if let Some((tone, _)) = tone.as_ref().filter(|_| newest) {
            badges = badges.child(
                el().px(7.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(tone.alpha(0.15))
                    .border(1.0, tone.alpha(0.32))
                    .child(text(v.clone()).font(k.ty.text_xsmall_medium).color(*tone))
                    .help(help),
            );
        } else {
            badges = badges.child(
                Badge::new(v.clone())
                    .variant(if newest {
                        BadgeVariant::Accent
                    } else {
                        BadgeVariant::Subtle
                    })
                    .build(k)
                    .help(help),
            );
        }
    }
    badges
}

fn buttons(s: &App, uid: u32, m: &Mod, d: &ModDeps, k: &Kit) -> El {
    let side = s.mods.place(uid).map(|(side, _)| side);
    let name = m.name.clone();
    let pull_in = d.inactive_pull_in.len();
    let dep_count = if side == Some(Side::Active) {
        s.deps().breaking_active_dependents(&s.mods, uid).len()
    } else {
        0
    };
    // A tight gap: Deactivate, the arrows and the menu fit the narrowest panel on one line. A
    // longer label (it counts dependents) pushes the arrows and menu to the next line together.
    let mut actions = row().key("details-actions").w_full().gap(6.0).flex_wrap();
    // Play stays the window's one filled Submit button; Activate uses a subtle accent border.
    let toggle = if side == Some(Side::Active) {
        let label = if dep_count > 0 {
            crate::tr_n!(dep_count, "Deactivate ({} dep)", "Deactivate ({} deps)")
        } else {
            tr("Deactivate").into()
        };
        Button::new(label)
            .icon(&lucide::MINUS)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .on_press({
                let name = name.clone();
                move |s: &mut App| act(s, Action::Toggle { name: name.clone() })
            })
            .build(k)
            .key("details-toggle")
    } else {
        let label = if pull_in > 0 {
            tr!("Activate (+{})", pull_in)
        } else {
            tr("Activate").into()
        };
        let target_name = format!("#{uid}");
        row()
            .key("details-toggle")
            .role("button")
            .label(label.clone())
            .focusable(true)
            .h(30.0)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(6.0)
            .fill(k.c.bg_accent.alpha(0.18))
            .border(1.0, k.c.bg_accent.alpha(0.55))
            .hover(k.c.bg_accent.alpha(0.28))
            .child(icon(&lucide::PLUS, 13.0).color(k.c.text_strong))
            .child(text(label).font(k.ty.small_medium).color(k.c.text_strong))
            .on_press(move |s: &mut App| {
                if pull_in > 0 {
                    act(
                        s,
                        Action::ActivateWithRequirements {
                            name: target_name.clone(),
                        },
                    );
                } else {
                    act(
                        s,
                        Action::Toggle {
                            name: target_name.clone(),
                        },
                    );
                }
            })
    };
    actions = actions.child(toggle);
    if side != Some(Side::Active) && pull_in > 0 {
        let alone_name = format!("#{uid}");
        actions = actions.child(
            Button::new(tr("Alone"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::Activate {
                            name: alone_name.clone(),
                        },
                    )
                })
                .build(k)
                .key("details-activate-alone")
                .help(tr(
                    "Activate only this mod without its inactive requirements",
                )),
        );
    }
    let mut icons_row = row().gap(6.0);
    if side == Some(Side::Active) {
        for (glyph, by, label) in [
            (&icons::ARROW_UP, -1, tr("Load earlier")),
            (&icons::ARROW_DOWN, 1, tr("Load later")),
        ] {
            let name = name.clone();
            icons_row = icons_row.child(
                IconButton::new(glyph)
                    .variant(IconButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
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
    let more = IconButton::new(&lucide::ELLIPSIS)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Regular)
        .label(tr("More actions for this mod"))
        .help(tr("More actions for this mod"))
        .expanded(s.menu == Some(menus::DETAILS_MORE))
        .on_press(|s: &mut App| menus::toggle(s, menus::DETAILS_MORE))
        .build(k);
    actions.child(icons_row.child(menus::trigger(s, menus::DETAILS_MORE, more, k)))
}

/// The less used actions of the mod on show: its folder, its Workshop page, your note and
/// unsubscribing.
pub fn more_menu(s: &App, mut menu: Menu) -> Menu {
    let Some(uid) = s.selected else { return menu };
    if s.mods.get(uid).is_none() {
        return menu;
    };
    let info = s.info(uid).unwrap_or_default();
    let name = format!("#{uid}");
    // Opened through the frame's `Tx`, which a headless run records and never launches.
    let opening = |label: &str, key: &str, action: Action| {
        MenuItem::new(label)
            .key(key)
            .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                s.menu = None;
                act(s, action.clone());
                open_pending(s, tx);
            })
    };
    let folder = opening(
        tr("Open folder"),
        "details-folder",
        Action::OpenFolder { name: name.clone() },
    )
    .icon(&lucide::FOLDER);
    menu = menu.item(if info.folder.is_none() {
        folder.help(tr("Made-up mods have no folder"))
    } else {
        folder
    });
    if info.workshop.is_some() {
        let page = Action::OpenWorkshop { name: name.clone() };
        menu = menu
            .item(opening(tr("Workshop page"), "details-workshop", page).icon(&lucide::EXTERNAL));
    }
    let note = match s.note_of(uid).is_some() {
        true => tr("Edit your note"),
        false => tr("Write a note"),
    };
    menu = menu.item(
        opening(
            note,
            "details-note-edit",
            Action::NoteEdit { name: name.clone() },
        )
        .icon(&super::marks::PENCIL),
    );
    // Asks first (the shared confirmation), then hides the mod and queues it on Downloads.
    if crate::unsubscribe::available(s, uid) {
        let unsubscribe = Action::Unsubscribe { mods: vec![name] };
        menu = menu.separator().item(
            opening(tr("Unsubscribe"), "details-unsubscribe", unsubscribe)
                .icon(&lucide::MINUS)
                .danger(true)
                .help(tr("Unsubscribe from it in Steam; its folder goes with it")),
        );
    }
    menu
}

fn requires_block(s: &App, sel_uid: u32, d: &ModDeps, k: &Kit) -> El {
    let sel_active = s
        .mods
        .place(sel_uid)
        .is_some_and(|(side, _)| side == Side::Active);
    let sel_pos = s
        .mods
        .place(sel_uid)
        .and_then(|(side, at)| (side == Side::Active).then_some(at));
    let mut rows_col = col().gap(2.0);
    for (i, req) in d.requires.iter().enumerate() {
        let (tone, note) = match req.status {
            ReqStatus::NotInstalled => (k.c.danger.fg, tr("missing").to_string()),
            ReqStatus::Inactive => (
                if sel_active {
                    k.c.danger.fg
                } else {
                    k.c.info.fg
                },
                tr("inactive").to_string(),
            ),
            ReqStatus::OutOfOrder { at } => (k.c.warning.fg, tr!("#{} · after", at + 1)),
            ReqStatus::ActiveOk => {
                let pos = req
                    .uid
                    .and_then(|u| s.mods.place(u))
                    .map_or(0, |(_, p)| p + 1);
                (k.c.success.fg, tr!("#{} ✓", pos))
            }
        };
        // A mod that isn't installed: its Workshop name and item, when that database knows it,
        // and Find pastes the item id, which Downloads can fetch, rather than the package ID.
        let workshop = (req.status == ReqStatus::NotInstalled)
            .then(|| s.mods.workshop_name(&req.package_id))
            .flatten();
        let req_name = workshop.map_or(req.name.clone(), |w| w.name.clone());
        let fix = match (req.status, req.uid) {
            (ReqStatus::NotInstalled, _) => {
                let pkg = workshop.map_or(req.package_id.clone(), |w| w.workshop_id.clone());
                Some(
                    Button::new(tr("Find"))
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
                        .key(format!("dep-req-{i}-fix"))
                        .label(tr!("Find {}", req_name)),
                )
            }
            (ReqStatus::Inactive, Some(ru)) => {
                let has_sub = !req.transitive_needed.is_empty();
                Some(
                    Button::new(tr("Activate"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut App| {
                            if sel_active && !has_sub {
                                act(
                                    s,
                                    Action::MoveBefore {
                                        name: format!("#{ru}"),
                                        before: format!("#{sel_uid}"),
                                    },
                                );
                            } else {
                                act(
                                    s,
                                    Action::ActivateWithRequirements {
                                        name: format!("#{ru}"),
                                    },
                                );
                            }
                        })
                        .build(k)
                        .key(format!("dep-req-{i}-fix"))
                        .label(tr!("Activate {} for selection", req.name)),
                )
            }
            (ReqStatus::OutOfOrder { .. }, Some(ru)) => {
                let label = match sel_pos {
                    Some(p) => tr!("Before #{}", p + 1),
                    None => tr("Move before").into(),
                };
                Some(
                    Button::new(label)
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut App| {
                            act(
                                s,
                                Action::MoveBefore {
                                    name: format!("#{ru}"),
                                    before: format!("#{sel_uid}"),
                                },
                            )
                        })
                        .build(k)
                        .key(format!("dep-req-{i}-fix"))
                        .label(tr!("Move {} before selection", req.name)),
                )
            }
            _ => None,
        };
        let mut title = col().gap(1.0).grow(1.0).min_w(0.0).child(
            text(req_name.clone())
                .font(k.ty.ui)
                .color(if req.uid.is_some() {
                    k.c.text_base
                } else {
                    k.c.text_muted
                })
                .truncate(),
        );
        if let Some(alt) = &req.satisfied_by {
            title = title.child(
                text(tr!("satisfies {} (alt: {})", req.package_id, alt))
                    .font(k.ty.text_xsmall)
                    .color(k.c.text_faint)
                    .truncate(),
            );
        }
        if let Some(w) = workshop {
            title = title.child(
                text(tr!("Workshop {} · {}", w.workshop_id, req.package_id))
                    .key(format!("dep-req-{i}-workshop"))
                    .font(k.ty.text_xsmall)
                    .color(k.c.text_faint)
                    .truncate(),
            );
        }
        let mut line = row()
            .key(format!("dep-req-{i}"))
            .w_full()
            .px(6.0)
            .py(4.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(tone))
            .child(title)
            .child(text(note.clone()).font(k.ty.small).color(tone))
            .children(fix);
        line = match req.uid {
            Some(ru) => line
                .role("button")
                .label(tr!("Select {} ({})", req.name, note))
                .hover(k.c.hover)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::Select {
                            name: format!("#{ru}"),
                        },
                    )
                }),
            None => line.role("listitem").label(tr!("{} ({})", req_name, note)),
        };
        rows_col = rows_col.child(line);
        if !req.transitive_needed.is_empty() {
            let sub_names: Vec<String> = req
                .transitive_needed
                .iter()
                .filter_map(|&tu| s.mods.get(tu).map(|m| m.name.clone()))
                .collect();
            rows_col = rows_col.child(
                text(tr!("↳ also needs {}", sub_names.join(", ")))
                    .font(k.ty.text_xsmall)
                    .color(k.c.text_faint)
                    .pl(18.0)
                    .truncate(),
            );
        }
    }
    col()
        .key("details-needs")
        .w_full()
        .gap(2.0)
        .child(heading(&tr!("Requires ({})", d.requires.len()), k))
        .child(rows_col)
}

fn clashes_block(s: &App, d: &ModDeps, active_only: bool, k: &Kit) -> El {
    let list = if active_only {
        &d.incompatible_active
    } else {
        &d.incompatible_inactive
    };
    let rows = list.iter().enumerate().map(|(i, &cu)| {
        let cname = s
            .mods
            .get(cu)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("#{cu}"));
        let pos = s
            .mods
            .place(cu)
            .and_then(|(side, at)| (side == Side::Active).then_some(at + 1));
        let mut r = row()
            .key(format!(
                "dep-clash-{}{i}",
                if active_only { "" } else { "inact-" }
            ))
            .role("button")
            .label(tr!("Select {}", cname))
            .w_full()
            .px(6.0)
            .py(4.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .hover(k.c.hover);
        if active_only {
            r = r.child(icon(&icons::BAN, 12.0).color(k.c.danger.fg));
        }
        r = r
            .child(
                text(cname.clone())
                    .font(k.ty.ui)
                    .color(if active_only {
                        k.c.text_base
                    } else {
                        k.c.text_muted
                    })
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                text(pos.map_or(tr("inactive").into(), |p| format!("#{p}")))
                    .font(k.ty.small)
                    .color(if active_only {
                        k.c.danger.fg
                    } else {
                        k.c.text_faint
                    }),
            )
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::Select {
                        name: format!("#{cu}"),
                    },
                )
            });
        if active_only {
            r = r.child(
                Button::new(tr("Deactivate"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::Deactivate {
                                name: format!("#{cu}"),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("dep-clash-{i}-fix"))
                    .label(tr!("Deactivate incompatible mod {}", cname)),
            );
        }
        r
    });
    let title = if active_only {
        tr!("Incompatible with ({} active)", list.len())
    } else {
        tr!("Incompatible with ({} inactive)", list.len())
    };
    col()
        .w_full()
        .gap(2.0)
        .child(heading(&title, k))
        .children(rows)
}

fn required_by_block(s: &App, sel_uid: u32, sel_pos: Option<usize>, d: &ModDeps, k: &Kit) -> El {
    let active_n = d.required_by_active.len();
    let inactive_n = d.required_by_inactive.len();
    let limit = if s.deps_dependents_expanded {
        active_n
    } else {
        6
    };
    let mut c = col().w_full().gap(2.0).child(heading(
        &tr!(
            "Required by ({} active · {} inactive)",
            active_n,
            inactive_n
        ),
        k,
    ));
    for (i, &(du, bad)) in d.required_by_active.iter().take(limit).enumerate() {
        let dname = s
            .mods
            .get(du)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("#{du}"));
        let dpos = s.mods.place(du).map_or(0, |(_, p)| p + 1);
        let tone = if bad { k.c.warning.fg } else { k.c.text_muted };
        let mut r = row()
            .key(format!("dep-by-{i}"))
            .role("button")
            .label(tr!("Select dependent {}", dname))
            .w_full()
            .px(6.0)
            .py(4.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .hover(k.c.hover)
            .child(el().size(6.0, 6.0).radius(3.0).fill(if bad {
                k.c.warning.fg
            } else {
                k.c.border_base
            }))
            .child(
                text(dname.clone())
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                text(if bad {
                    tr!("#{} · before", dpos)
                } else {
                    format!("#{dpos}")
                })
                .font(k.ty.small)
                .color(tone),
            )
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::Select {
                        name: format!("#{du}"),
                    },
                )
            });
        if bad {
            let after_label = match sel_pos {
                Some(p) => tr!("After #{}", p + 1),
                None => tr("Move after").into(),
            };
            r = r.child(
                Button::new(after_label)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::MoveAfter {
                                name: format!("#{du}"),
                                after: format!("#{sel_uid}"),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("dep-by-{i}-fix"))
                    .label(tr!("Move {} after selection", dname)),
            );
        }
        c = c.child(r);
    }
    if active_n > 6 {
        let label = if s.deps_dependents_expanded {
            tr("Show fewer dependents").into()
        } else {
            tr!("Show all {} active dependents", active_n)
        };
        c = c.child(
            Button::new(label)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::DepsDependentsToggle))
                .build(k)
                .key("dep-by-more"),
        );
    }
    if inactive_n > 0 {
        c = c.child(
            text(crate::tr_n!(
                inactive_n,
                "{} inactive mod also require this",
                "{} inactive mods also require this"
            ))
            .font(k.ty.text_xsmall)
            .color(k.c.text_faint)
            .px(6.0),
        );
    }
    c
}

fn rules_block(sel_uid: u32, _sel_pos: Option<usize>, d: &ModDeps, k: &Kit) -> El {
    let req_uids: std::collections::HashSet<u32> =
        d.requires.iter().filter_map(|r| r.uid).collect();
    let explicit: Vec<_> = d
        .rules
        .iter()
        .filter(|r| !req_uids.contains(&r.other_uid))
        .collect();
    let deduped = d.rules.len().saturating_sub(explicit.len());
    let mut after_rows = Vec::new();
    let mut before_rows = Vec::new();
    for (i, r) in explicit.into_iter().enumerate() {
        let other_uid = r.other_uid;
        let fix = (r.broken && r.other_pos.is_some()).then(|| {
            let load_after = r.load_after;
            let label = match (load_after, r.other_pos) {
                (true, Some(p)) => tr!("After #{}", p + 1),
                (false, Some(p)) => tr!("Before #{}", p + 1),
                (true, None) => tr("Move after").into(),
                (false, None) => tr("Move before").into(),
            };
            Button::new(label)
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    if load_after {
                        act(
                            s,
                            Action::MoveAfter {
                                name: format!("#{sel_uid}"),
                                after: format!("#{other_uid}"),
                            },
                        );
                    } else {
                        act(
                            s,
                            Action::MoveBefore {
                                name: format!("#{sel_uid}"),
                                before: format!("#{other_uid}"),
                            },
                        );
                    }
                })
                .build(k)
                .key(format!("dep-rule-{i}-fix"))
        });
        let row_el = row()
            .key(format!("dep-rule-{i}"))
            .role("button")
            .label(tr!("Select {}", r.other_name))
            .w_full()
            .px(6.0)
            .py(4.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .hover(k.c.hover)
            .children(
                r.broken
                    .then(|| icon(&lucide::SORT, 12.0).color(k.c.warning.fg)),
            )
            .child(
                text(r.other_name.clone())
                    .font(k.ty.ui)
                    .color(if r.broken {
                        k.c.warning.fg
                    } else {
                        k.c.text_base
                    })
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                text(r.other_pos.map_or(r.provenance.into(), |p| {
                    format!("#{} · {}", p + 1, r.provenance)
                }))
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint),
            )
            .children(fix)
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::Select {
                        name: format!("#{other_uid}"),
                    },
                )
            });
        if r.load_after {
            after_rows.push(row_el);
        } else {
            before_rows.push(row_el);
        }
    }
    let mut c = col().w_full().gap(10.0);
    if !after_rows.is_empty() {
        c = c.child(
            col()
                .w_full()
                .gap(2.0)
                .child(heading(&tr!("Loads after ({})", after_rows.len()), k))
                .children((deduped > 0).then(|| {
                    text(crate::tr_n!(
                        deduped,
                        "{} requirement above also load first",
                        "{} requirements above also load first"
                    ))
                    .font(k.ty.text_xsmall)
                    .color(k.c.text_faint)
                    .px(6.0)
                }))
                .children(after_rows),
        );
    }
    if !before_rows.is_empty() {
        c = c.child(
            col()
                .w_full()
                .gap(2.0)
                .child(heading(&tr!("Loads before ({})", before_rows.len()), k))
                .children(before_rows),
        );
    }
    c
}

fn legacy_requires(needs: &[crate::info::Need], k: &Kit) -> El {
    let rows = needs.iter().enumerate().map(|(i, need)| {
        let (tone, note) = match (need.uid, need.side) {
            (None, _) => (k.c.danger.fg, tr("not installed")),
            (Some(_), Some(Side::Active)) => (k.c.success.fg, "active"),
            (Some(_), _) => (k.c.warning.fg, tr("not active")),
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
                .label(tr!("Select {} ({})", need.name, note))
                .hover(k.c.hover)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::Select {
                            name: format!("#{uid}"),
                        },
                    )
                }),
            None => line.role("listitem").label(tr!("{} ({})", need.name, note)),
        }
    });
    col()
        .key("details-needs")
        .w_full()
        .gap(2.0)
        .child(heading(tr("Requires"), k))
        .children(rows)
}

fn heading(label: &str, k: &Kit) -> El {
    text(label.to_uppercase())
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
        .pb(4.0)
}

pub(super) fn block(b: &Block, k: &Kit) -> El {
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
    let mut links = Vec::new();
    for run in &b.runs {
        let start = content.len();
        content += &run.text;
        if start == content.len() {
            continue;
        }
        if let Some(url) = &run.link {
            links.push((start..content.len(), url.clone()));
        }
        if !(run.bold || run.italic) {
            continue;
        }
        let mut span = Span::new(start, content.len());
        if run.bold {
            span = span.bold();
        }
        if run.italic {
            span = span.italic();
        }
        spans.push(span);
    }
    super::links::linked(content, spans, links, k)
        .font(k.ty.ui)
        .color(k.c.text_base)
        .w_full()
}
