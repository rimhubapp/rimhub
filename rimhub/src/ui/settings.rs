//! The Settings panel: a sidebar of sections with "Find a setting" above it, and the section's
//! rows (label, muted help, control) beside it. Each choice applies at once, so picking a theme
//! is previewing it.

use crate::language::tr;
use crate::tr;
use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, ScrollBar, ScrollBarStyle, SegmentedControl, Slider,
    Switch, TextInput,
};

use super::{act, icons, lucide};
use crate::app::{Action, App};
use crate::layout::{Panel, Preset, Screen};
use crate::prefs::{ModRows, Nav, UI_SCALES, VersionMode};
use crate::settings_screen::{LOGS_KEPT, Page, Place};
use crate::theme::Theme;
use rune_kit::shell::DockNode;

const LINKS: [(&str, &str, &str); 4] = [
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
    (
        "settings-link-inter",
        "Inter font",
        "https://rsms.me/inter/",
    ),
];

/// A run of rows under one heading, each with the words the search matches it by.
struct Group {
    page: Page,
    /// `None` for a section another module draws, heading and all.
    title: Option<(&'static str, &'static rune::Icon)>,
    rows: Vec<(String, El)>,
}

fn group(page: Page, title: &'static str, glyph: &'static rune::Icon) -> Group {
    Group {
        page,
        title: Some((title, glyph)),
        rows: Vec::new(),
    }
}

/// A section drawn elsewhere, found by the English of what it holds.
fn whole(page: Page, holds: &[&str], el: El) -> Group {
    let words = holds.iter().map(|&w| tr(w)).collect::<Vec<_>>().join(" ");
    Group {
        page,
        title: None,
        rows: vec![(words, el)],
    }
}

impl Group {
    /// A row found by its heading and `holds`, in the language on screen.
    fn row(mut self, holds: &[&str], el: El) -> Self {
        let title = self.title.map_or("", |(title, _)| title);
        let words = std::iter::once(title)
            .chain(holds.iter().copied())
            .map(tr)
            .collect::<Vec<_>>()
            .join(" ");
        self.rows.push((words, el));
        self
    }
}

/// Every word typed is somewhere in what the row, its heading or its section says.
fn found(query: &[String], page: Page, words: &str) -> bool {
    let all = format!("{} {}", tr(page.label()), words).to_lowercase();
    query.iter().all(|word| all.contains(word.as_str()))
}

