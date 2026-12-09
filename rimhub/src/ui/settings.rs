//! The Settings panel: theme (each choice applies at once, so picking is previewing), text size,
//! interface size, reduced motion, and About.

use crate::language::tr;
use crate::tr;
use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, ScrollBar, ScrollBarStyle, SegmentedControl, Slider,
    Switch,
};

use super::{act, icons, lucide};
use crate::app::{Action, App};
use crate::prefs::{ModRows, Nav, UI_SCALES};
use crate::theme::Theme;

const LINKS: [(&str, &str, &str); 3] = [
    (
        "settings-link-rimhub",
        "RimHub",
        "https://github.com/rimhubapp/rimhub",
    ),
    (
        "settings-link-rimstack",
        "RimStack",
        "https://github.com/TheForgotten69/RimStack",
    ),
    ("settings-link-lucide", "Lucide icons", "https://lucide.dev"),
];

pub fn body(s: &App, k: &Kit) -> El {
    let prefs = &s.settings.prefs;
    let themes = s.settings.choices().into_iter().fold(
        row().key("settings-themes").w_full().gap(8.0).flex_wrap(),
        |r, t| r.child(theme_card(&t, t.name == s.settings.theme().name, k)),
    );
    let own_hint = match (&s.settings.own, &s.settings.own_path) {
        (Some(_), _) => tr("Your theme.json is read again whenever you save it.").to_owned(),
        (None, Some(path)) => tr!(
            "Add your own: a theme.json at {} (see the README).",
            path.display()
        ),
        (None, None) => tr!(
            "Add your own: a theme.json in the {} folder (see the README).",
            crate::brand::FOLDER
        ),
    };
    let percent = |v: &f32| format!("{}%", (v * 100.0).round());
    let scale_pct = percent(&prefs.text_scale);
    let text_reset = ((prefs.text_scale - 1.0).abs() > 0.01).then(|| {
        Button::new(tr("Reset"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::TextSize { scale: 1.0 }))
            .build(k)
            .key("settings-text-reset")
    });
    let text_slider = Slider::new("settings-text-slider", prefs.text_scale)
        .range(0.75..=1.5)
        .step(0.05)
        .label(tr("Text size"))
        .hide_label()
        .value_text(scale_pct.clone())
        .control_size(ControlSize::Small)
        .fill()
        .on_change(|s: &mut App, v, _| {
            let scale = (v * 20.0).round() / 20.0;
            if (s.settings.prefs.text_scale - scale).abs() > 0.001 {
                act(s, Action::TextSize { scale });
            }
        })
        .build(k);
    let text_size = col()
        .key("settings-text-size")
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(tr("Text size"))
                        .font(k.ty.small_medium)
                        .color(k.c.text_muted),
                )
                .child(
                    text(scale_pct)
                        .key("settings-text-value")
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong),
                )
                .child(el().grow(1.0))
                .children(text_reset),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(text("75%").font(k.ty.text_xsmall).color(k.c.text_faint))
                .child(el().grow(1.0).min_w(0.0).child(text_slider))
                .child(text("150%").font(k.ty.text_xsmall).color(k.c.text_faint)),
        );
    let ui_scale = SegmentedControl::new(
        &UI_SCALES.iter().map(percent).collect::<Vec<_>>(),
        UI_SCALES.iter().position(|v| *v == prefs.ui_scale),
    )
    .label(tr("Interface size"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::UiScale {
                scale: UI_SCALES[i],
            },
        )
    })
    .build(k)
    .key("settings-ui-scale");
    let nav = SegmentedControl::new(
        &Nav::ALL.map(|n| tr(n.label()).to_owned()),
        Nav::ALL.iter().position(|n| *n == prefs.nav),
    )
    .label(tr("Navigation"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::Navigation { nav: Nav::ALL[i] }))
    .build(k)
    .key("settings-nav");
    let customize = Button::new(tr("Customize layout…"))
        .icon(&lucide::LAYOUT)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut App| {
            act(s, Action::SettingsClose);
            act(s, Action::Customize);
        })
        .build(k)
        .key("settings-customize");
    let advisories_label = tr!(
        "Show mods that don't list RimWorld {}",
        s.mods.current_game()
    );
    let advisories = setting_row(
        advisories_label.clone(),
        tr("As one banner above the load order, not a warning on every row"),
        Switch::new(prefs.ignored_version.is_none())
            .label(advisories_label)
            .hide_label()
            .on_toggle(|s: &mut App| {
                let on = s.settings.prefs.ignored_version.is_none();
                act(s, Action::IgnoreAdvisories { on })
            })
            .build(k)
            .key("settings-advisories"),
        k,
    );
    let motion = setting_row(
        tr("Reduce motion").into(),
        tr("Panels and controls change without sliding or growing"),
        Switch::new(prefs.reduce_motion)
            .label(tr("Reduce motion"))
            .hide_label()
            .on_toggle(|s: &mut App| {
                let on = !s.settings.prefs.reduce_motion;
                act(s, Action::ReduceMotion { on })
            })
            .build(k)
            .key("settings-motion"),
        k,
    );
    // A readable column, centred, rather than controls stretched across the window.
    let column = col()
        .key("settings-column")
        .w_full()
        .max_w(740.0)
        .gap(16.0)
        .children(
            s.updates
                .available
                .is_some()
                .then(|| super::update::settings(s, k)),
        )
        .child(
            section(tr("Language"), &lucide::LANGUAGES, k)
                .child(super::language_picker(s, "settings", k)),
        )
        .child(
            section(tr("Theme"), &lucide::PALETTE, k)
                .child(themes)
                .child(hint(own_hint, k)),
        )
        .child(
            section(tr("Scale"), &lucide::TYPE, k)
                .child(text_size)
                .child(section_label(tr("Interface size"), k))
                .child(ui_scale),
        )
        .child(
            section(tr("Layout"), &lucide::PANEL_LEFT, k)
                .child(section_label(tr("Screens"), k))
                .child(nav)
                .child(hint(
                    tr("Top tabs keep the most room for mods; the left rail suits many screens.")
                        .into(),
                    k,
                ))
                .child(section_label(tr("Mod rows"), k))
                .child(mod_rows(s, "settings-mod-rows", k))
                .child(section_label(tr("Load order columns"), k))
                .child(
                    row()
                        .gap(20.0)
                        .flex_wrap()
                        .center_y()
                        .children(crate::prefs::ModColumn::ALL.map(|column| {
                            let label = tr(column.label());
                            Switch::new(prefs.shows_column(column))
                                .label(label)
                                .on_toggle(move |s: &mut App| {
                                    act(
                                        s,
                                        Action::ModColumn {
                                            column,
                                            on: !s.settings.prefs.shows_column(column),
                                        },
                                    );
                                })
                                .build(k)
                                .key(format!("settings-column-{}", column.key()))
                        })),
                )
                .child(row().child(customize)),
        )
        .child(super::play::settings(s, k))
        .child(
            section(tr("Load order"), &lucide::LIST, k)
                .child(advisories)
                .child(setting_row(
                    tr("Patch hints").into(),
                    tr("Use the mods' patch files to suggest load order"),
                    Switch::new(prefs.patch_hints)
                        .label(tr("Patch hints"))
                        .hide_label()
                        .on_toggle(|s: &mut App| {
                            act(
                                s,
                                Action::PatchHints {
                                    on: !s.settings.prefs.patch_hints,
                                },
                            )
                        })
                        .build(k)
                        .key("settings-patch-hints"),
                    k,
                ))
                .child(setting_row(
                    tr("Ask before moving mods to the Recycle Bin").into(),
                    tr("Shows the selected mods and asks first; “Don't show this again” turns it off"),
                    Switch::new(prefs.asks(crate::prefs::Asked::Recycle))
                        .label(tr("Ask before moving mods to the Recycle Bin"))
                        .hide_label()
                        .on_toggle(|s: &mut App| {
                            let what = crate::prefs::Asked::Recycle;
                            let on = !s.settings.prefs.asks(what);
                            act(s, Action::AskFirst { what, on })
                        })
                        .build(k)
                        .key("settings-ask-recycle"),
                    k,
                )),
        )
        .child(
            section(tr("Workshop"), &lucide::EXTERNAL, k)
                .child(section_label(tr("Open Workshop pages in"), k))
                .child(workshop_destination(s, "settings-workshop-destination", k))
                .child(super::workshop::settings_key(s, k))
                .children(asks_first(s, k)),
        )
        .child(super::downloads::update_settings(s, k))
        .child(super::community::settings(s, k))
        .child(section(tr("Motion"), &lucide::LAYERS, k).child(motion))
        .child(rule(k))
        .child(about(s, k));
    col()
        .key("settings")
        .w_full()
        .items_center()
        .px(24.0)
        .py(16.0)
        .scroll(rune::ScrollSpec::default())
        .child(column)
        .scroll_bar_styled(ScrollBarStyle::from_kit(k).always_visible())
}