pub fn body(s: &App, _kit: &Kit) -> El {
    // Settings is drawn in Atlas on every screen, Mods' classic kit included.
    let atlas_kit = crate::theme::atlas_kit();
    let k = &atlas_kit;
    let query: Vec<String> = s
        .options
        .find
        .text
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect();
    let page = s.options.page;
    // Align groups with the category rail and cap line lengths on wide displays.
    let mut column = col().key("settings-column").w_full().max_w(860.0).gap(20.0);
    let heading = match query.is_empty() {
        true => tr(page.label()).to_owned(),
        false => tr!("Settings matching “{}”", s.options.find.text.trim()),
    };
    let marked = match query.is_empty() {
        true => crate::settings_screen::changed(s, page).len(),
        false => 0,
    };
    let reset = (marked > 0).then(|| {
        Button::new(format!("{}  {marked}", tr("Reset this page")))
            .icon(&lucide::REVERT)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::SettingsReset { page }))
            .build(k)
            .key("settings-reset")
            .help(tr(
                "Every setting changed on this page goes back to its default",
            ))
    });
    column = column.child(
        row()
            .w_full()
            .min_h(28.0)
            .gap(12.0)
            .center_y()
            .child(
                text(heading)
                    .key("settings-heading")
                    .font(super::atlas::heading_style())
                    .color(k.c.text_strong)
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
            )
            .child(el().grow(1.0))
            .children(reset),
    );
    // What a reset touches: this page's changed settings, and nothing on other pages.
    if marked > 0 {
        column = column.child(
            super::atlas::meta(tr!(
                "{} changed on this page. Reset restores only these.",
                marked
            ))
            .key("settings-reset-scope"),
        );
    }
    if let Some(why) = &s.settings.not_kept {
        column = column.child(
            text(tr!("Not kept: {}", why))
                .key("settings-not-kept")
                .role("status")
                .font(k.ty.small)
                .color(k.c.danger.fg)
                .wrap(),
        );
    }
    if query.is_empty() && s.updates.available.is_some() {
        column = column.child(super::update::settings(s, k));
    }
    let mut shown_page = None;
    let mut any = false;
    for found_in in groups(s, k) {
        if query.is_empty() && found_in.page != page {
            continue;
        }
        let rows: Vec<El> = found_in
            .rows
            .into_iter()
            .filter(|(words, _)| query.is_empty() || found(&query, found_in.page, words))
            .map(|(_, el)| el)
            .collect();
        if rows.is_empty() {
            continue;
        }
        any = true;
        if !query.is_empty() && shown_page != Some(found_in.page) {
            shown_page = Some(found_in.page);
            column = column.child(section_label(tr(found_in.page.label()), k));
        }
        // A group is its heading over open rows: each row closes with its own hairline.
        column = match found_in.title {
            Some((title, glyph)) => column.child(
                col()
                    .w_full()
                    .min_w(0.0)
                    .gap(0.0)
                    .child(group_head(tr(title), glyph, k))
                    .children(rows),
            ),
            None => column.children(rows),
        };
    }
    if !any && !query.is_empty() {
        column = column.child(
            text(tr("No setting matches"))
                .key("settings-none")
                .font(k.ty.ui)
                .color(k.c.text_muted),
        );
    }
    let scrolled = col()
        .key("settings-scroll")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .items_start()
        .px(super::atlas::gutter(s))
        .py(16.0)
        .scroll(rune::ScrollSpec::default())
        .child(column)
        .scroll_bar_styled(ScrollBarStyle::from_kit(k).always_visible());
    // Narrow: the categories sit above the page, which then has the whole width.
    if super::atlas::narrow(s) {
        return col()
            .key("settings")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(sidebar(s, k, true))
            .child(scrolled);
    }
    row()
        .key("settings")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(sidebar(s, k, false))
        .child(scrolled.h_full())
}

/// The categories and the search. Beside the page when there's room; above it when narrow, the
/// categories wrap across the width.
fn sidebar(s: &App, k: &Kit, narrow: bool) -> El {
    let t = super::atlas::t();
    let mut find = TextInput::new(&s.options.find)
        .placeholder(tr("Find a setting"))
        .label(tr("Find a setting"))
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .on_edit(|s: &mut App| &mut s.options.find);
    if !s.options.find.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        find = find.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::SettingsFind {
                    text: String::new(),
                },
            )
        });
    }
    let finding = !s.options.find.text.trim().is_empty();
    let side = match narrow {
        true => col().key("settings-sidebar").w_full().gap(8.0),
        false => col()
            .key("settings-sidebar")
            .w(220.0)
            .h_full()
            .padding(12.0)
            .gap(4.0)
            .border_sides([0.0, 1.0, 0.0, 0.0], t.line),
    };
    let mut nav = match narrow {
        true => row()
            .key("settings-pages")
            .role("tablist")
            .label(tr("Settings pages"))
            .w_full()
            .flex_wrap()
            .gap(4.0),
        false => col()
            .key("settings-pages")
            .role("tablist")
            .label(tr("Settings pages"))
            .w_full()
            .gap(2.0),
    };
    for page in Page::ALL {
        let on = !finding && s.options.page == page;
        let says = tr(page.label());
        let item = row()
            .key(format!("settings-page-{}", page.key()))
            .role("tab")
            .label(says)
            .a11y_selected(on)
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .h(super::atlas::control_height())
            .px(12.0)
            .center_y()
            .radius(k.radius.md)
            .fill(if on { t.accent_soft } else { t.ctl.alpha(0.0) })
            .hover_fill(if on { t.accent_soft } else { t.hover })
            .press_fill(t.pressed)
            .focus_ring(2.0, 2.0, t.focus)
            .min_w(0.0)
            .on_press(move |s: &mut App| act(s, Action::SettingsPage { page }))
            .child(
                text(says.to_owned())
                    .font(if on { k.ty.ui_medium } else { k.ty.ui })
                    .color(if on { t.accent_ink } else { t.sub })
                    .truncate(),
            );
        nav = nav.child(match narrow {
            true => item,
            false => item.w_full(),
        });
    }
    side.child(
        find.build(k)
            .key("settings-find")
            .label(tr("Find a setting")),
    )
    .child(nav)
}

pub(super) fn workspace_hint() -> &'static str {
    tr("Simple shows names and dependencies. Advanced restores saved columns.")
}

/// Every setting, in the order shown.
fn groups(s: &App, k: &Kit) -> Vec<Group> {
    let prefs = &s.settings.prefs;
    let themes = s.settings.choices().into_iter().fold(
        row().key("settings-themes").w_full().gap(8.0).flex_wrap(),
        |r, t| r.child(theme_card(&t, t.name == s.settings.theme().name, k)),
    );
    let own_hint = match (&s.settings.own, &s.settings.own_path) {
        (Some(_), _) => tr("theme.json reloads on save.").to_owned(),
        (None, Some(path)) => tr!("Custom theme file: {}", path.display()),
        (None, None) => tr!("Place theme.json in the {} folder.", crate::brand::FOLDER),
    };
    let percent = |v: &f32| format!("{}%", (v * 100.0).round());
    let scale_pct = percent(&prefs.text_scale);
    let text_reset = ((prefs.text_scale - 1.0).abs() > 0.01).then(|| {
        Button::new(tr("Reset"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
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
        .control_size(ControlSize::Large)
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
        .control_size(ControlSize::Large)
        .on_press(|s: &mut App| {
            act(s, Action::SettingsClose);
            act(s, Action::Customize);
        })
        .build(k)
        .key("settings-customize");
    let mismatch = SegmentedControl::new(
        &VersionMode::ALL.map(|mode| tr(mode.label()).to_owned()),
        VersionMode::ALL
            .iter()
            .position(|&mode| mode == prefs.version_mode(&s.mods.current_game())),
    )
    .label(tr("Game version mismatch"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::VersionWarnings {
                mode: VersionMode::ALL[i],
            },
        )
    })
    .build(k)
    .key("settings-version-mismatch");
    let motion = switch_row(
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
    let contrast_on = s.settings.theme().name == crate::theme::ThemeName::Contrast;
    let contrast = switch_row(
        tr("High contrast").into(),
        tr("Increase text and border contrast."),
        Switch::new(contrast_on)
            .label(tr("High contrast"))
            .hide_label()
            .on_toggle(move |s: &mut App| act(s, Action::HighContrast { on: !contrast_on }))
            .build(k)
            .key("settings-contrast"),
        k,
    );
    let edit_theme = setting_row(
        "theme.json".into(),
        tr("Reloads on save."),
        small_button(
            "settings-edit-theme",
            match s.settings.own {
                Some(_) => "Edit theme.json",
                None => "Open folder",
            },
            true,
            Action::SettingsFolderOpen {
                place: Place::Theme,
            },
            k,
        ),
        k,
    );
    let columns =
        row()
            .w_full()
            .gap(20.0)
            .flex_wrap()
            .center_y()
            .children(crate::prefs::ModColumn::ALL.map(|column| {
                let label = tr(column.label());
                super::leading_switch(
                    &format!("settings-column-{}", column.key()),
                    prefs.shows_column(column),
                    label,
                    k,
                    move |s| {
                        act(
                            s,
                            Action::ModColumn {
                                column,
                                on: !s.settings.prefs.shows_column(column),
                            },
                        );
                    },
                )
            }));
    let left_out = SegmentedControl::new(
        &[tr("Dimmed").to_owned(), tr("Hidden").to_owned()],
        Some(usize::from(prefs.hide_filtered)),
    )
    .label(tr("A list the filter leaves out"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::FilteredOut { dimmed: i == 0 }))
    .build(k)
    .key("settings-filtered-out");
    let setup_again = setting_row(
        tr("First-run setup").into(),
        tr("The steps RimHub showed when it first opened"),
        small_button(
            "settings-setup-again",
            "Show again",
            true,
            Action::FirstRunShow { step: Some(0) },
            k,
        ),
        k,
    );
    let tour_again = setting_row(
        tr("Intro tour").into(),
        tr("A walk through where things are, one callout at a time"),
        small_button("settings-tour", "Take the tour", true, Action::TourStart, k),
        k,
    );
    let patch_hints = switch_row(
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
    );
    let recycle = switch_row(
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
    );

    let language = group(Page::General, "Language", &lucide::LANGUAGES)
        .row(&[], super::language_picker(s, "settings", k));
    let play = whole(
        Page::General,
        &["Play", "Launch method", "Launch arguments"],
        super::play::settings(s, k),
    );
    let mut asks = group(Page::General, "Confirmations", &lucide::LIST)
        .row(&["Ask before moving mods to the Recycle Bin"], recycle);
    for (&(_, label), el) in crate::confirm::SETTINGS.iter().zip(asks_first(s, k)) {
        asks = asks.row(&[label], el);
    }
    let links = group(Page::General, "Links", &lucide::EXTERNAL).row(
        &["Open Workshop pages in", "Browser"],
        stacked(
            tr("Open Workshop pages in"),
            workshop_destination(s, "settings-workshop-destination", k),
            k,
        ),
    );

    let theme = group(Page::Appearance, "Theme", &lucide::PALETTE)
        .row(
            &["Theme"],
            col()
                .w_full()
                .gap(8.0)
                .child(themes)
                .child(hint(own_hint, k)),
        )
        .row(&["High contrast"], contrast)
        .row(&["Edit theme.json"], edit_theme);
    let workspace_mode = SegmentedControl::new(
        &[tr("Simple"), tr("Advanced")],
        Some(usize::from(!s.settings.prefs.simple_workspace)),
    )
    .label(tr("Starting workspace"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::WorkspaceMode { simple: i == 0 }))
    .build(k)
    .key("settings-workspace-mode");
    let scale = group(Page::Appearance, "Scale", &lucide::TYPE)
        .row(&["Font"], font_picker(s, k))
        .row(&["Text size"], text_size)
        .row(
            &["Interface size"],
            stacked(tr("Interface size"), ui_scale, k),
        );
    // The compact rail as icons: the same switch the bar's fold button and the palette use.
    let fold = switch_row(
        tr("Fold sidebar to icons").into(),
        tr("Shows navigation as icons only. Narrow windows always use icons."),
        Switch::new(prefs.rail_compact)
            .label(tr("Fold sidebar to icons"))
            .hide_label()
            .on_toggle(|s: &mut App| {
                let on = !s.settings.prefs.rail_compact;
                act(s, Action::SidebarCompact { on })
            })
            .build(k)
            .key("settings-rail-compact"),
        k,
    );
    let layout = group(Page::Appearance, "Layout", &lucide::PANEL_LEFT)
        .row(
            &["Starting workspace", "Simple", "Advanced"],
            stacked(tr("Starting workspace"), workspace_mode, k)
                .child(hint(workspace_hint().into(), k)),
        )
        .row(
            &[
                "Layout style",
                "Layout",
                "RimPy-style",
                "RimSort-style",
                "Focus",
                "Mirrored",
            ],
            stacked(
                tr("Layout style"),
                layout_picker(s, "settings-layouts", k),
                k,
            )
            .children((!prefs.simple_workspace).then(|| {
                hint(
                    tr("Applies panel positions, navigation, row height and columns.").into(),
                    k,
                )
            })),
        )
        .row(
            &["Screens", "Navigation", "Top tabs", "Left rail"],
            stacked(tr("Screens"), nav, k).child(hint(
                tr("Top tabs keep the most room for mods; the left rail suits many screens.")
                    .into(),
                k,
            )),
        )
        .row(
            &["Startup page", "Last used", "Default page"],
            stacked(
                tr("Startup page"),
                std::iter::once(None).chain(Screen::ALL.map(Some)).fold(
                    row().w_full().gap(6.0).flex_wrap(),
                    |r, page| {
                        r.child(
                            Button::new(page.map_or(tr("Last used"), |p| tr(p.title())))
                                .variant(if prefs.startup_page == page {
                                    ButtonVariant::Submit
                                } else {
                                    ButtonVariant::Neutral
                                })
                                .control_size(ControlSize::Large)
                                .on_press(move |s: &mut App| act(s, Action::StartupPage { page }))
                                .build(k)
                                .key(format!("startup-{page:?}")),
                        )
                    },
                ),
                k,
            ),
        )
        .row(
            &["Mod rows"],
            stacked(tr("Mod rows"), mod_rows(s, "settings-mod-rows", k), k),
        )
        .row(
            &["Load order columns"],
            stacked(tr("Load order columns"), columns, k),
        )
        .row(
            &["A list the filter leaves out", "Dimmed", "Hidden"],
            stacked(tr("A list the filter leaves out"), left_out, k).child(hint(
                tr("A list where the filter matches no mod: Dimmed shows all its mods faded.")
                    .into(),
                k,
            )),
        )
        .row(&["Fold sidebar to icons", "Rail", "Icons", "Compact"], fold)
        .row(&["Customize layout…"], row().child(customize));
    let ease = group(Page::Appearance, "Ease of use", &lucide::LAYERS)
        .row(&["Motion", "Reduce motion"], motion)
        .row(&["First-run setup", "Show again"], setup_again)
        .row(&["Intro tour", "Take the tour"], tour_again);

    let load_order = group(Page::LoadOrder, "Sorting and warnings", &lucide::LIST)
        .row(
            &["Game version mismatch", "Warn", "Ignore"],
            stacked(tr("Game version mismatch"), mismatch, k).child(hint(
                tr!(
                    "A mod that doesn't list RimWorld {}. For this version: warnings return when the game updates.",
                    s.mods.current_game()
                ),
                k,
            )),
        )
        .row(&["Patch hints"], patch_hints);
    let community = whole(
        Page::LoadOrder,
        &["Community data", "Ask after games", "Mod answers"],
        super::community::settings(s, k),
    );

    let workshop_key = whole(
        Page::Workshop,
        &["Workshop", "Steam Web API key", "Show adult content"],
        super::workshop::settings_key(s, k),
    );
    let mod_updates = whole(
        Page::Workshop,
        &["Mod updates", "Check for updates automatically"],
        super::downloads::update_settings(s, k),
    );

    let releases = whole(
        Page::Workshop,
        &[
            "Hub news",
            "Git releases",
            "Also ask about Workshop mods that link to Git",
        ],
        super::downloads::release_settings(s, k),
    );

    let mut about_groups = vec![whole(Page::About, &["About", "Version"], about(k))];
    // At the top of the page instead while there's an update to offer.
    if s.updates.available.is_none() || !s.options.find.text.trim().is_empty() {
        about_groups.push(whole(
            Page::About,
            &[
                "RimHub updates",
                "Check for updates automatically",
                "Versions to look for",
                "Stable",
                "Beta",
                "Check for RimHub updates every",
            ],
            super::update::settings(s, k),
        ));
    }

    let mut assistant = group(Page::Assistant, "Assistant", &rune_kit::glyphs::SPARKLE);
    for (holds, el) in super::assistant_settings::setup(s, k) {
        assistant = assistant.row(holds, el);
    }
    let mut review = group(Page::Assistant, "Automatic review", &lucide::LIST);
    for (holds, el) in super::assistant_settings::review(s, k) {
        review = review.row(holds, el);
    }

    let mut all = vec![
        language,
        play,
        asks,
        links,
        theme,
        scale,
        layout,
        ease,
        load_order,
        community,
        workshop_key,
        mod_updates,
        releases,
        assistant,
        review,
    ];
    // What's sent comes after the review, so the controls above keep their places while it's open.
    if let Some(shown) = super::assistant_settings::preview(s, k) {
        all.push(whole(
            Page::Assistant,
            &["What's sent", "privacy", "redacted"],
            shown,
        ));
    }
    all.extend(misbehaves(s, k));
    all.extend(about_groups);
    all
}

/// "Troubleshooting", and RimHub's own files.
fn misbehaves(s: &App, k: &Kit) -> Vec<Group> {
    let page = Page::Troubleshooting;
    let options = &s.options;
    let verify = setting_row(
        tr("Game files").into(),
        tr("Steam compares every file of the game with its own copy and downloads what differs."),
        small_button(
            "settings-verify",
            "Verify with Steam",
            true,
            Action::GameVerify,
            k,
        ),
        k,
    );
    let mut aside = col().w_full().gap(4.0).child(setting_row(
        tr("Mod config").into(),
        tr("Moves every Mod_*.xml out of the game's Config folder, so mods start from their defaults. History moves them back."),
        small_button(
            "settings-mod-settings",
            "Set aside…",
            !options.busy(),
            Action::ModSettingsAsideAsk,
            k,
        ),
        k,
    ));
    if !options.said.is_empty() {
        aside = aside.child(
            hint(options.said.clone(), k)
                .key("settings-mod-settings-said")
                .role("status"),
        );
    }
    let original = setting_row(
        tr("List from before RimHub").into(),
        match options.original {
            Some(false) => tr("None yet: the first Save keeps it."),
            _ => tr(
                "The load order the game had before the first Save. Using it changes the list here; Save writes it.",
            ),
        },
        small_button(
            "settings-original-list",
            "Use",
            options.original == Some(true) && !options.busy(),
            Action::OriginalListUse,
            k,
        ),
        k,
    );
    let counts: Vec<String> = LOGS_KEPT
        .iter()
        .map(|&n| match n {
            0 => tr("None").to_owned(),
            n => n.to_string(),
        })
        .collect();
    let kept = SegmentedControl::new(
        &counts,
        LOGS_KEPT
            .iter()
            .position(|&n| n == s.settings.prefs.logs_kept),
    )
    .label(tr("Logs kept"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::LogsKept {
                count: LOGS_KEPT[i],
            },
        )
    })
    .build(k)
    .key("settings-logs-kept");
    let mut logs = stacked(tr("Logs kept"), kept, k).child(hint(
        tr("The game keeps its last two logs; RimHub copies each, so older launches can be read in Logs.")
            .into(),
        k,
    ));
    if let Some(now) = options.logs_now.filter(|_| s.logs.store.is_some()) {
        logs = logs.child(hint(crate::tr_n!(now, "{} kept now", "{} kept now"), k));
    }
    let folder = |key: &str, label: &str, desc: &str, place: Place| {
        setting_row(
            tr(label).into(),
            tr(desc),
            small_button(
                key,
                "Open folder",
                true,
                Action::SettingsFolderOpen { place },
                k,
            ),
            k,
        )
    };
    vec![
        group(page, "Game", &lucide::ALERT)
            .row(&["Game files", "Verify with Steam"], verify)
            .row(&["Mod config", "Set aside…"], aside),
        group(page, "Load order", &lucide::LIST).row(&["List from before RimHub"], original),
        group(page, "Files", &lucide::FOLDER)
            .row(&["Logs kept"], logs)
            .row(
                &["Data folder", "Open folder"],
                folder(
                    "settings-data-folder",
                    "Data folder",
                    "Lists, history, kept logs and set-aside mod settings",
                    Place::Data,
                ),
            )
            .row(
                &["Settings folder", "Open folder"],
                folder(
                    "settings-settings-folder",
                    "Settings folder",
                    "RimHub's settings, layout and theme",
                    Place::Settings,
                ),
            ),
    ]
}

/// The font's button, and while it's open a box to find one over the installed families.
fn font_picker(s: &App, k: &Kit) -> El {
    let options = &s.options;
    let open = options.fonts_open;
    let chosen = s.settings.prefs.font.clone();
    let button = Button::new(chosen.clone().unwrap_or_else(|| tr("RimHub's own").into()))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .on_press(move |s: &mut App| act(s, Action::FontPicker { open: !open }))
        .build(k)
        .key("settings-font");
    let mut picker = col().w_full().gap(6.0).child(setting_row(
        tr("Font").into(),
        tr("The family the window is written in"),
        button,
        k,
    ));
    if !open {
        return picker;
    }
    let Some(fonts) = &options.fonts else {
        return picker.child(hint(tr("Reading the installed fonts…").into(), k));
    };
    let find = TextInput::new(&options.font_find)
        .placeholder(tr("Find a font"))
        .label(tr("Find a font"))
        .width(None)
        .on_edit(|s: &mut App| &mut s.options.font_find)
        .build(k)
        .key("settings-font-find");
    let wanted = options.font_find.text.to_lowercase();
    let choice = |key: String, label: String, family: Option<String>| {
        let on = family == chosen;
        Button::new(label)
            .variant(if on {
                ButtonVariant::Submit
            } else {
                ButtonVariant::GhostMuted
            })
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::FontSet {
                        family: family.clone(),
                    },
                )
            })
            .build(k)
            .key(key)
            .a11y_selected(on)
    };
    let list = col()
        .key("settings-font-list")
        .w_full()
        .h(220.0)
        .gap(2.0)
        .scroll(rune::ScrollSpec::default())
        .child(choice(
            "settings-font-default".into(),
            tr("RimHub's own").into(),
            None,
        ))
        .children(
            fonts
                .iter()
                .enumerate()
                .filter(|(_, name)| name.to_lowercase().contains(&wanted))
                .map(|(at, name)| {
                    choice(
                        format!("settings-font-{at}"),
                        name.clone(),
                        Some(name.clone()),
                    )
                }),
        )
        .scroll_bar_styled(ScrollBarStyle::from_kit(k));
    picker = picker.child(find).child(list);
    picker
}