pub(super) fn mod_rows(s: &App, key: &str, k: &Kit) -> El {
    SegmentedControl::new(
        &ModRows::ALL.map(|density| tr(density.label()).to_owned()),
        ModRows::ALL
            .iter()
            .position(|&density| density == s.settings.prefs.mod_rows),
    )
    .label(tr("Mod rows"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::ModRows {
                density: ModRows::ALL[i],
            },
        )
    })
    .build(k)
    .key(key.to_owned())
}

pub(super) fn workshop_destination(s: &App, key: &str, k: &Kit) -> El {
    SegmentedControl::new(
        &[tr("Browser").to_owned(), "Steam".to_owned()],
        Some(usize::from(s.settings.prefs.workshop_in_steam)),
    )
    .label(tr("Open Workshop pages in"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::WorkshopDestination { steam: i == 1 }))
    .build(k)
    .key(key.to_owned())
}

/// A small window onto the theme: its background, text, accent and brand, and its name.
pub(super) fn theme_card(t: &Theme, chosen: bool, k: &Kit) -> El {
    let name = t.name;
    let tk = t.kit();
    let preview = col()
        .w_full()
        .h(52.0)
        .padding(8.0)
        .gap(6.0)
        .radius(6.0)
        .fill(t.bg)
        .border(1.0, tk.c.border_base)
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::HUB, 12.0).color(t.brand))
                .child(text(tr("Aa")).font(k.ty.small_medium).color(t.fg)),
        )
        .child(
            row()
                .gap(4.0)
                .child(el().size(22.0, 6.0).radius(3.0).fill(t.accent))
                .children((0..4).map(|at| el().size(10.0, 6.0).radius(3.0).fill(t.hue(at * 2)))),
        );
    let mut card = col()
        .key(format!("theme-{}", name.key()))
        .role("radio")
        .label(t.label.clone())
        .checked(chosen)
        .focusable(true)
        .w(112.0)
        .padding(6.0)
        .gap(6.0)
        .radius(10.0)
        .border(if chosen { 2.0 } else { 1.0 }, {
            if chosen {
                k.c.border_focus
            } else {
                k.c.border_weak
            }
        })
        .hover(k.c.hover)
        .child(preview)
        .child(
            text(t.label.clone())
                .font(k.ty.small_medium)
                .color(if chosen {
                    k.c.text_strong
                } else {
                    k.c.text_muted
                })
                .truncate(),
        )
        .on_press(move |s: &mut App| act(s, Action::ThemeSet { theme: name }))
        .help(tr!("Use {}", t.label));
    if chosen {
        card = card.fill(k.c.bg_accent.alpha(0.12));
    }
    card
}