fn small_button(key: &str, label: &str, enabled: bool, action: Action, k: &Kit) -> El {
    Button::new(tr(label))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(!enabled)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.to_owned())
}

/// A label over a control too wide to sit beside it.
pub(super) fn stacked(label: &str, control: El, k: &Kit) -> El {
    col()
        .w_full()
        .gap(6.0)
        .py(6.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(text(label.to_owned()).font(k.ty.ui).color(k.c.text_strong))
        // At its own width, not stretched across the column.
        .child(col().w_full().items_start().child(control))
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

/// The Mods tab's layout, whichever tab is showing.
fn mods_layout(s: &App) -> Option<&rune_kit::shell::DockLayout<Panel>> {
    if s.screen == Screen::Mods {
        Some(&s.layout)
    } else {
        s.stashed.get(&Screen::Mods)
    }
}

/// The layout styles as a row of small cards, each a wireframe of where its panels sit.
pub(super) fn layout_picker(s: &App, key: &str, k: &Kit) -> El {
    let now = mods_layout(s);
    Preset::ALL.into_iter().fold(
        row().key(key.to_owned()).w_full().gap(8.0).flex_wrap(),
        |r, preset| {
            let chosen = now == Some(&preset.layout())
                && (s.settings.prefs.simple_workspace || preset.matches_options(&s.settings.prefs));
            r.child(layout_card(preset, chosen, k))
        },
    )
}

const WIRE_W: f32 = 112.0;
const WIRE_H: f32 = 64.0;
const WIRE_GAP: f32 = 2.0;

/// One preset's panels drawn to scale in a box of `w` by `h`, with kit colours.
fn wireframe(node: &DockNode<Panel>, w: f32, h: f32, k: &Kit) -> El {
    match node {
        DockNode::Leaf(panel) => {
            let tint = match panel {
                Panel::Active => k.c.bg_accent.alpha(0.5),
                Panel::Details => k.c.info.fg.alpha(0.35),
                Panel::Inactive => k.c.text_faint.alpha(0.35),
                _ => k.c.success.fg.alpha(0.3),
            };
            col()
                .size(w, h)
                .padding(3.0)
                .gap(2.0)
                .radius(3.0)
                .fill(tint)
                .child(
                    el().size((w - 6.0).max(2.0), 3.0)
                        .radius(1.0)
                        .fill(k.c.text_muted.alpha(0.6)),
                )
                .child(
                    el().size(((w - 6.0) * 0.6).max(2.0), 2.0)
                        .radius(1.0)
                        .fill(k.c.text_muted.alpha(0.3)),
                )
        }
        DockNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let side = *axis == rune_kit::shell::DockAxis::Horizontal;
            let room = if side { w } else { h } - WIRE_GAP;
            let a = (room * ratio).round();
            let b = room - a;
            let (a_wh, b_wh) = if side {
                ((a, h), (b, h))
            } else {
                ((w, a), (w, b))
            };
            let one = wireframe(first, a_wh.0, a_wh.1, k);
            let two = wireframe(second, b_wh.0, b_wh.1, k);
            if side {
                row().size(w, h).gap(WIRE_GAP).child(one).child(two)
            } else {
                col().size(w, h).gap(WIRE_GAP).child(one).child(two)
            }
        }
    }
}

/// A preset's card: its wireframe and name; the chosen one is outlined.
pub(super) fn layout_card(preset: Preset, chosen: bool, k: &Kit) -> El {
    let layout = preset.layout();
    let wire = match layout.root() {
        Some(root) => wireframe(root, WIRE_W, WIRE_H, k),
        None => el().size(WIRE_W, WIRE_H),
    };
    let label = tr(preset.label());
    let mut card = col()
        .key(format!("layout-{}", preset.key()))
        .role("radio")
        .label(label)
        .checked(chosen)
        .focusable(true)
        .w(WIRE_W + 14.0)
        .padding(6.0)
        .gap(6.0)
        .radius(10.0)
        .border(
            if chosen { 2.0 } else { 1.0 },
            if chosen {
                k.c.border_focus
            } else {
                k.c.border_weak
            },
        )
        .hover(k.c.hover)
        .child(el().padding(2.0).radius(6.0).fill(k.c.bg_deep).child(wire))
        .child(
            text(label.to_owned())
                .font(k.ty.small_medium)
                .color(if chosen {
                    k.c.text_strong
                } else {
                    k.c.text_muted
                })
                .truncate(),
        )
        .on_press(move |s: &mut App| act(s, Action::LayoutStyle { preset }))
        .help(tr(preset.blurb()));
    if chosen {
        card = card.fill(k.c.bg_accent.alpha(0.12));
    }
    card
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

/// A titled group for a page that adds its own rows: the heading, then whatever is added.
pub(super) fn section(title: &str, glyph: &'static rune::Icon, k: &Kit) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(group_head(title, glyph, k))
}

/// A group's icon and title, over its rows.
pub(super) fn group_head(title: &str, glyph: &'static rune::Icon, k: &Kit) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .pb(4.0)
        .center_y()
        .child(icon(glyph, 16.0).color(k.c.icon_muted))
        .child(
            text(title.to_owned())
                .font(super::atlas::heading_style())
                .color(k.c.text_strong)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
}

fn section_label(title: &str, _k: &Kit) -> El {
    super::atlas::label(title.to_owned()).mt(12.0)
}

pub(super) fn hint(says: String, k: &Kit) -> El {
    text(says).font(k.ty.small).color(k.c.text_muted).wrap()
}

/// A toggle or another control: its name and explanation on the left, the control on the right.
pub(super) fn switch_row(label: String, desc: &str, control: El, k: &Kit) -> El {
    setting_row(label, desc, control, k)
}

/// One setting: its name and what it does on the left, the control aligned on the right, and a
/// hairline under it. A control too wide to sit beside the text wraps beneath it.
pub(super) fn setting_row(label: String, desc: &str, control: El, k: &Kit) -> El {
    row()
        .w_full()
        .min_h(k.text_size(56.0))
        .py(6.0)
        .gap(16.0)
        .center_y()
        .flex_wrap()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            col()
                .grow(1.0)
                .min_w(200.0)
                .gap(2.0)
                .child(text(label).font(k.ty.ui).color(k.c.text_strong).wrap())
                .child(
                    text(desc.to_owned())
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
        .child(control)
}

fn about(k: &Kit) -> El {
    let links = LINKS
        .into_iter()
        .fold(row().gap(6.0).flex_wrap(), |r, (key, label, url)| {
            r.child(
                Button::new(tr(label))
                    .icon(&lucide::LINK)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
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
}

/// A switch for each confirmation that can be told not to show again (`confirm::SETTINGS`), so
/// the player can bring it back.
fn asks_first(s: &App, k: &Kit) -> Vec<El> {
    crate::confirm::SETTINGS
        .iter()
        .map(|&(key, label)| {
            let on = !crate::confirm::skipped(s, key);
            switch_row(
                tr(label).into(),
                tr("Require confirmation."),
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