pub(super) fn section(title: &str, glyph: &'static rune::Icon, k: &Kit) -> El {
    col().w_full().gap(8.0).child(
        row()
            .gap(8.0)
            .center_y()
            .child(icon(glyph, 14.0).color(k.c.icon_muted))
            .child(
                text(title.to_owned())
                    .font(k.ty.ui_medium)
                    .color(k.c.text_strong),
            ),
    )
}

fn section_label(title: &str, k: &Kit) -> El {
    text(title.to_owned())
        .font(k.ty.small_medium)
        .color(k.c.text_muted)
        .mt(4.0)
}

pub(super) fn hint(says: String, k: &Kit) -> El {
    text(says).font(k.ty.small).color(k.c.text_faint).wrap()
}

pub(super) fn setting_row(label: String, desc: &str, control: El, k: &Kit) -> El {
    row()
        .w_full()
        .gap(16.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(label).font(k.ty.ui).color(k.c.text_base).wrap())
                .child(
                    text(desc.to_owned())
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .wrap(),
                ),
        )
        .child(control)
}

fn rule(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_weak)
}

fn about(s: &App, k: &Kit) -> El {
    let links = LINKS
        .into_iter()
        .fold(row().gap(6.0).flex_wrap(), |r, (key, label, url)| {
            r.child(
                Button::new(tr(label))
                    .icon(&lucide::LINK)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press_tx(move |_: &mut App, tx: &mut Tx| {
                        let _ = tx.open_url_then(
                            url,
                            move |s: &mut App,
                                  result: Result<(), rune::OpenUrlError>,
                                  _: &mut Tx| {
                                if result.is_err() {
                                    s.notice = tr!("Couldn't open {}", url);
                                }
                            },
                        );
                    })
                    .build(k)
                    .key(key)
                    .help(url),
            )
        });
    col()
        .key("settings-about")
        .w_full()
        .gap(8.0)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(icon(&icons::HUB, 22.0).color(super::brand()))
                .child(
                    col()
                        .gap(1.0)
                        .child(
                            text(crate::brand::NAME)
                                .font(k.ty.body_medium)
                                .color(k.c.text_strong),
                        )
                        .child(
                            text(tr!("Version {}", env!("CARGO_PKG_VERSION")))
                                .key("settings-version")
                                .font(k.ty.small)
                                .color(k.c.text_muted),
                        ),
                ),
        )
        .child(hint(tr(crate::brand::TAGLINE).into(), k))
        .child(hint(
            format!(
                "{}. {}",
                tr(crate::brand::CREDIT),
                tr!(
                    "{} is free software under the GPL-3.0-or-later. Icons by Lucide (ISC).",
                    crate::brand::NAME
                )
            ),
            k,
        ))
        .child(links)
        .children(
            s.updates
                .available
                .is_none()
                .then(|| super::update::settings(s, k)),
        )
}

/// A switch for each confirmation that can be told not to show again (`confirm::SETTINGS`), so
/// the player can bring it back.
fn asks_first(s: &App, k: &Kit) -> Vec<El> {
    crate::confirm::SETTINGS
        .iter()
        .map(|&(key, label)| {
            let on = !crate::confirm::skipped(s, key);
            setting_row(
                tr(label).into(),
                tr("Show the confirmation first, with what it will do"),
                Switch::new(on)
                    .label(tr(label))
                    .hide_label()
                    .on_toggle(move |s: &mut App| {
                        act(
                            s,
                            Action::AskBefore {
                                what: key.into(),
                                on: !on,
                            },
                        )
                    })
                    .build(k)
                    .key(format!("settings-ask-{key}")),
                k,
            )
        })
        .collect()
}
